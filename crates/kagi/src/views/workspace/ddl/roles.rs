//! Users and roles from the sidebar: New role, Grant and Revoke; a password never shows in review.

use std::{collections::BTreeSet, rc::Rc};

use gpui::{App, Context, Entity, Focusable, SharedString, Window, div, prelude::*, px};
use kagi_core::{
    Dialect, Grant, GrantAction, GrantTarget, NewRole, RoleStatement, create_role, drop_role,
    grant_role, role_noun,
};
use ui::{Checkbox, Field, Form, Select, SelectItem, Switch, TextInput, prelude::*};

use super::{
    After, Prompt, Question,
    confirm::{cancel_button, confirm_statement},
};
use crate::views::workspace::Workspace;

const WIDTH: f32 = 460.;
const PICKER: f32 = 300.;

type OnStatement = Rc<dyn Fn(RoleStatement, &mut Window, &mut App)>;

impl Workspace {
    /// Opens the New role form; its statement runs once reviewed.
    pub fn new_role(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(dialect) = self.dialect() else {
            return;
        };
        let this = cx.weak_entity();
        let form = cx.new(|cx| RoleForm::new(dialect, window, cx));
        let noun = role_noun(dialect);
        open_form(
            format!("New {noun}").into(),
            "Create",
            form,
            Rc::new(move |statement, window, cx| {
                this.update(cx, |this, cx| {
                    this.review_role(statement, format!("Create this {noun}?"), window, cx);
                })
                .ok();
            }),
            window,
            cx,
        );
    }

    /// Opens the form granting or revoking privileges or a membership to role `name`.
    pub fn grant(
        &mut self,
        name: String,
        action: GrantAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(dialect) = self.dialect() else {
            return;
        };
        let catalog = self.catalog.read(cx);
        let namespaces = catalog
            .namespaces
            .iter()
            .map(|ns| {
                (
                    ns.name.clone(),
                    ns.tables.iter().map(|t| t.name.clone()).collect(),
                )
            })
            .collect();
        let roles = catalog
            .roles
            .iter()
            .map(|r| r.name.clone())
            .filter(|r| *r != name)
            .collect();
        let source = GrantSource {
            namespaces,
            roles,
            database: self.profile.database.clone().unwrap_or_default(),
        };
        let this = cx.weak_entity();
        let (title, button): (SharedString, _) = match action {
            GrantAction::Grant => (format!("Grant to \u{201c}{name}\u{201d}").into(), "Grant"),
            GrantAction::Revoke => (
                format!("Revoke from \u{201c}{name}\u{201d}").into(),
                "Revoke",
            ),
        };
        let form = cx.new(|cx| GrantForm::new(dialect, name, action, source, window, cx));
        open_form(
            title.clone(),
            button,
            form,
            Rc::new(move |statement, window, cx| {
                this.update(cx, |this, cx| {
                    this.review_role(statement, format!("{title}?"), window, cx);
                })
                .ok();
            }),
            window,
            cx,
        );
    }

    /// Asks and drops role `name`.
    pub fn drop_role(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(dialect) = self.dialect() else {
            return;
        };
        let prompt = Prompt {
            title: format!("Drop {} \u{201c}{name}\u{201d}?", role_noun(dialect)),
            description: "Its privileges go with it. This can't be undone.".into(),
            action: "Drop",
            done: format!("Dropped \u{201c}{name}\u{201d}"),
        };
        // Nothing to hide in it: what shows is what runs.
        let sql = drop_role(dialect, name).run;
        self.confirm_then_run(prompt, sql, After::Refresh, window, cx);
    }

    fn review_role(
        &mut self,
        statement: RoleStatement,
        title: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let question = Question {
            warning: super::Warning::Review,
            title: title.into(),
            description: "It runs as shown.".into(),
            sql: Some(statement.shown),
            action: "Run",
            destructive: false,
        };
        let (this, run) = (cx.weak_entity(), statement.run);
        confirm_statement(
            question,
            move |window, cx| {
                this.update(cx, |this, cx| {
                    this.run_statement(run, "Done".into(), After::Refresh, window, cx);
                })
                .ok();
            },
            window,
            cx,
        );
    }
}

trait StatementForm: Render {
    /// The statement, or shows what's wrong and makes none.
    fn statement(&mut self, cx: &mut Context<Self>) -> Option<RoleStatement>;
    /// The box focused when the dialog opens.
    fn first(&self) -> Entity<TextInput>;
}

