//! The Settings page: a search and the sections down the side, the chosen one's settings or what the search finds beside them.

mod about;
mod assistant;
mod fields;
mod keys;
mod snippets;
#[cfg(test)]
mod tests;

use crate::state::keymap::{self, Shortcut};
use gpui::{
    AnyElement, App, Context, Entity, FocusHandle, Focusable, IntoElement, KeyBinding, Render,
    SharedString, Subscription, Window, actions, div, prelude::*, px,
};
use kagi_core::{Appearance, DesignStyle, DiagramLines, DiagramSettings, UI_TEXT_SIZES, UiSize};
use ui::{Language, prelude::*};

use crate::state::{
    app_settings::{self, AppSettings},
    snippets::UserSnippets,
};
use crate::{
    theme::{control_style, mode_colors, named_theme, set_named_theme},
    views::workspace::follow_editor_settings,
    windows::window_options,
};

actions!(
    settings,
    [
        OpenSettings,
        OpenAbout,
        OpenAssistantSettings,
        CloseSettings,
        Dismiss
    ]
);

const KEY_CONTEXT: &str = "Settings";
const NAV_WIDTH: f32 = 200.;
/// How wide the settings grow, centred in a wider window; the shortcuts' table takes more.
const CONTENT_WIDTH: f32 = 680.;
const KEYMAP_WIDTH: f32 = 860.;
const SAMPLE_LINES: f32 = 6.;
/// The last line is long, to show whether lines wrap.
const SAMPLE_SQL: &str = "\
-- The best customers of the year
SELECT c.name, SUM(o.total) AS spent
FROM customers c
    JOIN orders o ON o.customer_id = c.id
WHERE o.created_at >= '2026-01-01' AND o.status IN ('paid', 'shipped', 'delivered') AND o.total > 100;";
const LINES_WIDTH: f32 = 160.;

/// Registers the keybindings: Cmd+, from any window, and closing.
pub fn init(cx: &mut App) {
    let ctx = Some(KEY_CONTEXT);
    cx.bind_keys([
        KeyBinding::new(ui::secondary!("w"), CloseSettings, ctx),
        KeyBinding::new("escape", Dismiss, ctx),
    ]);
    keymap::bind_defaults(shortcuts(), cx);
}

/// Opening Settings, from any window (see [`crate::state::keymap`]).
pub fn shortcuts() -> Vec<Shortcut> {
    vec![Shortcut::new(
        "settings",
        "Settings",
        "App",
        "secondary-,",
        None,
        || Box::new(OpenSettings),
    )]
}

/// A title bar button that opens Settings.
pub fn settings_button(cx: &App) -> impl IntoElement + use<> {
    Button::new("settings-button")
        .icon(IconName::Settings)
        .ghost()
        .xsmall()
        .tooltip_keys("Settings", keymap::hint("settings", cx).unwrap_or_default())
        .on_click(|_, window, cx| window.dispatch_action(Box::new(OpenSettings), cx))
}

/// The icon beside a choice in menus: the sun or moon, none for System.
pub fn appearance_icon(appearance: Appearance) -> Option<IconName> {
    match appearance {
        Appearance::System => None,
        Appearance::Light => Some(IconName::Sun),
        Appearance::Dark => Some(IconName::Moon),
    }
}

/// A group of settings, one at a time on the page.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Section {
    /// How the app starts.
    #[default]
    General,
    /// Light or dark.
    Appearance,
    /// The SQL editor.
    Editor,
    /// The user's SQL snippets.
    Snippets,
    /// The grids and how much a query reads, their maps, the schema diagram.
    Data,
    /// The AI service the assistant asks.
    Assistant,
    /// Which warnings ask before going on.
    Warnings,
    /// The version and its updates, sponsoring, the licences.
    About,
    /// Keyboard shortcuts.
    Keymap,
}

impl Section {
    /// Every section, in the order listed: the app, the work in it, about it.
    const GROUPS: [&'static [Self]; 3] = [
        &[
            Self::General,
            Self::Appearance,
            Self::Keymap,
            Self::Warnings,
        ],
        &[Self::Editor, Self::Snippets, Self::Data, Self::Assistant],
        &[Self::About],
    ];

