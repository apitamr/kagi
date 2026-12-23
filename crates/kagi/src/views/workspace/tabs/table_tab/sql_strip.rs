/*!
 * The page's own statement over a table's rows, to read, edit and run. As it stands, running it
 * reloads the page; changed, it is a query, which the workspace runs in a query tab in this one's place.
 */

use gpui::{
    Context, DragMoveEvent, EmptyView, Entity, EntityId, EventEmitter, IntoElement, MouseButton,
    Render, Subscription, Window, div, prelude::*, px, relative,
};
use kagi_core::TABLE_SQL_LINES;
use ui::prelude::*;

use super::{TableTab, TableTabEvent};
use crate::{
    state::{app_settings, keymap},
    views::workspace::tabs::query_tab::{Completing, new_editor},
};

/// The fewest and most lines the strip is tall while it fits its text.
const LINES: (f32, f32) = (2., 8.);

/// Space under the text.
const PAD: f32 = 6.;
const HANDLE: f32 = 6.;

/// The bottom edge of the strip with this id, being dragged.
struct DraggedEdge(EntityId);

/// What the strip asks of its tab.
pub(super) enum SqlStripEvent {
    /// Run this: the selection, or the statement at the cursor.
    Run(String),
    /// Show the plan of this one.
    Explain(String),
}

/// The strip: an editor and what can be done with its text.
pub(super) struct SqlStrip {
    editor: Entity<Editor>,
    completing: Completing,
    /// The page's statement, as last shown.
    page: String,
    /// Whether the statement asked of the editor is to be explained, not run.
    explaining: bool,
    /// The height in lines while the edge is dragged, saved once it is let go.
    dragged: Option<u8>,
    _subscriptions: [Subscription; 2],
}

impl EventEmitter<SqlStripEvent> for SqlStrip {}

impl SqlStrip {
    pub fn new(completing: Completing, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let editor = new_editor(&completing.session, completing.engine, window, cx);
        let subscriptions = [
            // Joins read while the menu is open join it at once.
            cx.observe(&completing.join_keys, |this, _, cx| {
                this.completing.refresh(&this.editor, cx);
            }),
            cx.subscribe(
                &editor,
                |this, editor, event: &EditorEvent, cx| match event {
                    EditorEvent::RunRequested { text, .. } => {
                        let statement = text.to_string();
                        cx.emit(if std::mem::take(&mut this.explaining) {
                            SqlStripEvent::Explain(statement)
                        } else {
                            SqlStripEvent::Run(statement)
                        });
                    }
                    EditorEvent::Change => {
                        this.completing.read_join_keys(&editor, cx);
                        cx.notify();
                    }
                    EditorEvent::CompletionRequested { .. } => {
                        this.completing.read_join_keys(&editor, cx);
                        this.completing.offer(&editor, cx);
                    }
                    _ => {}
                },
            ),
        ];
        Self {
            editor,
            completing,
            page: String::new(),
            explaining: false,
            dragged: None,
            _subscriptions: subscriptions,
        }
    }

    /// Shows the page's statement, unless the user is writing their own over it.
    pub fn show_page(&mut self, sql: String, cx: &mut Context<Self>) {
        if self.page == sql {
            return;
        }
        let edited = self.is_edited(cx);
        self.page = sql;
        if !edited {
            self.revert(cx);
        }
    }

    pub fn text(&self, cx: &gpui::App) -> String {
        self.editor.read(cx).text().to_owned()
    }

    /// Whether the text is no longer the page's statement.
    pub fn is_edited(&self, cx: &gpui::App) -> bool {
        self.editor.read(cx).text().trim() != self.page
    }

    /// Asks for the plan of what Run would run: the selection, or the statement at the cursor.
    pub fn explain(&mut self, cx: &mut Context<Self>) {
        // The editor asks for nothing where it has no statement.
        let editor = self.editor.read(cx);
        self.explaining = !editor.selection().is_empty() || editor.current_statement().is_some();
        self.editor.update(cx, Editor::request_run);
    }

    fn revert(&mut self, cx: &mut Context<Self>) {
        let page = self.page.clone();
        self.editor
            .update(cx, |editor, cx| editor.set_text(page, cx));
        cx.notify();
    }

    /// Makes the strip end at the pointer, to the nearest line.
    fn resize(
        &mut self,
        event: &DragMoveEvent<DraggedEdge>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.drag(cx).0 != cx.entity_id() {
            return;
        }
        let editor = self.editor.read(cx);
        let text = event.event.position.y
            - event.bounds.top()
            - editor.status_bar_height()
            - px(PAD) * ui::theme::ui_scale();
        let (fewest, most) = (*TABLE_SQL_LINES.start(), *TABLE_SQL_LINES.end());
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // Clamped to a u8.
        let lines = (text / editor.line_height())
            .round()
            .clamp(f32::from(fewest), f32::from(most)) as u8;
        if self.dragged.replace(lines) != Some(lines) {
            cx.notify();
        }
    }

    fn end_resize(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(lines) = self.dragged.take() {
            app_settings::change(|s| s.query.table_sql_lines = Some(lines), window, cx);
        }
    }

