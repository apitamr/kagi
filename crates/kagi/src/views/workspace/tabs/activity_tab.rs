/*!
 * The Activity tab: the server's sessions, read over a connection of its
 * own so it still answers while this one's statement is the one to stop.
 */

use crate::views::workspace::error_line;
use std::time::Duration;

use crate::views::bottom_bar::BOTTOM_BAR;
use crate::views::tool_bar::tool_bar;
use gpui::{
    App, Context, Entity, Focusable, IntoElement, Render, SharedString, Task, Window, div,
    prelude::*, px,
};
use kagi_core::{Activity, Engine, Kill, age_text, busiest_first};
use ui::{Column as GridColumn, prelude::*};

use crate::state::session::LiveSession;
use crate::views::workspace::ddl::{Question, Warning, confirm_statement};

const EVERY: Duration = Duration::from_secs(3);

/// The server's sessions, in a grid.
pub struct ActivityTab {
    session: Option<LiveSession>,
    engine: Engine,
    grid: Entity<Table>,
    shown: Vec<Activity>,
    live: bool,
    error: Option<SharedString>,
    /// Whether the server lists its sessions (Vitess doesn't).
    listed: bool,
    /// Drawn since Live last read: a tab out of sight reads nothing.
    drawn: bool,
    /// The read in flight; a new one replaces (and so drops) it.
    reading: Option<Task<()>>,
    _poll: Task<()>,
}

impl ActivityTab {
    /// A tab over a connection of its own, opened as `session` was.
    pub fn new(
        session: &LiveSession,
        engine: Engine,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let grid = cx.new(|cx| {
            Table::new(
                vec![
                    GridColumn::new("Id").width(px(110.)).resizable(),
                    GridColumn::new("User").width(px(120.)).resizable(),
                    GridColumn::new("Database").width(px(120.)).resizable(),
                    GridColumn::new("Client").width(px(150.)).resizable(),
                    GridColumn::new("State").width(px(150.)).resizable(),
                    GridColumn::new("Running").width(px(120.)).resizable(),
                    GridColumn::new("Query").width(px(520.)).resizable(),
                ],
                cx,
            )
            .xsmall()
            .borderless(true)
            .focus_ring(false)
            .resizable_columns(true)
            .cell_ranges(true)
            .striped(true)
            .empty_text("No sessions")
        });
        grid.update(cx, |grid, cx| grid.set_loading(true, cx));
        let side = session.side(cx);
        let poll = cx.spawn_in(window, async move |this, cx| {
            let session = match side.await {
                Ok(session) => session,
                Err(error) => {
                    this.update(cx, |this, cx| {
                        this.error = Some(error.to_string().into());
                        this.grid.update(cx, |grid, cx| grid.set_loading(false, cx));
                        cx.notify();
                    })
                    .ok();
                    return;
                }
            };
            if this
                .update(cx, |this, _| this.session = Some(session))
                .is_err()
            {
                return;
            }
            loop {
                let read = this.update(cx, |this, cx| {
                    let picked = !this.grid.read(cx).selected_rows().is_empty();
                    if this.live && this.drawn && !picked {
                        this.drawn = false;
                        this.read(cx);
                    }
                });
                if read.is_err() {
                    break;
                }
                cx.background_executor().timer(EVERY).await;
            }
        });
        Self {
            session: None,
            engine,
            grid,
            shown: Vec::new(),
            live: true,
            error: None,
            listed: true,
            // The first read comes before the first frame.
            drawn: true,
            reading: None,
            _poll: poll,
        }
    }

    /// Whether keyboard focus is in this tab.
    pub fn has_focus(&self, window: &Window, cx: &App) -> bool {
        self.grid
            .read(cx)
            .focus_handle(cx)
            .contains_focused(window, cx)
    }