    fn label(self) -> &'static str {
        match self {
            Self::General => "General",
            Self::Appearance => "Appearance",
            Self::Editor => "Editor",
            Self::Snippets => "Snippets",
            Self::Data => "Data",
            Self::Assistant => "Assistant",
            Self::Warnings => "Warnings",
            Self::About => "About",
            Self::Keymap => "Keymap",
        }
    }

    fn icon(self) -> IconName {
        match self {
            Self::General => IconName::Settings,
            Self::Appearance => IconName::Palette,
            Self::Editor => IconName::SquareCode,
            Self::Snippets => IconName::Braces,
            Self::Data => IconName::Table,
            Self::Assistant => IconName::Sparkles,
            Self::Warnings => IconName::TriangleAlert,
            Self::About => IconName::Info,
            Self::Keymap => IconName::Command,
        }
    }

    fn description(self) -> &'static str {
        match self {
            Self::General => "How Kagi starts.",
            Self::Appearance => "How every window looks: its size, font and theme.",
            Self::Editor => "How the SQL editor of a query tab looks and behaves.",
            Self::Snippets => "Your own SQL snippets: type a trigger in a query tab, then Tab.",
            Self::Data => {
                "How results, tables, maps and diagrams show, and how many rows are read."
            }
            Self::Assistant => {
                "A chat about your database, with an AI service you pick. It sees names and types, \
                 your query and its error, never rows."
            }
            Self::Warnings => "Which actions ask before going on. Off, they just happen.",
            Self::About => {
                "This version of Kagi, its updates, and the people and software behind it."
            }
            Self::Keymap => "The keyboard shortcuts. A change works at once, in every window.",
        }
    }
}

/// The Settings view.
pub struct SettingsView {
    focus_handle: FocusHandle,
    section: Section,
    recording: Option<&'static str>,
    keymap_note: Option<SharedString>,
    /// Takes the next keystroke while a shortcut records.
    intercept: Option<Subscription>,
    shortcuts: Entity<Table>,
    keymap_search: Entity<TextInput>,
    /// The keys last recorded to search by, while the box shows them.
    search_keys: Option<String>,
    recording_search: bool,
    ui_text_size: Entity<NumberInput>,
    /// Finds settings in every section; typed in, what it finds shows in place of the section.
    search: Entity<TextInput>,
    /// SQL in the editor's look as it is set.
    sample: Entity<Editor>,
    assistant: assistant::AssistantInputs,
    _search_changed: [Subscription; 2],
    _scale_changed: Subscription,
}

