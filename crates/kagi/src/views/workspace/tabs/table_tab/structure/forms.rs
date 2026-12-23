//! The dialog forms that add an index or a foreign key to the structure draft, or set its key.

use gpui::{App, Context, Entity, SharedString, Window, prelude::*};
use kagi_core::{KeyText, ReferentialAction, StructureDraft};
use ui::{Field, Form, Select, SelectItem, Switch, TextInput, prelude::*};

/// A form that adds what it says to a draft.
pub trait DraftForm: Render {
    /// The label of the dialog's button that takes the form.
    const CONFIRM: &'static str = "Add";

    /// Adds what it says to `draft`; with something wrong, shows that and changes nothing.
    fn add_to(&mut self, draft: &mut StructureDraft, cx: &mut Context<Self>) -> bool;

    /// The box focused when the dialog opens.
    fn first(&self) -> Entity<TextInput>;
}

fn input(placeholder: &'static str, window: &mut Window, cx: &mut App) -> Entity<TextInput> {
    cx.new(|cx| TextInput::new(window, cx).small().placeholder(placeholder))
}

/// Keeps what's wrong with an add, if anything, to show; whether it added.
fn record<T: 'static>(
    error: &mut Option<SharedString>,
    added: Result<(), String>,
    cx: &mut Context<T>,
) -> bool {
    *error = added.err().map(Into::into);
    cx.notify();
    error.is_none()
}

fn text(input: &Entity<TextInput>, cx: &App) -> String {
    input.read(cx).text().to_string()
}

/// A new index: its name, columns and whether it is unique.
pub struct IndexForm {
    name: Entity<TextInput>,
    columns: Entity<TextInput>,
    unique: bool,
    error: Option<SharedString>,
}

impl IndexForm {
    /// An empty form, the name suggested from `table`.
    pub fn new(table: &str, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let name = input("users_email", window, cx);
        name.update(cx, |input, cx| input.set_text(format!("{table}_idx"), cx));
        Self {
            name,
            columns: input("email, created_at", window, cx),
            unique: false,
            error: None,
        }
    }
}

impl DraftForm for IndexForm {
    fn add_to(&mut self, draft: &mut StructureDraft, cx: &mut Context<Self>) -> bool {
        let added = draft.add_index(&text(&self.name, cx), &text(&self.columns, cx), self.unique);
        record(&mut self.error, added, cx)
    }

    fn first(&self) -> Entity<TextInput> {
        self.columns.clone()
    }
}

impl Render for IndexForm {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        Form::new()
            .field(Field::new(self.columns.clone()).label("Columns"))
            .field(Field::new(self.name.clone()).label("Name"))
            .field(
                Field::new(Switch::new("index-unique").checked(self.unique).on_change(
                    cx.listener(|this, on: &bool, _, cx| {
                        this.unique = *on;
                        cx.notify();
                    }),
                ))
                .label("Unique")
                .error(self.error.clone()),
            )
    }
}

/// The primary key's columns, in key order; none to drop it.
pub struct PrimaryKeyForm {
    columns: Entity<TextInput>,
    error: Option<SharedString>,
}

impl PrimaryKeyForm {
    /// The form, holding the key the draft has now.
    pub fn new(key: &[String], window: &mut Window, cx: &mut Context<Self>) -> Self {
        let columns = input("id (empty: no primary key)", window, cx);
        columns.update(cx, |input, cx| input.set_text(key.join(", "), cx));
        Self {
            columns,
            error: None,
        }
    }
}

impl DraftForm for PrimaryKeyForm {
    const CONFIRM: &'static str = "Set";

    fn add_to(&mut self, draft: &mut StructureDraft, cx: &mut Context<Self>) -> bool {
        let set = draft.set_primary_key(&text(&self.columns, cx));
        record(&mut self.error, set, cx)
    }

    fn first(&self) -> Entity<TextInput> {
        self.columns.clone()
    }
}

impl Render for PrimaryKeyForm {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        Form::new().field(
            Field::new(self.columns.clone())
                .label("Columns")
                .description("In key order, separated by commas; empty for none.")
                .error(self.error.clone()),
        )
    }
}

/// A new foreign key: its columns, what they reference, what a delete there does, and its name.
pub struct KeyForm {
    name: Entity<TextInput>,
    columns: Entity<TextInput>,
    references: Entity<TextInput>,
    ref_columns: Entity<TextInput>,
    /// `None`: the engine's default.
    on_delete: Option<ReferentialAction>,
    error: Option<SharedString>,
}

impl KeyForm {
    /// An empty form.
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self {
            name: input("users_team", window, cx),
            columns: input("team_id", window, cx),
            references: input("teams", window, cx),
            ref_columns: input("id (empty: its primary key)", window, cx),
            on_delete: None,
            error: None,
        }
    }
}

impl DraftForm for KeyForm {
    fn add_to(&mut self, draft: &mut StructureDraft, cx: &mut Context<Self>) -> bool {
        let (name, columns) = (text(&self.name, cx), text(&self.columns, cx));
        let (references, ref_columns) = (text(&self.references, cx), text(&self.ref_columns, cx));
        let added = draft.add_foreign_key(&KeyText {
            name: &name,
            columns: &columns,
            references: &references,
            ref_columns: &ref_columns,
            on_delete: self.on_delete,
        });
        record(&mut self.error, added, cx)
    }

    fn first(&self) -> Entity<TextInput> {
        self.columns.clone()
    }
}

impl Render for KeyForm {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let actions = std::iter::once(SelectItem::new("", "Default")).chain(
            ReferentialAction::ALL.map(|action| SelectItem::new(action.sql(), action.sql())),
        );
        Form::new()
            .field(Field::new(self.columns.clone()).label("Columns"))
            .field(Field::new(self.references.clone()).label("References"))
            .field(Field::new(self.ref_columns.clone()).label("Their columns"))
            .field(
                Field::new(
                    Select::new("key-on-delete")
                        .items(actions)
                        .value(Some(self.on_delete.map_or("", ReferentialAction::sql)))
                        .small()
                        .on_change(cx.listener(|this, value: &SharedString, _, cx| {
                            this.on_delete = ReferentialAction::ALL
                                .into_iter()
                                .find(|action| action.sql() == value.as_ref());
                            cx.notify();
                        })),
                )
                .label("On delete"),
            )
            .field(
                Field::new(self.name.clone())
                    .label("Name")
                    .error(self.error.clone()),
            )
    }
}
