//! Creating, emptying and dropping whole objects from the sidebar, each statement shown first.

mod confirm;
mod name_form;
mod new_table;
mod roles;

use gpui::{App, Context, Entity, SharedString, Window};
use kagi_core::{
    AlterPlan, Dialect, SchemaTarget, create_namespace_statement, drop_statement,
    mongo_drop_command, mongo_empty_command, namespace_noun, truncate_statement,
};
use ui::prelude::*;

use self::new_table::NewTableForm;
pub use self::{
    confirm::{
        Made, Question, Warning, cancel_button, confirm_choice, confirm_statement, statements_block,
    },
    name_form::ask_name,
};
use super::{Workspace, schema};
use crate::views::workspace::tabs::{tab::TabView, table_tab::TableTab};

/// What a collection's menu does to it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CollectionChange {
    /// Delete its documents, keep it.
    Empty,
    /// Drop it.
    Drop,
}

enum After {
    Refresh,
    Open(String),
    Close {
        namespace: String,
        /// `None`: all of them.
        table: Option<String>,
    },
    Reload {
        namespace: String,
        table: String,
    },
}

impl Workspace {
    /// The SQL this session speaks; `None` for MongoDB and Redis.
    pub fn dialect(&self) -> Option<Dialect> {
        Dialect::of(self.profile.engine)
    }

    /// Asks and drops `target`, closing the tabs of what went with it.
    pub fn drop_object(
        &mut self,
        target: SchemaTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(dialect) = self.dialect() else {
            return;
        };
        let sql = match drop_statement(dialect, &target) {
            Ok(sql) => sql,
            Err(why) => return refuse(why, window, cx),
        };
        let after = match &target {
            SchemaTarget::Table { namespace, name } | SchemaTarget::View { namespace, name } => {
                After::Close {
                    namespace: namespace.clone(),
                    table: Some(name.clone()),
                }
            }
            SchemaTarget::Namespace(namespace) => After::Close {
                namespace: namespace.clone(),
                table: None,
            },
            // The shell drops a database: its session closes first.
            SchemaTarget::Database(_) => {
                return refuse(
                    "Drop a database from its item in the sidebar.".into(),
                    window,
                    cx,
                );
            }
        };
        let (noun, name) = (target.noun(dialect), target.name());
        self.confirm_then_run(
            Prompt {
                title: format!("Drop {noun} \u{201c}{name}\u{201d}?"),
                description: target.drop_warning().into(),
                action: "Drop",
                done: format!("Dropped {noun} \u{201c}{name}\u{201d}"),
            },
            sql,
            after,
            window,
            cx,
        );
    }

    /// Asks and deletes every row of a table, reloading its tab.
    pub fn truncate_table(
        &mut self,
        namespace: &str,
        table: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(dialect) = self.dialect() else {
            return;
        };
        let after = After::Reload {
            namespace: namespace.to_owned(),
            table: table.to_owned(),
        };
        self.confirm_then_run(
            Prompt {
                title: format!("Empty table \u{201c}{table}\u{201d}?"),
                description: "Every row is deleted; the table and its structure stay. \
                              This can't be undone."
                    .into(),
                action: "Empty table",
                done: format!("Emptied \u{201c}{table}\u{201d}"),
            },
            truncate_statement(dialect, namespace, table),
            after,
            window,
            cx,
        );
    }

    /// Asks and empties or drops a MongoDB collection, reloading or closing its tab.
    pub fn change_collection(
        &mut self,
        change: CollectionChange,
        namespace: &str,
        collection: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (namespace, table) = (namespace.to_owned(), collection.to_owned());
        let (prompt, command, after) = match change {
            CollectionChange::Empty => (
                Prompt {
                    title: format!("Empty collection \u{201c}{collection}\u{201d}?"),
                    description: "Every document is deleted; the collection and its indexes \
                                  stay. This can't be undone."
                        .into(),
                    action: "Empty collection",
                    done: format!("Emptied \u{201c}{collection}\u{201d}"),
                },
                mongo_empty_command(collection),
                After::Reload { namespace, table },
            ),
            CollectionChange::Drop => (
                Prompt {
                    title: format!("Drop collection \u{201c}{collection}\u{201d}?"),
                    description: "Its documents and indexes are deleted. This can't be undone."
                        .into(),
                    action: "Drop",
                    done: format!("Dropped collection \u{201c}{collection}\u{201d}"),
                },
                mongo_drop_command(collection),
                After::Close {
                    namespace,
                    table: Some(table),
                },
            ),
        };
        self.confirm_then_run(prompt, command, after, window, cx);
    }