fn open_form<F: StatementForm + 'static>(
    title: SharedString,
    action: &'static str,
    form: Entity<F>,
    then: OnStatement,
    window: &mut Window,
    cx: &mut App,
) {
    let first = form.read(cx).first();
    window.open_dialog(cx, move |dialog, _, _| {
        let (form, then) = (form.clone(), then.clone());
        dialog
            .title(title.clone())
            .width(px(WIDTH))
            .child(form.clone())
            .footer(cancel_button("cancel-role"))
            .footer(Button::new("submit-role").label(action).xsmall().on_click(
                move |_, window, cx| {
                    if let Some(statement) = form.update(cx, StatementForm::statement) {
                        window.close_dialog(cx);
                        /*
                         * After the dialog's own update: the review opens
                         * a dialog of its own.
                         */
                        let then = then.clone();
                        window.defer(cx, move |window, cx| then(statement, window, cx));
                    }
                },
            ))
    });
    let focus = first.read(cx).focus_handle(cx);
    focus.focus(window, cx);
}

fn input(placeholder: &'static str, window: &mut Window, cx: &mut App) -> Entity<TextInput> {
    cx.new(|cx| TextInput::new(window, cx).small().placeholder(placeholder))
}

fn problem(error: Option<&SharedString>, cx: &App) -> Option<impl IntoElement + use<>> {
    let color = cx.theme().colors.destructive;
    error
        .cloned()
        .map(|error| div().text_xs().text_color(color).child(error))
}

struct RoleForm {
    dialect: Dialect,
    name: Entity<TextInput>,
    password: Entity<TextInput>,
    can_login: bool,
    error: Option<SharedString>,
}

impl RoleForm {
    fn new(dialect: Dialect, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let name = match dialect {
            Dialect::Mysql => input("app or app@10.0.%", window, cx),
            _ => input("app", window, cx),
        };
        let password = cx.new(|cx| {
            TextInput::new(window, cx)
                .small()
                .masked(true)
                .placeholder("None")
        });
        Self {
            dialect,
            name,
            password,
            can_login: true,
            error: None,
        }
    }
}

impl StatementForm for RoleForm {
    fn statement(&mut self, cx: &mut Context<Self>) -> Option<RoleStatement> {
        let role = NewRole {
            name: self.name.read(cx).text().to_string(),
            password: self.password.read(cx).text().to_string(),
            can_login: self.can_login,
        };
        let made = create_role(self.dialect, &role);
        self.error = made.as_ref().err().map(|why| why.clone().into());
        cx.notify();
        made.ok()
    }

    fn first(&self) -> Entity<TextInput> {
        self.name.clone()
    }
}

impl Render for RoleForm {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut form = Form::new()
            .field(Field::new(self.name.clone()).label("Name"))
            .field(Field::new(self.password.clone()).label("Password"));
        // MySQL's users always log in.
        if self.dialect != Dialect::Mysql {
            form = form.field(
                Field::new(Switch::new("role-login").checked(self.can_login).on_change(
                    cx.listener(|this, on: &bool, _, cx| {
                        this.can_login = *on;
                        cx.notify();
                    }),
                ))
                .label("Can log in")
                .description("Off: a group other roles join."),
            );
        }
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(form)
            .children(problem(self.error.as_ref(), cx))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum On {
    Database,
    Schema,
    AllTables,
    Table,
    Role,
}

impl On {
    fn all(dialect: Dialect) -> &'static [Self] {
        match dialect {
            // A MySQL database is its namespace; its users aren't roles.
            Dialect::Mysql => &[Self::Database, Self::Table],
            _ => &[
                Self::Database,
                Self::Schema,
                Self::AllTables,
                Self::Table,
                Self::Role,
            ],
        }
    }

    const fn key(self) -> &'static str {
        match self {
            Self::Database => "database",
            Self::Schema => "schema",
            Self::AllTables => "all-tables",
            Self::Table => "table",
            Self::Role => "role",
        }
    }

    const fn label(self) -> &'static str {
        match self {
            Self::Database => "A database",
            Self::Schema => "A schema",
            Self::AllTables => "All tables in a schema",
            Self::Table => "A table",
            Self::Role => "Membership of a role",
        }
    }
}

