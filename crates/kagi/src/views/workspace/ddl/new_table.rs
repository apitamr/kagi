//! The New table dialog: a name and a grid of columns, with the `CREATE TABLE` statement shown.

use std::rc::Rc;

use gpui::{
    App, Context, Entity, Focusable, SharedString, Subscription, Window, div, prelude::*, px,
};
use kagi_core::{Dialect, TableDraft, default_column_type};
use ui::{Column as GridColumn, Field, Form, InputEvent, TableEvent, TextInput, Toast, prelude::*};

use super::confirm::{Made, cancel_button, preview};

const WIDTH: f32 = 680.;
const GRID_HEIGHT: f32 = 200.;

/// The grid columns' widths, in [`TableDraft::CELLS`]' order.
const WIDTHS: [f32; 5] = [150., 140., 80., 150., 100.];

/// The table being drawn.
pub struct NewTableForm {
    dialect: Dialect,
    namespace: String,
    name: Entity<TextInput>,
    draft: TableDraft,
    grid: Entity<Table>,
    /// The statement as things stand, or why there is none.
    preview: Result<String, String>,
    on_create: Rc<OnCreate>,
    _subscriptions: [Subscription; 2],
}

type OnCreate = dyn Fn(String, String, &mut Window, &mut App);

impl NewTableForm {
    /// Opens the dialog; Create hands the statement and the table's name to `on_create`.
    pub fn open(
        dialect: Dialect,
        namespace: String,
        on_create: impl Fn(String, String, &mut Window, &mut App) + 'static,
        window: &mut Window,
        cx: &mut App,
    ) {
        let on_create: Rc<OnCreate> = Rc::new(on_create);
        let form = cx.new(|cx| Self::new(dialect, namespace, on_create, window, cx));
        let shown = form.clone();
        window.open_dialog(cx, move |dialog, _, _| {
            let form = shown.clone();
            dialog
                .title("New table")
                .width(px(WIDTH))
                .child(shown.clone())
                .footer(cancel_button("cancel-new-table"))
                .footer(
                    Button::new("create-table")
                        .label("Create")
                        .xsmall()
                        .on_click(move |_, window, cx| {
                            form.update(cx, |form, cx| form.create(window, cx));
                        }),
                )
        });
        let focus = form.read(cx).name.read(cx).focus_handle(cx);
        focus.focus(window, cx);
    }

    fn create(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.preview.clone() {
            Ok(sql) => {
                let name = self.name.read(cx).text().trim().to_owned();
                window.close_dialog(cx);
                (self.on_create)(sql, name, window, cx);
            }
            Err(why) => {
                window.push_toast(cx, Toast::new(why));
            }
        }
    }

    fn new(
        dialect: Dialect,
        namespace: String,
        on_create: Rc<OnCreate>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let name = cx.new(|cx| TextInput::new(window, cx).small().placeholder("new_table"));
        let grid = cx.new(|cx| {
            let columns = TableDraft::CELLS
                .into_iter()
                .zip(WIDTHS)
                .map(|(label, width)| GridColumn::new(label).width(px(width)).editable())
                .collect();
            Table::new(columns, cx)
                .xsmall()
                .borderless(true)
                .focus_ring(false)
                .cell_ranges(true)
                .striped(true)
                .empty_text("Add a column")
        });
        let subscriptions = [
            cx.subscribe_in(
                &name,
                window,
                |this, _, event: &InputEvent, window, cx| match event {
                    InputEvent::Change(_) => this.update_preview(cx),
                    InputEvent::Submit(_) => this.create(window, cx),
                    _ => {}
                },
            ),
            cx.subscribe_in(&grid, window, Self::on_grid_event),
        ];
        let mut form = Self {
            dialect,
            namespace,
            name,
            draft: TableDraft::new(dialect),
            grid,
            preview: Err(String::new()),
            on_create,
            _subscriptions: subscriptions,
        };
        form.show(cx);
        form
    }

    fn show(&mut self, cx: &mut Context<Self>) {
        let rows: Vec<Vec<SharedString>> = (0..self.draft.columns().len())
            .filter_map(|ix| self.draft.cells(ix))
            .map(|cells| cells.into_iter().map(Into::into).collect())
            .collect();
        self.grid.update(cx, |grid, cx| grid.set_rows(rows, cx));
        self.update_preview(cx);
    }

    fn update_preview(&mut self, cx: &mut Context<Self>) {
        let name = self.name.read(cx).text().to_string();
        self.preview = self
            .draft
            .statement(self.dialect, Some(&self.namespace), &name);
        cx.notify();
    }

    fn on_grid_event(
        &mut self,
        grid: &Entity<Table>,
        event: &TableEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let refused = match event {
            TableEvent::CellEdited { row, column, value } => {
                self.draft.edit_cell(*row, *column, value).err()
            }
            TableEvent::CellsEdited { edits } => edits.iter().fold(None, |refused, edit| {
                let done = self.draft.edit_cell(edit.row, edit.column, &edit.value);
                refused.or(done.err())
            }),
            _ => return,
        };
        self.show(cx);
        if let Some(why) = refused {
            grid.update(cx, |grid, cx| grid.reject_edit(why, window, cx));
        }
    }

    fn add_column(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let row = self.draft.add_column(default_column_type(self.dialect));
        self.show(cx);
        self.grid
            .update(cx, |grid, cx| grid.edit_cell(row, 0, window, cx));
    }

    fn remove_selected(&mut self, cx: &mut Context<Self>) {
        let rows = self.grid.read(cx).selected_rows();
        // From the last, so removing one moves no other.
        for row in rows.iter().rev() {
            self.draft.remove_column(*row);
        }
        self.show(cx);
    }
}

impl Render for NewTableForm {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = cx.theme().colors;
        let tools = div()
            .flex()
            .items_center()
            .gap_1()
            .child(
                Button::new("new-table-add")
                    .icon(IconName::Plus)
                    .label("Add column")
                    .ghost()
                    .xsmall()
                    .on_click(cx.listener(|this, _, window, cx| this.add_column(window, cx))),
            )
            .child(
                Button::new("new-table-remove")
                    .icon(IconName::Trash)
                    .label("Remove")
                    .ghost()
                    .xsmall()
                    .tooltip("Remove the selected columns")
                    .on_click(cx.listener(|this, _, _, cx| this.remove_selected(cx))),
            );
        let below = preview("new-table-sql", Made::Statement, &self.preview, cx);
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(Form::new().field(Field::new(self.name.clone()).label("Name")))
            .child(tools)
            .child(
                div()
                    .h(px(GRID_HEIGHT))
                    .border_1()
                    .border_color(c.border)
                    .child(self.grid.clone()),
            )
            .child(below)
    }
}
