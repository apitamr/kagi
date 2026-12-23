//! The Diagram tab: a schema's tables and foreign keys as ui's `Erd`.

use crate::views::bottom_bar::BOTTOM_BAR;
use crate::views::tool_bar::tool_bar;
use gpui::{
    App, Context, Entity, EventEmitter, Focusable, IntoElement, Render, SharedString, Subscription,
    Task, Window, div, prelude::*, px,
};
use kagi_core::{Catalog, DiagramLines, DiagramRelation, DiagramTable, TableDef, diagram};
use ui::prelude::*;

use crate::state::{
    app_settings::{self, AppSettings},
    session::LiveSession,
};

/// Width of the line style picker: its longest name, "Smooth step".
const LINES_WIDTH: f32 = 128.;
/// A bigger schema would take long to read and be unreadable as one picture.
const MAX_TABLES: usize = 300;

/// What the Diagram tab asks the workspace to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DiagramTabEvent {
    /// Open `namespace.table` in its own tab.
    OpenTable {
        /// Its namespace.
        namespace: String,
        /// The table.
        table: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Format {
    Svg,
    Png,
}

/// A namespace's diagram.
pub struct DiagramTab {
    session: LiveSession,
    catalog: Entity<Catalog>,
    namespace: String,
    erd: Entity<Erd>,
    /// Tables and relations drawn, and tables whose keys couldn't be read.
    counts: (usize, usize, usize),
    left_out: usize,
    /// Replacing it drops the old read.
    load: Option<Task<()>>,
    _subscriptions: [Subscription; 3],
}

impl DiagramTab {
    /// A tab drawing `namespace`, read again when `catalog` changes.
    pub fn new(
        session: LiveSession,
        catalog: Entity<Catalog>,
        namespace: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let look = app_settings::diagram(cx);
        let erd = cx.new(|cx| {
            Erd::new(cx)
                .line_style(line_style(look.lines))
                .minimap(look.minimap)
                .animated(look.flow)
                .empty_text("No tables in this schema.")
                // It fills the pane; the selection shows the focus.
                .focus_ring(false)
                .loading(true)
        });
        let subscriptions = [
            cx.subscribe_in(&erd, window, |this, _, event: &ErdEvent, _, cx| {
                if let ErdEvent::Confirm(table) = event {
                    cx.emit(DiagramTabEvent::OpenTable {
                        namespace: this.namespace.clone(),
                        table: table.to_string(),
                    });
                }
            }),
            cx.observe(&catalog, |this, _, cx| this.reload(cx)),
            // The look is app-wide: follow it when any window changes it.
            cx.observe_global::<AppSettings>(|this, cx| {
                let look = app_settings::diagram(cx);
                this.erd.update(cx, |erd, cx| {
                    erd.set_line_style(line_style(look.lines), cx);
                    erd.set_minimap(look.minimap, cx);
                    erd.set_animated(look.flow, cx);
                });
                cx.notify();
            }),
        ];
        let mut tab = Self {
            session,
            catalog,
            namespace,
            erd,
            counts: (0, 0, 0),
            left_out: 0,
            load: None,
            _subscriptions: subscriptions,
        };
        tab.reload(cx);
        tab
    }

    /// Whether keyboard focus is in this tab.
    pub fn has_focus(&self, window: &Window, cx: &App) -> bool {
        self.erd
            .read(cx)
            .focus_handle(cx)
            .contains_focused(window, cx)
    }

    /// Focuses the diagram.
    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        let handle = self.erd.read(cx).focus_handle(cx);
        handle.focus(window, cx);
    }

    fn show_namespace(&mut self, namespace: &str, cx: &mut Context<Self>) {
        if self.namespace != namespace {
            namespace.clone_into(&mut self.namespace);
            // Another schema: nothing of the old layout applies.
            self.erd.update(cx, |erd, cx| {
                erd.set_relations(Vec::new(), cx);
                erd.set_tables(Vec::new(), cx);
            });
            self.reload(cx);
        }
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        let tables: Vec<TableDef> = self
            .catalog
            .read(cx)
            .namespaces
            .iter()
            .find(|ns| ns.name == self.namespace)
            .map_or_default(|ns| ns.tables.clone());
        self.left_out = tables.len().saturating_sub(MAX_TABLES);
        let tables: Vec<TableDef> = tables.into_iter().take(MAX_TABLES).collect();
        let names = tables.iter().map(|t| t.name.clone()).collect();
        let read = self
            .session
            .structures(Some(self.namespace.clone()), names, cx);
        self.erd.update(cx, |erd, cx| erd.set_loading(true, cx));
        self.load = Some(cx.spawn(async move |this, cx| {
            let structures = read.await;
            this.update(cx, |this, cx| {
                let unreadable = structures.iter().filter(|s| s.is_err()).count();
                let pairs: Vec<_> = tables
                    .into_iter()
                    .zip(structures.into_iter().map(Result::ok))
                    .collect();
                let (shown, relations) = diagram(&this.namespace, &pairs);
                this.counts = (shown.len(), relations.len(), unreadable);
                this.erd.update(cx, |erd, cx| {
                    erd.set_tables(shown.iter().map(erd_table).collect(), cx);
                    erd.set_relations(relations.iter().map(erd_relation).collect(), cx);
                    erd.set_loading(false, cx);
                });
                cx.notify();
            })
            .ok();
        }));
    }

    fn export(&self, format: Format, window: &mut Window, cx: &mut Context<Self>) {
        let (extension, bytes) = match format {
            Format::Svg => ("svg", Ok(self.erd.read(cx).to_svg(cx).into_bytes())),
            Format::Png => ("png", self.erd.read(cx).to_png(2.0, cx)),
        };
        let bytes = match bytes {
            Ok(bytes) => bytes,
            Err(error) => {
                window.push_toast(
                    cx,
                    Toast::new("Could not draw the diagram")
                        .description(error.to_string())
                        .variant(ToastVariant::Destructive),
                );
                return;
            }
        };
        let name = format!("{}.{extension}", self.namespace);
        crate::views::workspace::io::save_as::save_as(&name, bytes, "the diagram", window, cx);
    }

    fn render_toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let namespaces: Vec<String> = self
            .catalog
            .read(cx)
            .namespaces
            .iter()
            .map(|ns| ns.name.clone())
            .collect();
        let empty = self.counts.0 == 0;
        tool_bar("diagram-toolbar", cx)
            .when(namespaces.len() > 1, |bar| {
                bar.child(
                    Select::new("diagram-namespace")
                        .items(
                            namespaces
                                .iter()
                                .map(|name| SelectItem::new(name.clone(), name.clone())),
                        )
                        .value(Some(self.namespace.clone()))
                        .searchable(namespaces.len() > 8)
                        .xsmall()
                        .on_change(cx.listener(|this, value: &SharedString, _, cx| {
                            this.show_namespace(value, cx);
                        })),
                )
            })
            .child(
                Button::new("diagram-fit")
                    .icon(IconName::Maximize)
                    .label("Fit")
                    .outline()
                    .xsmall()
                    .disabled(empty)
                    .tooltip_keys("Fit every table in view", "f")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.erd.update(cx, Erd::fit_view);
                    })),
            )
            .child(
                Button::new("diagram-arrange")
                    .icon(IconName::LayoutGrid)
                    .label("Arrange")
                    .outline()
                    .xsmall()
                    .disabled(empty)
                    .tooltip("Lay every table out again, forgetting where they were dragged")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.erd.update(cx, Erd::relayout);
                    })),
            )
            .child(div().flex_1())
            .children(look_controls(cx))
            .child(
                Button::new("diagram-svg")
                    .icon(IconName::Download)
                    .label("SVG")
                    .outline()
                    .xsmall()
                    .disabled(empty)
                    .tooltip("Save the diagram as an SVG file")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.export(Format::Svg, window, cx);
                    })),
            )
            .child(
                Button::new("diagram-png")
                    .icon(IconName::Download)
                    .label("PNG")
                    .outline()
                    .xsmall()
                    .disabled(empty)
                    .tooltip("Save the diagram as a PNG image")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.export(Format::Png, window, cx);
                    })),
            )
    }

    /// "12 tables · 9 relations", and what was left out: the bottom bar.
    pub fn summary(&self) -> String {
        let (tables, relations, unreadable) = self.counts;
        let count =
            |n: usize, one: &str, many: &str| format!("{n} {}", if n == 1 { one } else { many });
        let mut parts = vec![
            count(tables, "table", "tables"),
            count(relations, "relation", "relations"),
        ];
        if unreadable > 0 {
            parts.push(format!("keys of {unreadable} unreadable"));
        }
        if self.left_out > 0 {
            parts.push(format!("{} more not drawn", self.left_out));
        }
        parts.join(" \u{b7} ")
    }
}