impl SettingsView {
    /// The view on its first section, the cursor in its search.
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus_handle = cx.focus_handle();
        let search = cx.new(|cx| {
            TextInput::new(window, cx)
                .placeholder("Search settings")
                .prefix_icon(IconName::Search)
                .small()
        });
        window.focus(&search.focus_handle(cx), cx);
        let searched = cx.subscribe(&search, |this, _, event: &InputEvent, cx| {
            if let InputEvent::Change(_) = event {
                this.stop_recording();
                cx.notify();
            }
        });
        // A change made elsewhere (the title bar, a diagram's toolbar).
        cx.observe_global::<AppSettings>(|this, cx| {
            this.refresh_shortcuts(cx);
            this.sync_ui_text_size(cx);
            this.sync_assistant(cx);
            cx.notify();
        })
        .detach();
        cx.observe_global::<UserSnippets>(|_, cx| cx.notify())
            .detach();
        let ui_text_size = cx.new(|cx| {
            NumberInput::new(window, cx)
                .min(f64::from(*UI_TEXT_SIZES.start()))
                .max(f64::from(*UI_TEXT_SIZES.end()))
                .default_value(custom_text_size(cx))
                .small()
        });
        let scale_changed = cx.subscribe_in(
            &ui_text_size,
            window,
            |_, _, event: &NumberInputEvent, window, cx| {
                let (NumberInputEvent::Change(value) | NumberInputEvent::Submit(value)) = *event;
                // Within the input's limits, so it fits.
                #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                let px = value.round() as u16;
                app_settings::change(
                    |settings| {
                        settings.ui_size = UiSize::Custom;
                        settings.ui_text_size = Some(px);
                    },
                    window,
                    cx,
                );
            },
        );
        let shortcuts = keys::shortcut_table(cx.weak_entity(), cx);
        let keymap_search = cx.new(|cx| {
            TextInput::new(window, cx)
                .placeholder("Search by action, group or keys")
                .prefix_icon(IconName::Search)
                .small()
        });
        let search_changed = cx.subscribe(&keymap_search, |this, _, event: &InputEvent, cx| {
            if let InputEvent::Change(text) = event {
                this.search_shortcuts(text, cx);
            }
        });
        let sample = cx.new(|cx| sample_editor(window, cx));
        let assistant = assistant::AssistantInputs::new(window, cx);
        let mut view = Self {
            focus_handle,
            section: Section::default(),
            recording: None,
            keymap_note: None,
            intercept: None,
            shortcuts,
            keymap_search,
            search_keys: None,
            recording_search: false,
            ui_text_size,
            search,
            sample,
            assistant,
            _search_changed: [search_changed, searched],
            _scale_changed: scale_changed,
        };
        view.sync_assistant(cx);
        view
    }

    /// A reset or another window may have changed it.
    fn sync_ui_text_size(&mut self, cx: &mut Context<Self>) {
        let px = custom_text_size(cx);
        self.ui_text_size.update(cx, |input, cx| {
            if (input.value() - px).abs() >= 0.5 {
                input.set_value(px, cx);
            }
        });
    }

    /// Shows `section`, ending a search.
    pub fn show(&mut self, section: Section, cx: &mut Context<Self>) {
        self.section = section;
        self.stop_recording();
        self.assistant.conceal(cx);
        self.search.update(cx, |search, cx| search.set_text("", cx));
        cx.notify();
    }

    fn stop_recording(&mut self) {
        self.recording = None;
        self.recording_search = false;
        self.intercept = None;
    }

    /// Escape: leaves a field, hiding a key shown, else ends a search, else closes Settings.
    fn dismiss(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let in_field = self.assistant.is_in_use(window, cx)
            || self.keymap_search.focus_handle(cx).is_focused(window)
            || self
                .ui_text_size
                .focus_handle(cx)
                .contains_focused(window, cx);
        if in_field {
            self.assistant.conceal(cx);
            window.focus(&self.focus_handle, cx);
            return;
        }
        if self.query(cx).is_none() {
            window.dispatch_action(Box::new(CloseSettings), cx);
            return;
        }
        // What had the focus may go with the search.
        window.focus(&self.search.focus_handle(cx), cx);
        self.search.update(cx, |search, cx| search.set_text("", cx));
        cx.notify();
    }

    /// What is searched for, if anything.
    fn query(&self, cx: &App) -> Option<String> {
        let query = self.search.read(cx).text().trim().to_owned();
        (!query.is_empty()).then_some(query)
    }

    fn render_nav(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let c = cx.theme().colors;
        let searching = self.query(cx).is_some();
        let groups = Section::GROUPS.map(|sections| {
            SidebarGroup::unlabeled().items(sections.iter().map(|&section| {
                SidebarItem::new(section.label(), section.label())
                    .icon(section.icon())
                    .active(section == self.section && !searching)
                    .on_click(cx.listener(move |this, _, _, cx| this.show(section, cx)))
            }))
        });
        let back = Button::new("settings-back")
            .icon(IconName::ArrowLeft)
            .label("Back")
            .ghost()
            .xsmall()
            .on_click(cx.listener(|this, _, window, cx| {
                // The action goes up from the focus, which may be on what no longer shows.
                window.focus(&this.focus_handle, cx);
                window.dispatch_action(Box::new(CloseSettings), cx);
            }));
        div()
            .flex()
            .flex_col()
            .flex_none()
            .w(px(NAV_WIDTH * ui::theme::ui_scale()))
            .h_full()
            .bg(c.panel)
            .border_r_1()
            .border_color(c.border)
            .child(
                TitleBar::new()
                    .height(window_options::TITLE_BAR)
                    .transparent()
                    .controls(window_options::title_bar_controls(true))
                    .pr_2()
                    .when(!cfg!(target_os = "macos"), gpui::Styled::pl_2)
                    .child(
                        div()
                            .id("settings-back-area")
                            .debug_selector(|| "settings-back".into())
                            // The bar is a drag area: the button takes its own clicks.
                            .occlude()
                            .child(back),
                    ),
            )
            .child(div().px_2().pt_1().child(self.search.clone()))
            .child(
                div().flex_1().min_h_0().child(
                    Sidebar::new("settings-nav")
                        .fluid(true)
                        .border(false)
                        .small()
                        .groups(groups),
                ),
            )
    }

    /// A section's settings, but for the shortcuts, which are a table.
    fn section_form(&self, section: Section, cx: &mut App) -> Form {
        let form = Form::new().title(section.label()).rows();
        match section {
            Section::Appearance => {
                let fonts = crate::platform::fonts::installed(cx);
                self.appearance_section(form, &fonts, cx)
            }
            Section::Editor => {
                let fonts = crate::platform::fonts::installed(cx);
                editor_section(form, &self.sample, &fonts.monospace, cx)
            }
            Section::Data => data_section(form, cx),
            Section::Assistant => self.assistant.section(form, cx),
            Section::Snippets => snippets::snippets(form, cx),
            Section::Warnings => fields::warnings(form, cx),
            Section::General => fields::general(form, cx),
            Section::About => about::about(form, cx),
            Section::Keymap => form,
        }
    }

    fn render_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let form = self
            .section_form(self.section, cx)
            .description(self.section.description());
        if self.section != Section::Keymap {
            return form.into_any_element();
        }
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(form)
            .child(div().flex_1().min_h_0().child(self.render_keymap(cx)))
            .into_any_element()
    }

    /// What `query` finds, under the names of its sections.
    fn render_found(&self, query: &str, cx: &mut Context<Self>) -> AnyElement {
        let mut found = Vec::new();
        for &section in Section::GROUPS.into_iter().flatten() {
            let form = if section == Section::Keymap {
                Self::found_shortcuts(query, cx)
                    .map(|field| self.section_form(section, cx).field(field))
            } else {
                self.section_form(section, cx).matching(query)
            };
            found.extend(form);
        }
        if found.is_empty() {
            return EmptyState::new()
                .icon(IconName::Search)
                .title("No settings found")
                .description(format!("Nothing is called \u{201c}{query}\u{201d}."))
                .into_any_element();
        }
        div()
            .debug_selector(|| "settings-found".into())
            .flex()
            .flex_col()
            .gap_6()
            .children(found)
            .into_any_element()
    }

    fn appearance_section(
        &self,
        form: Form,
        fonts: &crate::platform::fonts::Installed,
        cx: &App,
    ) -> Form {
        let reset = |field, id, reset: fields::Reset| fields::resettable(field, id, reset, cx);
        let size = FormGroup::new().title("Size and font").field(reset(
            fields::ui_size_field(cx),
            "reset-ui-size",
            |s, d| s.ui_size = d.ui_size,
        ));
        // Its own row, while Custom is picked.
        let size = match fields::ui_text_size_field(&self.ui_text_size, cx) {
            Some(field) => size.field(field),
            None => size,
        };
        let size = size.field(reset(
            fields::ui_font_field(fonts, cx),
            "reset-ui-font",
            |s, d| s.ui_font.clone_from(&d.ui_font),
        ));
        let theme = FormGroup::new()
            .title("Theme")
            .field(reset(style_field(cx), "reset-style", |s, d| {
                s.style = d.style;
            }))
            .field(reset(appearance_field(cx), "reset-appearance", |s, d| {
                s.appearance = d.appearance;
            }))
            .field(reset(
                theme_field(ThemeMode::Light, cx),
                "reset-light-theme",
                |s, d| s.themes.light.clone_from(&d.themes.light),
            ))
            .field(reset(
                theme_field(ThemeMode::Dark, cx),
                "reset-dark-theme",
                |s, d| s.themes.dark.clone_from(&d.themes.dark),
            ));
        // Only where Omarchy is installed.
        let theme = match fields::follow_omarchy_field(cx) {
            Some(field) => theme.field(reset(field, "reset-follow-omarchy", |s, d| {
                s.follow_omarchy = d.follow_omarchy;
            })),
            None => theme,
        };
        form.group(size).group(theme)
    }
}