    /// Focuses the grid.
    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        let handle = self.grid.read(cx).focus_handle(cx);
        handle.focus(window, cx);
    }

    /// The rows shown, for tests.
    #[cfg(test)]
    pub fn shown(&self) -> &[Activity] {
        &self.shown
    }

    fn read(&mut self, cx: &mut Context<Self>) {
        let Some(session) = &self.session else {
            return;
        };
        let task = session.activity(cx);
        self.reading = Some(cx.spawn(async move |this, cx| {
            let read = task.await;
            this.update(cx, |this, cx| {
                match read {
                    Ok(list) => {
                        this.error = None;
                        this.listed = list.is_some();
                        // A server that doesn't list its sessions never will.
                        this.live &= this.listed;
                        this.show(busiest_first(list.unwrap_or_default()), cx);
                    }
                    Err(error) => this.error = Some(error.to_string().into()),
                }
                this.grid.update(cx, |grid, cx| grid.set_loading(false, cx));
                this.reading = None;
                cx.notify();
            })
            .ok();
        }));
    }

    fn show(&mut self, list: Vec<Activity>, cx: &mut Context<Self>) {
        let rows = list
            .iter()
            .map(|activity| {
                let mut id = activity.id.clone();
                if activity.own {
                    id.push_str(" (you)");
                }
                vec![
                    id.into(),
                    activity.user.clone().into(),
                    activity.database.clone().into(),
                    activity.client.clone().into(),
                    activity.state.clone().into(),
                    activity.running.map_or_default(age_text).into(),
                    // One line in the grid; the whole text copies.
                    activity
                        .query
                        .split_whitespace()
                        .collect::<Vec<_>>()
                        .join(" ")
                        .into(),
                ]
            })
            .collect();
        self.grid.update(cx, |grid, cx| grid.set_rows(rows, cx));
        self.shown = list;
    }

    fn selected(&self, cx: &App) -> Option<&Activity> {
        let row = *self.grid.read(cx).selected_rows().first()?;
        self.shown.get(row).filter(|activity| !activity.own)
    }

    fn stop(&mut self, kill: Kill, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(activity), Some(session)) = (self.selected(cx).cloned(), self.session.clone())
        else {
            return;
        };
        let (title, action) = match kill {
            Kill::Query => ("Cancel the query of session", "Cancel query"),
            Kill::Session => ("Kill session", "Kill session"),
        };
        let question = Question {
            warning: Warning::Review,
            title: format!("{title} {}?", activity.id).into(),
            description: format!(
                "{} on {} from {}.",
                display(&activity.user),
                display(&activity.database),
                display(&activity.client)
            )
            .into(),
            sql: (!activity.query.trim().is_empty()).then(|| activity.query.trim().to_owned()),
            action,
            destructive: true,
        };
        let this = cx.weak_entity();
        confirm_statement(
            question,
            move |_, cx| {
                let task = session.kill(activity.id.clone(), kill, cx);
                cx.spawn(async move |cx| {
                    let done = task.await;
                    this.update(cx, |this, cx| {
                        if let Err(error) = done {
                            this.error = Some(error.to_string().into());
                        }
                        this.read(cx);
                    })
                    .ok();
                })
                .detach();
            },
            window,
            cx,
        );
    }

    fn render_toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let c = cx.theme().colors;
        let selected = self.selected(cx);
        let busy = selected.is_some_and(Activity::is_busy);
        let why = |enabled: bool, tip: &'static str| {
            if enabled {
                tip
            } else {
                "Select another session first"
            }
        };
        tool_bar("activity-toolbar", cx)
            .child(
                Button::new("activity-refresh")
                    .icon(IconName::RefreshCw)
                    .label("Refresh")
                    .outline()
                    .xsmall()
                    .disabled(self.session.is_none())
                    .on_click(cx.listener(|this, _, _, cx| this.read(cx))),
            )
            .child(
                Button::new("activity-live")
                    .icon(IconName::Clock)
                    .label("Live")
                    .outline()
                    .xsmall()
                    .when(self.live, Button::secondary)
                    .tooltip("Read the list again every few seconds, unless a row is picked")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.live = !this.live;
                        cx.notify();
                    })),
            )
            .child(div().h_4().mx_1().child(Separator::vertical()))
            .child(
                Button::new("activity-cancel")
                    .icon(IconName::Square)
                    .label("Cancel query")
                    .outline()
                    .xsmall()
                    .disabled(!busy)
                    .tooltip(why(busy, "Stop the selected session's running statement"))
                    .on_click(
                        cx.listener(|this, _, window, cx| this.stop(Kill::Query, window, cx)),
                    ),
            )
            .child(
                Button::new("activity-kill")
                    .icon(IconName::X)
                    .label("Kill session")
                    .outline()
                    .xsmall()
                    .disabled(selected.is_none() || !self.engine.kills_sessions())
                    .tooltip(if self.engine.kills_sessions() {
                        why(
                            selected.is_some(),
                            "Close the selected session's connection",
                        )
                    } else {
                        "MongoDB stops operations, not connections: cancel the query"
                    })
                    .on_click(
                        cx.listener(|this, _, window, cx| this.stop(Kill::Session, window, cx)),
                    ),
            )
            .child(div().flex_1())
            .children(self.session.as_ref().filter(|s| !s.can_reopen()).map(|_| {
                div()
                    .min_w_0()
                    .truncate()
                    .text_xs()
                    .text_color(c.muted_foreground)
                    .child("Shared connection: a stop waits its turn")
            }))
            .children(self.error.clone().map(|error| error_line(error, cx)))
    }

    fn render_bottom_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let c = cx.theme().colors;
        let busy = self.shown.iter().filter(|a| a.is_busy() && !a.own).count();
        let n = self.shown.len();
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
            .child(if self.listed {
                format!(
                    "{n} session{} \u{b7} {busy} running",
                    if n == 1 { "" } else { "s" }
                )
            } else {
                "This server doesn't list its sessions".to_owned()
            })
    }
}

