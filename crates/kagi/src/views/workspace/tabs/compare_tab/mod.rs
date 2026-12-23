/*!
 * The Compare tab: a schema of this connection against one of any open session.
 * Its SQL is copied, never run: this tab's session may not be the target's.
 */

mod rows;
mod schema;
mod toolbar;

use std::rc::Rc;

use crate::views::bottom_bar::BOTTOM_BAR;
use gpui::{
    App, Context, Entity, FocusHandle, Focusable, IntoElement, Render, SharedString, Task, Window,
    div, prelude::*, px,
};
use kagi_core::{Catalog, Dialect};
use ui::{ScriptError, prelude::*};

use crate::state::session::LiveSession;
use crate::views::workspace::default_namespace;

/// The toolbar fits a window of the default size with every picker shown.
const PICKER_WIDTH: f32 = 120.;
const TARGET_WIDTH: f32 = 240.;

/// A session the tab compares, as the shell lists the open ones.
#[derive(Clone)]
pub struct CompareSide {
    /// Which session it is, as no other: the connection's id and database.
    pub key: SharedString,
    /// The connection's name, and the database when it isn't its own.
    pub label: SharedString,
    /// Its session.
    pub session: LiveSession,
    /// Its schema, as its workspace holds it.
    pub catalog: Entity<Catalog>,
    /// Its SQL; `None` for an engine without (Redis, MongoDB).
    pub dialect: Option<Dialect>,
}

/// Lists the open sessions to compare with, this one among them.
pub type Peers = Rc<dyn Fn(&App) -> Vec<CompareSide>>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    Schema,
    Rows,
}

impl Mode {
    const ALL: [Self; 2] = [Self::Schema, Self::Rows];

    fn key(self) -> &'static str {
        match self {
            Self::Schema => "schema",
            Self::Rows => "rows",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Schema => "Schema",
            Self::Rows => "Rows",
        }
    }
}

enum Outcome {
    Idle,
    Refused(SharedString),
    Loading,
    Done {
        mode: Mode,
        differing: usize,
        script: SharedString,
        unreadable: usize,
    },
}

/// A comparison of two schemas.
pub struct CompareTab {
    /// This tab's own session: what the target is brought in line with.
    source: CompareSide,
    source_namespace: String,
    peers: Peers,
    /// A peer's key and a schema of it.
    target: Option<(SharedString, String)>,
    diff: Entity<DiffView>,
    mode: Mode,
    table: Option<String>,
    rows: Entity<RowDiffView>,
    outcome: Outcome,
    load: Option<Task<()>>,
    focus_handle: FocusHandle,
}

