//! The editor statements are written in, in a query tab and over a table's rows: its look, its completions.

use gpui::{App, AppContext as _, Context, Entity, SharedString, Window};
use kagi_core::{Catalog, Dialect, Engine, QueryGrammar, mentions_join};
use ui::prelude::*;

use super::completions;
use crate::{
    state::{
        app_settings,
        session::LiveSession,
        snippets::{self, UserSnippets},
    },
    views::workspace::join_keys::JoinKeys,
};

/// How far around the cursor a join is looked for.
const JOIN_WINDOW: usize = 64;

/// What `engine`'s queries are colored as.
pub fn code_language(engine: Engine) -> Language {
    match engine.query_grammar() {
        QueryGrammar::MongoCommands | QueryGrammar::ElasticRequests => Language::Json,
        QueryGrammar::Lines(_) => Language::Redis,
        QueryGrammar::Sql(_) => Language::Sql,
    }
}

/// An editor for what `engine` runs, following the editor preferences and snippets as they change.
pub fn new_editor(
    session: &LiveSession,
    engine: Engine,
    window: &mut Window,
    cx: &mut App,
) -> Entity<Editor> {
    // SQL completions would only mislead where the engine takes JSON or line commands.
    let dialect = Dialect::of(engine);
    let language = code_language(engine);
    cx.new(|cx| {
        let mut editor = Editor::new(window, cx)
            .language(language)
            .language_label(session.type_label(engine))
            .borderless(true)
            .focus_ring(false)
            // Every engine's query tab completes: SQL, JSON, the line commands.
            .auto_complete(engine.has_queries())
            .completion_triggers(['.']);
        follow_settings(&mut editor, cx);
        follow_snippets(&mut editor, dialect, cx);
        cx.observe_global::<app_settings::AppSettings>(follow_settings)
            .detach();
        cx.observe_global::<UserSnippets>(move |editor, cx| follow_snippets(editor, dialect, cx))
            .detach();
        editor
    })
}

/// An editor for `text` in `language`, following the editor preferences as they change, Vim mode included.
pub fn text_editor(
    language: Language,
    text: String,
    window: &mut Window,
    cx: &mut App,
) -> Entity<Editor> {
    cx.new(|cx| {
        let mut editor = Editor::new(window, cx)
            .language(language)
            .borderless(true)
            .focus_ring(false);
        editor.set_text(text, cx);
        follow_settings(&mut editor, cx);
        cx.observe_global::<app_settings::AppSettings>(follow_settings)
            .detach();
        editor
    })
}

/// The user's snippets first; none without SQL.
fn follow_snippets(editor: &mut Editor, dialect: Option<Dialect>, cx: &App) {
    let own = dialect.map_or_default(|dialect| snippets::for_dialect(dialect, cx));
    editor.set_snippets(own.iter().map(snippets::to_editor).collect());
}

/// Gives `editor` the editor preferences; its size follows the UI size.
pub fn follow_settings(editor: &mut Editor, cx: &mut Context<Editor>) {
    let settings = app_settings::editor(cx);
    editor.set_vim_mode(app_settings::vim_mode(cx), cx);
    editor.set_font(
        settings.font.clone().map(SharedString::from),
        Some(gpui::px(f32::from(settings.font_size())) * ui::theme::ui_scale()),
        settings.line_spacing(),
        cx,
    );
    editor.set_tab_size(settings.tab_size(), cx);
    editor.set_soft_wrap(settings.soft_wrap, cx);
    editor.set_line_numbers(settings.line_numbers, cx);
}

/// What completions are made from.
#[derive(Clone)]
pub struct Completing {
    /// The session the keys are read through.
    pub session: LiveSession,
    /// The schema.
    pub catalog: Entity<Catalog>,
    /// Its foreign keys.
    pub join_keys: Entity<JoinKeys>,
    /// The database's kind.
    pub engine: Engine,
}

impl Completing {
    /// Offers the completions at the cursor of `editor`.
    pub fn offer(&self, editor: &Entity<Editor>, cx: &mut App) {
        editor.update(cx, |editor, cx| {
            let position = editor.cursor_lsp_position();
            let (catalog, joins) = (self.catalog.read(cx), self.join_keys.read(cx).graph());
            completions(
                catalog,
                joins,
                self.engine.query_grammar(),
                editor,
                position,
            )
            .show(editor, cx);
        });
    }

    /// Offers them again where the menu is open, as what they're made from changed.
    pub fn refresh(&self, editor: &Entity<Editor>, cx: &mut App) {
        if editor.read(cx).is_completing() {
            self.offer(editor, cx);
        }
    }

    /// Starts reading the schema's foreign keys the first time the SQL mentions a join.
    pub fn read_join_keys(&self, editor: &Entity<Editor>, cx: &mut App) {
        if Dialect::of(self.engine).is_none() || !self.join_keys.read(cx).unread() {
            return;
        }
        // Only around the cursor: not the whole text on every keystroke.
        let editor = editor.read(cx);
        let text = editor.text();
        let cursor = editor
            .position_to_offset(editor.cursor_lsp_position())
            .min(text.len());
        let start = text.floor_char_boundary(cursor.saturating_sub(JOIN_WINDOW));
        let end = text.ceil_char_boundary((cursor + JOIN_WINDOW).min(text.len()));
        if text.get(start..end).is_some_and(mentions_join) {
            self.join_keys
                .update(cx, |keys, cx| keys.read(&self.session, &self.catalog, cx));
        }
    }
}