/// The typed size, or where Custom would start from.
fn custom_text_size(cx: &App) -> f64 {
    let settings = app_settings::current(cx);
    f64::from(
        settings
            .ui_text_size
            .unwrap_or_else(|| settings.ui_size.text_size()),
    )
}

/// `switch` as tall as the other controls, so its label lines up with it.
fn switch_row(switch: Switch) -> impl IntoElement {
    div()
        .h(Size::Small.control_height())
        .flex()
        .items_center()
        .child(switch)
}

/// The SQL sample over the editor's settings: only looked at, so no clicks or Tab reach it.
fn sample_editor(window: &mut Window, cx: &mut Context<Editor>) -> Editor {
    let mut editor = Editor::new(window, cx)
        .language(Language::Sql)
        .borderless(true)
        .focus_ring(false)
        .status_bar(false)
        .inert();
    editor.set_text(SAMPLE_SQL, cx);
    follow_editor_settings(&mut editor, cx);
    cx.observe_global::<AppSettings>(follow_editor_settings)
        .detach();
    editor
}

fn style_field(cx: &App) -> Field {
    let colors = cx.theme().colors;
    let item = |style: DesignStyle| {
        LookItem::new(style.key(), style.label(), colors).style(control_style(style))
    };
    Field::new(
        LookPicker::new("style")
            .items(DesignStyle::ALL.map(item))
            .value(app_settings::current(cx).style.key())
            .on_change(|key: &SharedString, window, cx| {
                if let Some(style) = DesignStyle::from_key(key) {
                    app_settings::change(|settings| settings.style = style, window, cx);
                }
            }),
    )
    .label("Style")
    .description("How buttons, tabs, lists and tables look. Colors and light or dark stay yours.")
}