    /// The bottom edge: dragged it sets the height, double-clicked it fits the text again.
    fn render_edge(cx: &mut Context<Self>) -> impl IntoElement + use<> {
        div()
            .id("table-sql-edge")
            .debug_selector(|| "table-sql-edge".into())
            .absolute()
            .bottom_0()
            .left_0()
            .right_0()
            .h(px(HANDLE))
            .cursor_row_resize()
            .occlude()
            .on_drag(DraggedEdge(cx.entity_id()), |_, _, _, cx| {
                cx.new(|_| EmptyView)
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|_, event: &gpui::MouseDownEvent, window, cx| {
                    if event.click_count == 2 {
                        app_settings::change(|s| s.query.table_sql_lines = None, window, cx);
                        cx.notify();
                    }
                }),
            )
    }

    #[cfg(test)]
    pub fn editor(&self) -> &Entity<Editor> {
        &self.editor
    }
}

impl Render for SqlStrip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let hint = |id: &str| keymap::hint(id, cx).unwrap_or_default();
        let editor = self.editor.read(cx);
        let line = editor.line_height();
        let lines = self
            .dragged
            .or_else(|| app_settings::query(cx).table_sql_lines());
        let text = match lines {
            Some(lines) => line * f32::from(lines),
            None => editor.text_height().clamp(line * LINES.0, line * LINES.1),
        };
        let height = text + editor.status_bar_height() + px(PAD) * ui::theme::ui_scale();
        div()
            .debug_selector(|| "table-sql".into())
            .relative()
            .on_drag_move(cx.listener(Self::resize))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| this.end_resize(window, cx)),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| this.end_resize(window, cx)),
            )
            .h(height)
            // The rows keep half the tab, however tall this was made in a larger window.
            .max_h(relative(0.5))
            .min_h(Size::Medium.control_height())
            .flex()
            .flex_none()
            .border_b_1()
            .border_color(cx.theme().colors.border)
            .child(div().flex_1().min_w_0().h_full().child(self.editor.clone()))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .self_start()
                    .items_center()
                    .gap_1()
                    .px_2()
                    .py_1()
                    .when(self.is_edited(cx), |actions| {
                        actions.child(
                            Button::new("revert-sql")
                                .label("Revert")
                                .ghost()
                                .xsmall()
                                .tooltip("Put the page's own statement back")
                                .on_click(cx.listener(|this, _, _, cx| this.revert(cx))),
                        )
                    })
                    .child(
                        Button::new("explain-sql")
                            .label("Explain")
                            .icon(IconName::GitBranch)
                            .outline()
                            .xsmall()
                            .tooltip_keys(
                                "Show the statement's plan in a query tab",
                                hint("explain-query"),
                            )
                            .on_click(cx.listener(|this, _, _, cx| this.explain(cx))),
                    )
                    .child(
                        Button::new("run-sql")
                            .label("Run")
                            .icon(IconName::Play)
                            .xsmall()
                            .keys(hint("run-statement"))
                            .tooltip_keys(
                                "Reload the page, or run the statement once it is changed",
                                hint("run-statement"),
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.editor.update(cx, Editor::request_run);
                            })),
                    ),
            )
            .child(Self::render_edge(cx))
    }
}

impl TableTab {
    /// Puts the statement of the page being read in the strip.
    pub(super) fn show_page_sql(&self, request: &kagi_core::BrowseRequest, cx: &mut Context<Self>) {
        let (Some(strip), Some(dialect)) = (&self.sql, kagi_core::Dialect::of(self.engine)) else {
            return;
        };
        // One naming a column that is gone fails as the page does, saying so.
        if let Ok(sql) = request.shown_sql(dialect) {
            strip.update(cx, |strip, cx| strip.show_page(sql, cx));
        }
    }

    pub(super) fn on_sql_event(
        &mut self,
        strip: &Entity<SqlStrip>,
        event: &SqlStripEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            SqlStripEvent::Explain(statement) => cx.emit(TableTabEvent::Query {
                text: strip.read(cx).text(cx),
                statement: statement.clone(),
                explain: true,
            }),
            SqlStripEvent::Run(_) if !strip.read(cx).is_edited(cx) => self.load(window, cx),
            // The tab goes as its query runs: nothing not saved goes with it.
            SqlStripEvent::Run(_) if self.has_unapplied(cx) => {
                window.push_toast(
                    cx,
                    Toast::new("Apply or discard your changes first")
                        .description("The query takes this table's place."),
                );
            }
            SqlStripEvent::Run(statement) => cx.emit(TableTabEvent::Query {
                text: strip.read(cx).text(cx),
                statement: statement.clone(),
                explain: false,
            }),
        }
    }

    /// The strip, where it shows: over the rows, unless it is hidden (the toolbar's SQL, or Settings).
    pub(super) fn shown_sql(&self, cx: &Context<Self>) -> Option<Entity<SqlStrip>> {
        self.sql
            .clone()
            .filter(|_| self.mode == super::Mode::Data && app_settings::query(cx).table_sql)
    }
}