impl CompareTab {
    /// A tab comparing `namespace` of `source` with a schema of a peer.
    pub fn new(
        source: CompareSide,
        namespace: String,
        peers: Peers,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            source,
            source_namespace: namespace,
            peers,
            target: None,
            diff: cx.new(DiffView::new),
            mode: Mode::Schema,
            table: None,
            rows: cx.new(RowDiffView::new),
            outcome: Outcome::Idle,
            load: None,
            focus_handle: cx.focus_handle(),
        }
    }

    /// Whether keyboard focus is in this tab.
    pub fn has_focus(&self, window: &Window, cx: &App) -> bool {
        self.focus_handle.contains_focused(window, cx)
    }

    /// Focuses the tab.
    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        self.focus_handle.focus(window, cx);
    }

    /// The one picked, else the first other session, else this one.
    fn target(&self, peers: &[CompareSide], cx: &App) -> Option<(CompareSide, String)> {
        let (key, namespace) = if let Some((key, namespace)) = &self.target {
            (key.clone(), namespace.clone())
        } else {
            let peer = peers
                .iter()
                .find(|peer| peer.key != self.source.key)
                .or_else(|| peers.first())?;
            (peer.key.clone(), default_namespace(peer.catalog.read(cx)))
        };
        let peer = peers.iter().find(|peer| peer.key == key)?;
        Some((peer.clone(), namespace))
    }

    /// Compares at once, as the Compare button does: `table`'s rows when given.
    #[cfg(feature = "snapshot")]
    pub fn run(&mut self, table: Option<&str>, cx: &mut Context<Self>) {
        if let Some(table) = table {
            self.mode = Mode::Rows;
            self.table = Some(table.to_owned());
        }
        self.compare(cx);
    }

    fn compare(&mut self, cx: &mut Context<Self>) {
        let peers = (self.peers)(cx);
        let Some((target, target_namespace)) = self.target(&peers, cx) else {
            return;
        };
        if target.key == self.source.key && target_namespace == self.source_namespace {
            self.refuse(
                "That's this schema itself: pick another schema, or open another connection to \
                 compare with.",
                cx,
            );
            return;
        }
        match self.mode {
            Mode::Schema => self.compare_schemas(target, target_namespace, cx),
            Mode::Rows => self.compare_rows(&target, &target_namespace, cx),
        }
    }

    fn refuse(&mut self, why: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.outcome = Outcome::Refused(why.into());
        cx.notify();
    }

    fn compare_rows(
        &mut self,
        target: &CompareSide,
        target_namespace: &str,
        cx: &mut Context<Self>,
    ) {
        let Some(name) = self.table.clone() else {
            self.refuse("Pick a table to compare its rows.", cx);
            return;
        };
        let Some(source_table) = rows::table(&self.source, &self.source_namespace, &name, cx)
        else {
            self.refuse(
                format!("This schema has no table {name}, as last read."),
                cx,
            );
            return;
        };
        let Some(target_table) = rows::table(target, target_namespace, &name, cx) else {
            self.refuse(
                format!(
                    "{} has no table {name} in {target_namespace}, as last read.",
                    target.label
                ),
                cx,
            );
            return;
        };
        let key: Vec<SharedString> = source_table
            .columns
            .iter()
            .filter(|c| c.primary_key)
            .map(|c| c.name.clone().into())
            .collect();
        if key.is_empty() {
            self.refuse(
                format!("{name} has no primary key to match its rows by."),
                cx,
            );
            return;
        }
        let source_read = rows::read(&self.source, &self.source_namespace, source_table, cx);
        let target_read = rows::read(target, target_namespace, target_table, cx);
        let options = target
            .dialect
            .map(|dialect| rows::script_options(dialect, target_namespace, &name));
        self.outcome = Outcome::Loading;
        cx.notify();
        self.load = Some(cx.spawn(async move |this, cx| {
            let (source, target) = (source_read.await, target_read.await);
            this.update(cx, |this, cx| {
                let (source, target) = match (source, target) {
                    (Ok(source), Ok(target)) => (source, target),
                    (Err(why), _) | (_, Err(why)) => {
                        this.refuse(why, cx);
                        return;
                    }
                };
                this.rows = cx.new(|cx| RowDiffView::new(cx).results(target, source, key));
                let view = this.rows.read(cx);
                let stats = view.stats();
                let script = match options.map(|options| view.sync_script(&options)) {
                    Some(Ok(script)) => script.text,
                    Some(Err(ScriptError::NotKeyed)) => {
                        "-- No statements: the rows weren't matched by a key.".into()
                    }
                    Some(Err(ScriptError::NoTable)) => {
                        "-- No statements: the table has no name.".into()
                    }
                    None => String::new(),
                };
                this.outcome = Outcome::Done {
                    mode: Mode::Rows,
                    differing: stats.added + stats.removed + stats.changed,
                    script: script.into(),
                    unreadable: 0,
                };
                cx.notify();
            })
            .ok();
        }));
    }

    fn render_body(&self, cx: &App) -> gpui::AnyElement {
        let c = cx.theme().colors;
        let note = |text: SharedString| {
            div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .text_xs()
                .text_color(c.muted_foreground)
                .child(text)
                .into_any_element()
        };
        match &self.outcome {
            Outcome::Idle => note("Pick the schemas, then Compare.".into()),
            Outcome::Loading => note("Reading both schemas\u{2026}".into()),
            Outcome::Refused(why) => note(why.clone()),
            Outcome::Done { script, mode, .. } => div()
                .size_full()
                .flex()
                .flex_col()
                .child(div().flex_1().min_h_0().child(match mode {
                    Mode::Schema => self.diff.clone().into_any_element(),
                    Mode::Rows => self.rows.clone().into_any_element(),
                }))
                .when(!script.is_empty(), |body| {
                    body.child(
                        div()
                            .id("compare-sql")
                            .flex_none()
                            .h(px(180.))
                            .overflow_y_scroll()
                            .px_2()
                            .border_t_1()
                            .border_color(c.border)
                            .text_xs()
                            .children(
                                script
                                    .lines()
                                    .map(|line| SharedString::from(line.to_owned())),
                            ),
                    )
                })
                .into_any_element(),
        }
    }

    fn summary(&self) -> String {
        match &self.outcome {
            Outcome::Done {
                mode: Mode::Rows,
                differing,
                ..
            } => match differing {
                0 => "The rows are alike".to_owned(),
                1 => "1 row differs \u{b7} matched by the primary key".to_owned(),
                n => format!("{n} rows differ \u{b7} matched by the primary key"),
            },
            Outcome::Done {
                mode: Mode::Schema,
                differing,
                unreadable,
                ..
            } => {
                let mut parts = vec![match differing {
                    0 => "The schemas' tables are alike".to_owned(),
                    1 => "1 table differs".to_owned(),
                    n => format!("{n} tables differ"),
                }];
                if *unreadable > 0 {
                    parts.push(format!("{unreadable} unreadable"));
                }
                parts.push("views and routines aren't compared".into());
                parts.join(" \u{b7} ")
            }
            _ => String::new(),
        }
    }
}