struct GrantSource {
    namespaces: Vec<(String, Vec<String>)>,
    roles: Vec<String>,
    database: String,
}

struct GrantForm {
    dialect: Dialect,
    role: String,
    action: GrantAction,
    on: On,
    namespaces: Vec<(String, Vec<String>)>,
    roles: Vec<String>,
    /// PostgreSQL's database, typed; MySQL picks a namespace.
    database: Entity<TextInput>,
    namespace: Option<String>,
    table: Option<String>,
    member: Option<String>,
    privileges: BTreeSet<&'static str>,
    error: Option<SharedString>,
}

impl GrantForm {
    fn new(
        dialect: Dialect,
        role: String,
        action: GrantAction,
        source: GrantSource,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let database = input("Database", window, cx);
        database.update(cx, |input, cx| input.set_text(source.database, cx));
        Self {
            dialect,
            role,
            action,
            on: On::AllTables.min(dialect),
            namespace: source.namespaces.first().map(|(ns, _)| ns.clone()),
            table: None,
            member: source.roles.first().cloned(),
            namespaces: source.namespaces,
            roles: source.roles,
            database,
            privileges: BTreeSet::new(),
            error: None,
        }
    }

    fn target(&self, cx: &App) -> GrantTarget {
        let namespace = self.namespace.clone().unwrap_or_default();
        match (self.on, self.dialect) {
            (On::Database, Dialect::Mysql) => GrantTarget::Database(namespace),
            (On::Database, _) => {
                GrantTarget::Database(self.database.read(cx).text().trim().to_owned())
            }
            (On::Schema, _) => GrantTarget::Schema(namespace),
            (On::AllTables | On::Role, _) => GrantTarget::AllTables(namespace),
            (On::Table, _) => GrantTarget::Table {
                namespace,
                name: self.table.clone().unwrap_or_default(),
            },
        }
    }

    fn pick_on(&mut self, value: &str, cx: &mut Context<Self>) {
        if let Some(on) = On::all(self.dialect).iter().find(|on| on.key() == value) {
            self.on = *on;
            // Privileges differ by target.
            self.privileges.clear();
            self.error = None;
            cx.notify();
        }
    }

    fn render_privileges(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let names = self.target(cx).privileges(self.dialect);
        div()
            .flex()
            .flex_wrap()
            .gap_x_3()
            .gap_y_1()
            .children(names.iter().enumerate().map(|(ix, name)| {
                let name: &'static str = name;
                Checkbox::new(("privilege", ix))
                    .label(name)
                    .checked(self.privileges.contains(name))
                    .on_change(cx.listener(move |this, on: &bool, _, cx| {
                        if *on {
                            this.privileges.insert(name);
                        } else {
                            this.privileges.remove(name);
                        }
                        cx.notify();
                    }))
            }))
    }
}

impl On {
    /// `self`, or the first choice when `dialect` hasn't it.
    fn min(self, dialect: Dialect) -> Self {
        if Self::all(dialect).contains(&self) {
            self
        } else {
            Self::all(dialect)[0]
        }
    }
}

impl StatementForm for GrantForm {
    fn statement(&mut self, cx: &mut Context<Self>) -> Option<RoleStatement> {
        let grant = if self.on == On::Role {
            Grant::Member(self.member.clone().unwrap_or_default())
        } else {
            Grant::Privileges {
                privileges: self.privileges.iter().map(|p| (*p).to_owned()).collect(),
                on: self.target(cx),
            }
        };
        let made = grant_role(self.dialect, &self.role, &grant, self.action);
        self.error = made.as_ref().err().map(|why| why.clone().into());
        cx.notify();
        made.ok()
    }

    fn first(&self) -> Entity<TextInput> {
        self.database.clone()
    }
}