/// The look of every diagram, saved as preferences.
fn look_controls(cx: &App) -> [gpui::AnyElement; 3] {
    let look = app_settings::diagram(cx);
    [
        Select::new("diagram-lines")
            .items(DiagramLines::ALL.map(|lines| SelectItem::new(lines.key(), lines.label())))
            .value(Some(look.lines.key()))
            .width(px(LINES_WIDTH))
            .xsmall()
            .on_change(|key: &SharedString, window, cx| {
                if let Some(lines) = DiagramLines::from_key(key) {
                    app_settings::change(|settings| settings.diagram.lines = lines, window, cx);
                }
            })
            .into_any_element(),
        Toggle::new("diagram-minimap")
            .outline()
            .label("Minimap")
            .xsmall()
            .pressed(look.minimap)
            .tooltip("A map of the whole diagram in the corner")
            .on_change(|on, window, cx| {
                let on = *on;
                app_settings::change(|settings| settings.diagram.minimap = on, window, cx);
            })
            .into_any_element(),
        Toggle::new("diagram-flow")
            .outline()
            .label("Flow")
            .xsmall()
            .pressed(look.flow)
            .tooltip("Animate the relations toward the tables they reference")
            .on_change(|on, window, cx| {
                let on = *on;
                app_settings::change(|settings| settings.diagram.flow = on, window, cx);
            })
            .into_any_element(),
    ]
}