fn namespaces(catalog: &Entity<Catalog>, cx: &App) -> Vec<String> {
    catalog
        .read(cx)
        .namespaces
        .iter()
        .map(|ns| ns.name.clone())
        .collect()
}

impl Focusable for CompareTab {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for CompareTab {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = cx.theme().colors;
        let peers = (self.peers)(cx);
        div()
            .track_focus(&self.focus_handle)
            .size_full()
            .flex()
            .flex_col()
            .child(self.render_toolbar(&peers, cx))
            .child(div().flex_1().min_h_0().child(self.render_body(cx)))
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

#[cfg(test)]
mod tests {
    use gpui::TestAppContext;
    use kagi_core::{ConnectionId, ConnectionProfile, Engine, QueryRequest};
    use kagi_drivers::driver_for;

    use super::{toolbar::target_value, *};

    fn side(dir: &std::path::Path, key: &str, cx: &mut TestAppContext) -> CompareSide {
        let path = dir.join(format!("{key}.db"));
        std::fs::write(&path, b"").unwrap();
        let profile = ConnectionProfile {
            group: None,
            id: ConnectionId(key.into()),
            name: key.into(),
            engine: Engine::Sqlite,
            host: path.to_string_lossy().into_owned(),
            port: None,
            database: None,
            username: None,
            password: None,
            color: None,
            srv: false,
            ssh: None,
            tls: kagi_core::TlsOptions::default(),
            safe_mode: kagi_core::SafeMode::Off,
            commit: kagi_core::CommitMode::Auto,
            via: None,
            database_type: None,
            object_store: None,
            mqtt: None,
            nats: None,
            kafka: None,
        };
        let mut session = driver_for(Engine::Sqlite)
            .unwrap()
            .connect(&profile, None)
            .unwrap();
        session
            .execute(&QueryRequest {
                text: "CREATE TABLE t (id INTEGER PRIMARY KEY)".into(),
                row_limit: None,
            })
            .unwrap();
        let catalog = session.catalog().unwrap();
        CompareSide {
            key: key.to_owned().into(),
            label: key.to_owned().into(),
            session: LiveSession::new(session),
            catalog: cx.new(|_| catalog),
            dialect: Some(Dialect::Sqlite),
        }
    }

    #[gpui::test]
    fn the_target_starts_at_another_session_and_a_pick_forgets_the_last_comparison(
        cx: &mut TestAppContext,
    ) {
        let dir = tempfile::tempdir().unwrap();
        let (shop, logs) = (side(dir.path(), "shop", cx), side(dir.path(), "logs", cx));
        let both = vec![shop.clone(), logs];
        let peers: Peers = Rc::new(move |_| both.clone());
        let tab = cx.new(|cx| CompareTab::new(shop, "main".into(), peers.clone(), cx));
        let target = |cx: &mut TestAppContext| {
            tab.read_with(cx, |tab, cx| {
                let peers = (tab.peers)(cx);
                tab.target(&peers, cx)
                    .map(|(peer, namespace)| (peer.key.to_string(), namespace))
            })
        };
        assert_eq!(
            target(cx),
            Some(("logs".into(), "main".into())),
            "another session's schema first"
        );

        tab.update(cx, |tab, cx| {
            tab.pick_target(&target_value("shop", "main"), cx);
        });
        assert_eq!(target(cx), Some(("shop".into(), "main".into())));
        tab.update(cx, CompareTab::compare);
        tab.read_with(cx, |tab, _| {
            assert!(
                matches!(&tab.outcome, Outcome::Refused(why) if why.contains("this schema itself"))
            );
        });

        tab.update(cx, |tab, cx| {
            tab.pick_target(&target_value("logs", "main"), cx);
        });
        tab.read_with(cx, |tab, _| assert!(matches!(tab.outcome, Outcome::Idle)));
        assert_eq!(target(cx), Some(("logs".into(), "main".into())));

        tab.update(cx, |tab, cx| tab.pick_target("nonsense", cx));
        assert_eq!(target(cx), Some(("logs".into(), "main".into())));
    }
}