impl Render for GrantForm {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let on = Select::new("grant-on")
            .width(px(PICKER))
            .items(
                On::all(self.dialect)
                    .iter()
                    .map(|on| SelectItem::new(on.key(), on.label())),
            )
            .value(Some(self.on.key()))
            .small()
            .on_change(cx.listener(|this, value: &SharedString, _, cx| this.pick_on(value, cx)));
        let namespaces = Select::new("grant-namespace")
            .width(px(PICKER))
            .items(
                self.namespaces
                    .iter()
                    .map(|(ns, _)| SelectItem::new(ns.clone(), ns.clone())),
            )
            .value(self.namespace.clone())
            .small()
            .on_change(cx.listener(|this, value: &SharedString, _, cx| {
                this.namespace = Some(value.to_string());
                this.table = None;
                cx.notify();
            }));
        let tables: Vec<String> = self
            .namespaces
            .iter()
            .find(|(ns, _)| Some(ns) == self.namespace.as_ref())
            .map_or_default(|(_, tables)| tables.clone());
        let table = Select::new("grant-table")
            .width(px(PICKER))
            .searchable(true)
            .items(tables.into_iter().map(|t| SelectItem::new(t.clone(), t)))
            .value(self.table.clone())
            .placeholder("Table")
            .small()
            .on_change(cx.listener(|this, value: &SharedString, _, cx| {
                this.table = Some(value.to_string());
                cx.notify();
            }));
        let member = Select::new("grant-member")
            .width(px(PICKER))
            .items(
                self.roles
                    .iter()
                    .map(|r| SelectItem::new(r.clone(), r.clone())),
            )
            .value(self.member.clone())
            .small()
            .on_change(cx.listener(|this, value: &SharedString, _, cx| {
                this.member = Some(value.to_string());
                cx.notify();
            }));
        let namespace_label = match self.dialect {
            Dialect::Mysql => "Database",
            _ => "Schema",
        };
        let mut form = Form::new().field(Field::new(on).label("On"));
        form = match (self.on, self.dialect) {
            (On::Role, _) => form.field(Field::new(member).label("Role")),
            (On::Database, Dialect::Postgres) => {
                form.field(Field::new(self.database.clone()).label("Database"))
            }
            (On::Table, _) => form
                .field(Field::new(namespaces).label(namespace_label))
                .field(Field::new(table).label("Table")),
            _ => form.field(Field::new(namespaces).label(namespace_label)),
        };
        if self.on != On::Role {
            form = form.field(
                Field::new(self.render_privileges(cx))
                    .label("Privileges")
                    .description("None ticked: all of them."),
            );
        }
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(form)
            .children(problem(self.error.as_ref(), cx))
    }
}

#[cfg(test)]
mod tests {
    use gpui::TestAppContext;

    use super::*;

    #[gpui::test]
    fn a_new_role_s_password_never_shows(cx: &mut TestAppContext) {
        cx.update(ui::init);
        let (form, cx) =
            cx.add_window_view(|window, cx| RoleForm::new(Dialect::Postgres, window, cx));
        form.update(cx, |form, cx| {
            form.name.update(cx, |input, cx| input.set_text("app", cx));
            form.password
                .update(cx, |input, cx| input.set_text("hunter2", cx));
        });
        let made = form
            .update(cx, StatementForm::statement)
            .expect("a statement");
        assert!(made.run.contains("SCRAM-SHA-256$"), "{}", made.run);
        assert!(!made.run.contains("hunter2"), "not even in what runs");
        assert!(!made.shown.contains("hunter2"), "{}", made.shown);
    }

    #[gpui::test]
    fn a_grant_names_what_was_picked(cx: &mut TestAppContext) {
        cx.update(ui::init);
        let (form, cx) = cx.add_window_view(|window, cx| {
            let source = GrantSource {
                namespaces: vec![("app".into(), vec!["orders".into()])],
                roles: vec!["readers".into()],
                database: "shop".into(),
            };
            GrantForm::new(
                Dialect::Postgres,
                "bob".into(),
                GrantAction::Grant,
                source,
                window,
                cx,
            )
        });
        let made = form
            .update(cx, StatementForm::statement)
            .expect("a statement");
        assert_eq!(
            made.run,
            r#"GRANT ALL PRIVILEGES ON ALL TABLES IN SCHEMA "app" TO "bob""#
        );
        form.update(cx, |form, cx| {
            form.pick_on("table", cx);
            form.table = Some("orders".into());
            form.privileges.insert("SELECT");
        });
        let made = form
            .update(cx, StatementForm::statement)
            .expect("a statement");
        assert_eq!(made.run, r#"GRANT SELECT ON TABLE "app"."orders" TO "bob""#);
        form.update(cx, |form, cx| form.pick_on("role", cx));
        let made = form
            .update(cx, StatementForm::statement)
            .expect("a statement");
        assert_eq!(made.run, r#"GRANT "readers" TO "bob""#);
    }
}
