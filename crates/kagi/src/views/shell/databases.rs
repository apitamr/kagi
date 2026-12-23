//! A server's databases created and dropped from the sidebar; the statements run on the connection's own session.

use gpui::{App, Context, Window};
use kagi_core::{
    AlterPlan, ConnectionId, Dialect, SchemaTarget, create_database_statement, drop_statement,
};
use ui::prelude::*;

use super::{Shell, nav::WorkspaceKey};
use crate::views::workspace::ddl::{Made, Question, Warning, ask_name, confirm_statement, failed};

impl Shell {
    /// Asks for a name and creates a database on connection `profile`'s server.
    pub(super) fn new_database(
        &mut self,
        profile: ConnectionId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(dialect) = self.server_dialect(&profile, cx) else {
            return;
        };
        let this = cx.weak_entity();
        ask_name(
            "New database".into(),
            "database",
            Made::Statement,
            move |name| create_database_statement(dialect, name),
            move |sql, name, window, cx| {
                this.update(cx, |this, cx| {
                    let done = format!("Created database \u{201c}{name}\u{201d}");
                    this.run_on_server(profile.clone(), sql, done, window, cx);
                })
                .ok();
            },
            window,
            cx,
        );
    }

    /// Drops database `name` of connection `profile`'s server, closing its session first: a database with connections can't be dropped.
    pub(super) fn drop_database(
        &mut self,
        profile: ConnectionId,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(dialect) = self.server_dialect(&profile, cx) else {
            return;
        };
        let sql = match drop_statement(dialect, &SchemaTarget::Database(name.clone())) {
            Ok(sql) => sql,
            Err(why) => {
                window.push_toast(cx, Toast::new(why).variant(ToastVariant::Warning));
                return;
            }
        };
        let key = WorkspaceKey {
            profile: profile.clone(),
            database: Some(name.clone()),
        };
        // Its tabs close with it; edits in them would be lost unasked.
        if self
            .workspace(&key)
            .is_some_and(|workspace| workspace.read(cx).has_pending_changes(cx))
        {
            window.push_toast(
                cx,
                Toast::new("It has changes that were not applied or committed")
                    .description(
                        "Apply or commit them, or discard them, before dropping the database.",
                    )
                    .variant(ToastVariant::Warning),
            );
            return;
        }
        let this = cx.weak_entity();
        let warning = self
            .workspace(&WorkspaceKey::primary(profile.clone()))
            .map_or(Warning::Drop, |workspace| workspace.read(cx).drop_warning());
        let question = Question {
            warning,
            title: format!("Drop database \u{201c}{name}\u{201d}?").into(),
            description: SchemaTarget::Database(name.clone()).drop_warning().into(),
            sql: Some(sql.clone()),
            action: "Drop",
            destructive: true,
        };
        confirm_statement(
            question,
            move |window, cx| {
                this.update(cx, |this, cx| {
                    let done = format!("Dropped database \u{201c}{name}\u{201d}");
                    if this.run_on_server(profile, sql, done, window, cx) {
                        this.close_session(&key, window, cx);
                    }
                })
                .ok();
            },
            window,
            cx,
        );
    }

    /// `None` unless its own session is open on a server that lists its databases.
    fn server_dialect(&self, profile: &ConnectionId, cx: &App) -> Option<Dialect> {
        self.servers.get(profile)?.as_ref()?;
        let workspace = self.workspace(&WorkspaceKey::primary(profile.clone()))?;
        workspace.read(cx).dialect()
    }

    /// Runs `sql` on connection `profile`'s own session and reads the databases again; `false` (said in a toast) when that session closed meanwhile.
    fn run_on_server(
        &mut self,
        profile: ConnectionId,
        sql: String,
        done: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(workspace) = self.workspace(&WorkspaceKey::primary(profile.clone())) else {
            window.push_toast(
                cx,
                Toast::new("The connection was closed").variant(ToastVariant::Warning),
            );
            return false;
        };
        let session = workspace.read(cx).session().clone();
        let ran = session.alter(AlterPlan::single(sql), cx);
        cx.spawn_in(window, async move |this, cx| {
            let ran = ran.await;
            let listed = match &ran {
                Ok(()) => Some(cx.update(|_, cx| session.databases(cx))?.await),
                Err(_) => None,
            };
            this.update_in(cx, |this, window, cx| {
                let toast = match ran {
                    Ok(()) => Toast::new(done).variant(ToastVariant::Success),
                    Err(error) => failed(&error),
                };
                window.push_toast(cx, toast);
                match listed {
                    // A connection closed meanwhile stays closed.
                    Some(Ok(databases)) => {
                        if let Some(server) = this.servers.get_mut(&profile) {
                            *server = databases;
                            this.rebuild_tree(cx);
                        }
                    }
                    Some(Err(error)) => {
                        window.push_toast(
                            cx,
                            Toast::new("Could not read the databases again")
                                .description(error.to_string())
                                .variant(ToastVariant::Warning),
                        );
                    }
                    None => {}
                }
            })
        })
        .detach();
        true
    }
}