fn appearance_field(cx: &App) -> Field {
    let (light, dark) = (
        mode_colors(ThemeMode::Light, cx),
        mode_colors(ThemeMode::Dark, cx),
    );
    let item = |appearance: Appearance| {
        // "Match the system" is too long under a picture.
        let label = match appearance {
            Appearance::System => "System",
            Appearance::Light | Appearance::Dark => appearance.label(),
        };
        let item = |colors| LookItem::new(appearance.key(), label, colors);
        match appearance {
            Appearance::System => item(light).or(dark),
            Appearance::Light => item(light),
            Appearance::Dark => item(dark),
        }
    };
    Field::new(
        LookPicker::new("appearance")
            .items(Appearance::ALL.map(item))
            .value(app_settings::appearance(cx).key())
            .on_change(|key: &SharedString, window, cx| {
                if let Some(appearance) = Appearance::from_key(key) {
                    app_settings::change(
                        |settings| settings.pick_appearance(appearance),
                        window,
                        cx,
                    );
                }
            }),
    )
    .label("Mode")
    .description("Light, dark, or the system's.")
}

fn theme_field(mode: ThemeMode, cx: &App) -> Field {
    let (id, label, description) = match mode {
        ThemeMode::Light => (
            "light-theme",
            "Light theme",
            "Shown while the mode is light.",
        ),
        ThemeMode::Dark => ("dark-theme", "Dark theme", "Shown while the mode is dark."),
    };
    let picker = ThemePicker::new(id, mode)
        // An id this build doesn't know shows Default, as the theme itself does.
        .value(named_theme(app_settings::current(cx), mode))
        .on_change(move |theme, window, cx| {
            let picked = theme.map(|theme| theme.id);
            app_settings::change(
                |settings| {
                    set_named_theme(settings, mode, picked);
                    // A theme picked by hand stops following Omarchy.
                    settings.follow_omarchy = false;
                },
                window,
                cx,
            );
        });
    Field::new(picker).label(label).description(description)
}