fn line_style(lines: DiagramLines) -> ErdLineStyle {
    match lines {
        DiagramLines::Curved => ErdLineStyle::Curved,
        DiagramLines::Straight => ErdLineStyle::Straight,
        DiagramLines::Step => ErdLineStyle::Step,
        DiagramLines::SmoothStep => ErdLineStyle::SmoothStep,
    }
}

fn erd_table(table: &DiagramTable) -> ErdTable {
    ErdTable::new(table.name.clone(), table.name.clone()).columns(table.columns.iter().map(
        |column| {
            let mut shown = ErdColumn::new(column.name.clone(), column.data_type.clone());
            if column.primary_key {
                shown = shown.primary();
            } else if column.foreign_key {
                shown = shown.foreign();
            }
            if column.nullable {
                shown = shown.nullable();
            }
            shown
        },
    ))
}

fn erd_relation(relation: &DiagramRelation) -> ErdRelation {
    let from = if relation.one_to_one {
        Cardinality::ZeroOrOne
    } else {
        Cardinality::ZeroOrMany
    };
    let to = if relation.optional {
        Cardinality::ZeroOrOne
    } else {
        Cardinality::One
    };
    let mut shown = ErdRelation::new(
        relation.from.0.clone(),
        relation.from.1.clone(),
        relation.to.0.clone(),
        relation.to.1.clone(),
    )
    .ends(from, to);
    if relation.optional {
        shown = shown.dashed();
    }
    if let Some(label) = &relation.label {
        shown = shown.label(label.clone());
    }
    shown
}

impl EventEmitter<DiagramTabEvent> for DiagramTab {}

impl Render for DiagramTab {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = cx.theme().colors;
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(self.render_toolbar(cx))
            .child(div().flex_1().min_h_0().child(self.erd.clone()))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .h(BOTTOM_BAR.control_height())
                    .px_2()
                    .border_t_1()
                    .border_color(c.border)
                    .text_xs()
                    .text_color(c.muted_foreground)
                    .child(self.summary()),
            )
    }
}