fn display(text: &str) -> &str {
    if text.is_empty() { "\u{2014}" } else { text }
}

impl Render for ActivityTab {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.drawn = true;
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(self.render_toolbar(cx))
            .child(div().flex_1().min_h_0().child(self.grid.clone()))
            .child(self.render_bottom_bar(cx))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use gpui::TestAppContext;
    use kagi_core::{
        BrowseRequest, Canceller, Catalog, EditTarget, Phase, QueryRequest, Result, ResultSet,
        RowChange, Session, TableStructure,
    };

    use super::*;

    struct Server {
        killed: Arc<Mutex<Vec<(String, Kill)>>>,
        lists: bool,
    }

    fn session(id: &str, phase: Phase, query: &str, secs: u64, own: bool) -> Activity {
        Activity {
            id: id.into(),
            phase,
            query: query.into(),
            running: Some(Duration::from_secs(secs)),
            own,
            ..Activity::default()
        }
    }

    impl Session for Server {
        fn canceller(&self) -> Arc<dyn Canceller> {
            Arc::new(crate::state::session::testing::NoCancel)
        }
        fn activity(&mut self) -> Result<Option<Vec<Activity>>> {
            if !self.lists {
                return Ok(None);
            }
            Ok(Some(vec![
                session("1", Phase::Idle, "SELECT 1", 600, false),
                session(
                    "2",
                    Phase::Running,
                    "SELECT * FROM pg_stat_activity",
                    0,
                    true,
                ),
                session("3", Phase::Running, "UPDATE big SET a = a + 1", 90, false),
            ]))
        }
        fn kill(&mut self, id: &str, kill: Kill) -> Result<()> {
            self.killed.lock().unwrap().push((id.to_owned(), kill));
            Ok(())
        }
        fn catalog(&mut self) -> Result<Catalog> {
            Ok(Catalog::default())
        }
        fn structure(&mut self, _: Option<&str>, _: &str) -> Result<TableStructure> {
            Ok(TableStructure::default())
        }
        fn execute(&mut self, _: &QueryRequest) -> Result<ResultSet> {
            Ok(ResultSet::default())
        }
        fn browse(&mut self, _: &BrowseRequest) -> Result<ResultSet> {
            Ok(ResultSet::default())
        }
        fn count(&mut self, _: &BrowseRequest) -> Result<u64> {
            Ok(0)
        }
        fn apply(&mut self, _: &EditTarget, _: &[RowChange]) -> Result<u64> {
            Ok(0)
        }
    }

    #[gpui::test]
    fn a_server_that_lists_none_says_so(cx: &mut TestAppContext) {
        cx.update(ui::init);
        let live = LiveSession::new(Box::new(Server {
            killed: Arc::default(),
            lists: false,
        }));
        let (tab, cx) =
            cx.add_window_view(|window, cx| ActivityTab::new(&live, Engine::Mysql, window, cx));
        cx.run_until_parked();
        tab.read_with(cx, |tab, _| {
            assert!(!tab.listed);
            assert_eq!(tab.shown(), &[] as &[Activity]);
            assert_eq!(tab.error, None, "not a failure");
        });
    }

    #[gpui::test]
    fn sessions_show_busiest_first_and_this_one_is_not_stopped(cx: &mut TestAppContext) {
        cx.update(ui::init);
        let killed = Arc::default();
        let live = LiveSession::new(Box::new(Server {
            killed: Arc::clone(&killed),
            lists: true,
        }));
        let (tab, cx) =
            cx.add_window_view(|window, cx| ActivityTab::new(&live, Engine::Postgres, window, cx));
        cx.run_until_parked();
        let ids: Vec<String> = tab.read_with(cx, |tab, _| {
            tab.shown().iter().map(|a| a.id.clone()).collect()
        });
        assert_eq!(ids, ["3", "2", "1"], "running first, longest first");

        // The tab's own session can't be picked to stop.
        tab.update_in(cx, |tab, window, cx| tab.focus(window, cx));
        cx.simulate_keystrokes("down");
        assert_eq!(
            tab.read_with(cx, |tab, cx| tab.selected(cx).map(|a| a.id.clone())),
            Some("3".into())
        );
        cx.simulate_keystrokes("down");
        assert!(tab.read_with(cx, |tab, cx| tab.selected(cx).is_none()));

        let task = cx.update(|_, cx| live.kill("3".into(), Kill::Query, cx));
        cx.run_until_parked();
        drop(task);
        assert_eq!(*killed.lock().unwrap(), [("3".to_owned(), Kill::Query)]);
    }
}