fn vim_field(cx: &App) -> Field {
    Field::new(switch_row(
        Switch::new("vim-mode")
            .checked(app_settings::vim_mode(cx))
            .on_change(|enabled, window, cx| {
                let enabled = *enabled;
                app_settings::change(|settings| settings.vim_mode = enabled, window, cx);
            }),
    ))
    .label("Vim mode")
    .description("Vim keys wherever you edit SQL or JSON, with normal, insert and visual modes.")
}

fn diagram_fields(cx: &App) -> [Field; 3] {
    let look = app_settings::diagram(cx);
    [
        Field::new(
            Select::new("diagram-lines")
                .items(DiagramLines::ALL.map(|lines| SelectItem::new(lines.key(), lines.label())))
                .value(Some(look.lines.key()))
                .width(px(LINES_WIDTH))
                .small()
                .on_change(|key: &SharedString, window, cx| {
                    if let Some(lines) = DiagramLines::from_key(key) {
                        app_settings::change(|settings| settings.diagram.lines = lines, window, cx);
                    }
                }),
        )
        .label("Lines")
        .description("How a relation runs from a key to the table it references."),
        diagram_switch("diagram-minimap", look.minimap, |look, on| {
            look.minimap = on;
        })
        .label("Minimap")
        .description("A map of the whole diagram in the corner."),
        diagram_switch("diagram-flow", look.flow, |look, on| look.flow = on)
            .label("Flow")
            .description("Animates the relations toward the tables they reference."),
    ]
}

fn diagram_switch(id: &'static str, checked: bool, set: fn(&mut DiagramSettings, bool)) -> Field {
    Field::new(switch_row(Switch::new(id).checked(checked).on_change(
        move |on, window, cx| {
            let on = *on;
            app_settings::change(|settings| set(&mut settings.diagram, on), window, cx);
        },
    )))
}

impl Focusable for SettingsView {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.search.focus_handle(cx)
    }
}

impl Render for SettingsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = cx.theme().colors;
        let query = self.query(cx);
        let keymap = query.is_none() && self.section == Section::Keymap;
        let width = if keymap { KEYMAP_WIDTH } else { CONTENT_WIDTH };
        let (pane, content) = match &query {
            Some(query) => ("found", self.render_found(query, cx)),
            None => (self.section.label(), self.render_section(cx)),
        };
        div()
            .id("settings")
            .key_context(KEY_CONTEXT)
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(|this, _: &Dismiss, window, cx| this.dismiss(window, cx)))
            .size_full()
            .flex()
            .bg(c.background)
            .text_color(c.foreground)
            .font_family(cx.theme().font_family.clone())
            .child(self.render_nav(cx))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(
                        TitleBar::new()
                            .height(window_options::TITLE_BAR)
                            .transparent()
                            .controls(window_options::title_bar_controls(false)),
                    )
                    .child(
                        div()
                            // By section, so each keeps its own scrolling.
                            .id(pane)
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .px_4()
                            .pb_4()
                            .child(
                                div()
                                    .w_full()
                                    .max_w(px(width * ui::theme::ui_scale()))
                                    .mx_auto()
                                    .when(keymap, gpui::Styled::h_full)
                                    .child(content),
                            ),
                    ),
            )
    }
}