    /// Refused while a tab it touches holds unapplied edits: their rows would be gone.
    fn confirm_then_run(
        &mut self,
        prompt: Prompt,
        sql: String,
        after: After,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self
            .touched_tabs(&after, cx)
            .iter()
            .any(|(_, tab)| tab.read(cx).has_unapplied(cx))
        {
            return refuse(
                "A table it touches has changes that were not applied. Apply or discard them first."
                    .into(),
                window,
                cx,
            );
        }
        let this = cx.weak_entity();
        let done: SharedString = prompt.done.into();
        let question = Question {
            warning: self.drop_warning(),
            title: prompt.title.into(),
            description: prompt.description.into(),
            sql: Some(sql.clone()),
            action: prompt.action,
            destructive: true,
        };
        confirm_statement(
            question,
            move |window, cx| {
                this.update(cx, |this, cx| {
                    this.run_statement(sql, done, after, window, cx);
                })
                .ok();
            },
            window,
            cx,
        );
    }

    /// The question a drop is: the safe mode's where it asks, else Settings' Warnings.
    pub fn drop_warning(&self) -> Warning {
        let mode = self.session.safe_mode();
        if mode.asks() {
            Warning::SafeMode(mode)
        } else {
            Warning::Drop
        }
    }

    fn touched_tabs(&self, after: &After, cx: &App) -> Vec<(SharedString, Entity<TableTab>)> {
        let (namespace, table) = match after {
            After::Close { namespace, table } => (namespace, table.as_deref()),
            After::Reload { namespace, table } => (namespace, Some(table.as_str())),
            After::Refresh | After::Open(_) => return Vec::new(),
        };
        self.documents
            .iter()
            .filter_map(|doc| match &doc.tab {
                TabView::Table(tab) => {
                    let (ns, name) = tab.read(cx).table_name();
                    (ns == namespace && table.is_none_or(|t| t == name))
                        .then(|| (doc.id.clone(), tab.clone()))
                }
                _ => None,
            })
            .collect()
    }

    /// Asks for a name and creates a schema (MySQL: a database).
    pub fn new_namespace(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(dialect) = self.dialect() else {
            return;
        };
        let noun = namespace_noun(dialect);
        let this = cx.weak_entity();
        ask_name(
            format!("New {noun}").into(),
            noun,
            Made::Statement,
            move |name| create_namespace_statement(dialect, name),
            move |sql, name, window, cx| {
                this.update(cx, |this, cx| {
                    let done = format!("Created {noun} \u{201c}{name}\u{201d}").into();
                    this.run_statement(sql, done, After::Refresh, window, cx);
                })
                .ok();
            },
            window,
            cx,
        );
    }

    /// Opens the dialog that draws a new table in `namespace`, creates it and opens it.
    pub fn new_table(&mut self, namespace: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(dialect) = self.dialect() else {
            return;
        };
        let this = cx.weak_entity();
        NewTableForm::open(
            dialect,
            namespace.clone(),
            move |sql, name, window, cx| {
                this.update(cx, |this, cx| {
                    let done = format!("Created table \u{201c}{name}\u{201d}").into();
                    let after = After::Open(schema::table_id(&namespace, &name));
                    this.run_statement(sql, done, after, window, cx);
                })
                .ok();
            },
            window,
            cx,
        );
    }

    fn run_statement(
        &mut self,
        sql: String,
        done: SharedString,
        after: After,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let task = self.session.alter(AlterPlan::single(sql), cx);
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            this.update_in(cx, |this, window, cx| match result {
                Ok(()) => {
                    window.push_toast(cx, Toast::new(done).variant(ToastVariant::Success));
                    this.follow_statement(after, window, cx);
                }
                Err(error) => {
                    window.push_toast(cx, failed(&error));
                }
            })
            .ok();
        })
        .detach();
    }

    fn follow_statement(&mut self, after: After, window: &mut Window, cx: &mut Context<Self>) {
        let touched = self.touched_tabs(&after, cx);
        match after {
            After::Refresh => {}
            After::Open(id) => return self.refresh_then_open(id, window, cx),
            After::Close { .. } => {
                let ids: Vec<SharedString> = touched.into_iter().map(|(id, _)| id).collect();
                if !ids.is_empty() {
                    self.apply_tab_event(&TabBarEvent::Close(ids), window, cx);
                }
            }
            After::Reload { .. } => {
                for (_, tab) in touched {
                    tab.update(cx, |tab, cx| tab.load(window, cx));
                }
            }
        }
        self.refresh_schema(cx);
    }

    fn refresh_then_open(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        let task = self.session.catalog(cx);
        let from = self.tabs.active().cloned();
        self.schema_task = Some(cx.spawn_in(window, async move |this, cx| {
            let catalog = task.await;
            this.update_in(cx, |this, window, cx| {
                this.take_catalog(catalog, cx);
                this.back_to_pane(from.as_ref());
                this.open_item(&id, window, cx);
            })
            .ok();
        }));
    }
}

struct Prompt {
    title: String,
    description: String,
    action: &'static str,
    /// What the toast says once it ran.
    done: String,
}

/// The toast for a statement the database refused.
pub fn failed(error: &kagi_core::Error) -> Toast {
    Toast::new("The statement failed")
        .description(error.to_string())
        .variant(ToastVariant::Destructive)
}

fn refuse(why: String, window: &mut Window, cx: &mut Context<Workspace>) {
    window.push_toast(
        cx,
        Toast::new("This can't be done here")
            .description(why)
            .variant(ToastVariant::Warning),
    );
}