fn editor_section(form: Form, sample: &Entity<Editor>, fonts: &[SharedString], cx: &App) -> Form {
    let sample = div()
        .debug_selector(|| "editor-sample".into())
        // Clear of the card's rounded corners.
        .py_2()
        .child(
            div()
                .h(sample.read(cx).line_height() * SAMPLE_LINES)
                .child(sample.clone()),
        );
    let reset = |field, id, reset: fields::Reset| fields::resettable(field, id, reset, cx);
    form.group(
        FormGroup::new()
            .title("Text")
            .child(sample)
            .field(reset(
                fields::editor_font_field(fonts, cx),
                "reset-editor-font",
                |s, d| s.editor.font.clone_from(&d.editor.font),
            ))
            .field(reset(
                fields::editor_text_field(cx),
                "reset-editor-text",
                |s, d| {
                    s.editor.font_size = d.editor.font_size;
                    s.editor.line_spacing = d.editor.line_spacing;
                },
            )),
    )
    .group(
        FormGroup::new()
            .title("Editing")
            .field(reset(
                fields::tab_size_field(cx),
                "reset-tab-size",
                |s, d| s.editor.tab_size = d.editor.tab_size,
            ))
            .field(reset(
                fields::soft_wrap_field(cx),
                "reset-soft-wrap",
                |s, d| s.editor.soft_wrap = d.editor.soft_wrap,
            ))
            .field(reset(
                fields::line_numbers_field(cx),
                "reset-line-numbers",
                |s, d| s.editor.line_numbers = d.editor.line_numbers,
            ))
            .field(reset(
                fields::check_sql_field(cx),
                "reset-check-sql",
                |s, d| s.editor.check_sql = d.editor.check_sql,
            ))
            .field(reset(vim_field(cx), "reset-vim", |s, d| {
                s.vim_mode = d.vim_mode;
            })),
    )
}

fn data_section(form: Form, cx: &App) -> Form {
    let reset = |field, id, reset: fields::Reset| fields::resettable(field, id, reset, cx);
    let [rows, page] = fields::limits_fields(cx);
    form.group(
        FormGroup::new()
            .title("Results")
            .field(reset(fields::density_field(cx), "reset-density", |s, d| {
                s.grid_density = d.grid_density;
            }))
            .field(reset(rows, "reset-row-limit", |s, d| {
                s.query.row_limit = d.query.row_limit;
            }))
            .field(reset(page, "reset-page-size", |s, d| {
                s.query.page_size = d.query.page_size;
            }))
            .field(reset(
                fields::table_sql_field(cx),
                "reset-table-sql",
                |s, d| s.query.table_sql = d.query.table_sql,
            )),
    )
    .group(FormGroup::new().title("Scripts").field(reset(
        fields::script_errors_field(cx),
        "reset-script-errors",
        |s, d| s.query.script_errors = d.query.script_errors,
    )))
    .group(FormGroup::new().title("Map").field(reset(
        street_map_field(cx),
        "reset-street-map",
        |s, d| s.map.street_map = d.map.street_map,
    )))
    .group(diagram_group(cx))
}

fn diagram_group(cx: &App) -> FormGroup {
    let reset = |field, id, reset: fields::Reset| fields::resettable(field, id, reset, cx);
    let [lines, minimap, flow] = diagram_fields(cx);
    FormGroup::new()
        .title("Diagram")
        .field(reset(lines, "reset-diagram-lines", |s, d| {
            s.diagram.lines = d.diagram.lines;
        }))
        .field(reset(minimap, "reset-diagram-minimap", |s, d| {
            s.diagram.minimap = d.diagram.minimap;
        }))
        .field(reset(flow, "reset-diagram-flow", |s, d| {
            s.diagram.flow = d.diagram.flow;
        }))
}

fn street_map_field(cx: &App) -> Field {
    let on = app_settings::map(cx).street_map;
    Field::new(switch_row(Switch::new("street-map").checked(on).on_change(
        |on, window, cx| {
            let on = *on;
            app_settings::change(|settings| settings.map.street_map = on, window, cx);
        },
    )))
    .label("Street map")
    .description(
        "Draw OpenStreetMap's streets under shapes in longitude and latitude. Kagi then \
         fetches map tiles from the internet and keeps them a week. Off, the map stays \
         offline, with land and borders only.",
    )
}
