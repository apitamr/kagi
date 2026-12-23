//! Editing the structure: edits collect in a draft; nothing runs until Apply shows the statements.

use gpui::{
    AnyElement, Context, Entity, Focusable, PromptLevel, SharedString, Window, prelude::*, px,
};
use kagi_core::{
    AlterPlan, AlterTarget, ColumnField, StructureDraft, alter_statements, alters_foreign_keys,
    default_column_type, primary_key_refusal,
};
use ui::{CellEdit, PendingBar, TableEvent, Toast, ToastVariant, prelude::*};

use super::{
    Section, StructurePane, StructurePaneEvent,
    forms::{DraftForm, IndexForm, KeyForm, PrimaryKeyForm},
};
use crate::views::workspace::ddl::cancel_button;

type Action = fn(&mut StructurePane, &mut Window, &mut Context<StructurePane>);

/// The field each editable grid column holds, in order.
const FIELDS: [ColumnField; 4] = [
    ColumnField::Name,
    ColumnField::Type,
    ColumnField::Nullable,
    ColumnField::Default,
];

impl StructurePane {
    /// Whether the structure can be edited: read, over a SQL session.
    pub(super) fn editable(&self) -> bool {
        self.draft.is_some()
    }

    /// The columns grid's edits go into the draft; one it refuses reopens the cell with why.
    pub(super) fn on_columns_event(
        &mut self,
        grid: &Entity<Table>,
        event: &TableEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let edits = match event {
            TableEvent::CellEdited { row, column, value } => vec![CellEdit {
                row: *row,
                column: *column,
                value: value.clone(),
            }],
            TableEvent::CellsEdited { edits } => edits.clone(),
            _ => return,
        };
        let busy = if self.applying.is_some() {
            Some("The changes are being applied.")
        } else if self.draft.is_none() {
            Some("The structure is still being read.")
        } else {
            None
        };
        if let Some(why) = busy {
            self.show_draft(cx);
            if let [_] = edits.as_slice() {
                grid.update(cx, |grid, cx| grid.reject_edit(why, window, cx));
            }
            return;
        }
        let Some(draft) = &mut self.draft else {
            return;
        };
        let mut refused = None;
        for edit in &edits {
            if let Some(field) = FIELDS.get(edit.column) {
                refused = refused.or(draft.set(edit.row, *field, &edit.value).err());
            }
        }
        self.show_draft(cx);
        match (refused, edits.as_slice()) {
            (Some(reason), [_]) => grid.update(cx, |grid, cx| grid.reject_edit(reason, window, cx)),
            // Of several cells pasted, the refused ones keep their text.
            (Some(reason), _) => {
                window.push_toast(
                    cx,
                    Toast::new("Some cells kept their value").description(reason),
                );
            }
            (None, _) => {}
        }
    }

    /// Adds a column and opens its name for typing.
    pub(super) fn add_column(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(draft), Some(dialect)) = (&mut self.draft, self.dialect) else {
            return;
        };
        let taken = |n: usize| {
            draft
                .columns()
                .iter()
                .any(|c| c.name == format!("column_{n}"))
        };
        // One more number than there are columns is always free.
        let n = (1..=draft.columns().len() + 1)
            .find(|n| !taken(*n))
            .unwrap_or_default();
        let row = draft.add_column(&format!("column_{n}"), default_column_type(dialect));
        self.show_draft(cx);
        self.columns.update(cx, |grid, cx| {
            grid.edit_cell(row, 0, window, cx);
        });
    }

    /// Drops the selected rows of the section shown, or keeps them again.
    pub(super) fn toggle_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let section = self.section;
        let grid = self.grid(section).read(cx);
        let rows = grid.selected_rows();
        // Indexes and keys go by name, the first cell.
        let names: Vec<String> = rows
            .iter()
            .filter_map(|row| Some(grid.row(*row)?.first()?.to_string()))
            .collect();
        let Some(draft) = &mut self.draft else {
            return;
        };
        let mut refused = None;
        match section {
            Section::Columns => {
                // From the last, so removing an added one moves no other.
                for row in rows.iter().rev() {
                    let dropped = draft.columns().get(*row).is_some_and(|c| c.dropped);
                    draft.set_dropped(*row, !dropped);
                }
            }
            Section::Indexes => {
                refused = names.iter().find_map(|name| draft.toggle_index(name).err());
            }
            Section::ForeignKeys => {
                refused = names
                    .iter()
                    .find_map(|name| draft.toggle_foreign_key(name).err());
            }
        }
        self.show_draft(cx);
        if let Some(why) = refused {
            window.push_toast(cx, Toast::new(why));
        }
    }

    /// Opens the form adding an index.
    pub(super) fn add_index(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let table = self.source.table.name.clone();
        let form = cx.new(|cx| IndexForm::new(&table, window, cx));
        self.open_form("Add index", form, window, cx);
    }

    /// Opens the form adding a foreign key.
    pub(super) fn add_foreign_key(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let form = cx.new(|cx| KeyForm::new(window, cx));
        self.open_form("Add foreign key", form, window, cx);
    }

    /// Opens the form setting the primary key, holding the one it has now.
    pub(super) fn set_primary_key(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let key = self
            .draft
            .as_ref()
            .map_or_default(StructureDraft::primary_key);
        let form = cx.new(|cx| PrimaryKeyForm::new(&key, window, cx));
        self.open_form("Primary key", form, window, cx);
    }

    fn open_form<F: DraftForm + 'static>(
        &self,
        title: &'static str,
        form: Entity<F>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let pane = cx.entity().downgrade();
        let (first, confirm) = (form.read(cx).first(), F::CONFIRM);
        window.open_dialog(cx, move |dialog, _, _| {
            let (pane, form) = (pane.clone(), form.clone());
            dialog
                .title(title)
                .width(px(420.))
                .child(form.clone())
                .footer(cancel_button("cancel-form"))
                .footer(Button::new("add-form").label(confirm).xsmall().on_click(
                    move |_, window, cx| {
                        let added = pane.update(cx, |pane, cx| {
                            let added = pane.draft.as_mut().is_some_and(|draft| {
                                form.update(cx, |form, cx| form.add_to(draft, cx))
                            });
                            pane.show_draft(cx);
                            added
                        });
                        if added.unwrap_or(false) {
                            window.close_dialog(cx);
                        }
                    },
                ))
        });
        let focus = first.read(cx).focus_handle(cx);
        focus.focus(window, cx);
    }

    /// The statements the draft takes, or why the engine can't make it.
    pub(super) fn plan(&self) -> Option<Result<AlterPlan, SharedString>> {
        let (draft, server, read) = (self.draft.as_ref()?, self.server()?, self.read.as_ref()?);
        let target = AlterTarget {
            namespace: Some(&self.source.namespace),
            table: &self.source.table.name,
            columns: &read.columns,
        };
        Some(
            alter_statements(server, &target, &draft.changes())
                .map_err(|refused| refused.why.into()),
        )
    }

    /// Shows the statements and runs them once the user says so, or says what the engine can't do.
    pub(super) fn review(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let plan = match self.plan() {
            Some(Ok(plan)) => plan,
            Some(Err(why)) => {
                window.push_toast(
                    cx,
                    Toast::new("This change can't be made")
                        .description(why)
                        .variant(ToastVariant::Destructive),
                );
                return;
            }
            None => return,
        };
        let note = if plan.transactional {
            "They run in one transaction: if one fails, none is kept."
        } else {
            "MySQL keeps each statement as it runs: if one fails, the ones before it stay."
        };
        let detail = crate::windows::confirm::with_statements(note, &plan.statements);
        let pane = cx.entity().downgrade();
        crate::windows::confirm::confirm(
            PromptLevel::Info,
            "Apply structure changes?",
            &detail,
            "Apply",
            move |window, cx| {
                pane.update(cx, |pane, cx| pane.apply(&plan, window, cx))
                    .ok();
            },
            window,
            cx,
        );
    }

    /// Runs `plan`; then reads the structure again and says so.
    pub(super) fn apply(&mut self, plan: &AlterPlan, window: &mut Window, cx: &mut Context<Self>) {
        let task = self.session.alter(plan.clone(), cx);
        self.applying = Some(cx.spawn_in(window, async move |this, cx| {
            let done = task.await;
            this.update_in(cx, |this, window, cx| {
                this.applying = None;
                match done {
                    Ok(()) => {
                        window.push_toast(
                            cx,
                            Toast::new("Structure changed").variant(ToastVariant::Success),
                        );
                        this.load(cx);
                        cx.emit(StructurePaneEvent::Altered);
                    }
                    Err(error) => {
                        window.push_toast(
                            cx,
                            Toast::new("The structure was not changed")
                                .description(error.to_string())
                                .variant(ToastVariant::Destructive),
                        );
                    }
                }
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    /// Drops every edit.
    pub(super) fn discard(&mut self, cx: &mut Context<Self>) {
        if let Some(read) = &self.read {
            self.draft = self.dialect.map(|_| StructureDraft::new(read));
        }
        self.show_draft(cx);
    }

    /// The pending bar, while the draft differs from what was read.
    pub(super) fn render_pending(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        (self.pending > 0).then(|| {
            PendingBar::new("structure-pending")
                .changes(self.pending)
                .applying(self.applying.is_some())
                .on_apply(cx.listener(|this, _, window, cx| this.review(window, cx)))
                .on_discard(cx.listener(|this, _, _, cx| this.discard(cx)))
                .into_any_element()
        })
    }

    /// The section's add and drop buttons, while it can be edited.
    pub(super) fn render_edit_tools(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(server) = self.server().filter(|_| self.editable()) else {
            return Vec::new();
        };
        let keys_alterable = alters_foreign_keys(server);
        let (label, add): (&str, Action) = match self.section {
            Section::Columns => ("Add column", Self::add_column),
            Section::Indexes => ("Add index", Self::add_index),
            Section::ForeignKeys => ("Add foreign key", Self::add_foreign_key),
        };
        let blocked =
            self.applying.is_some() || (self.section == Section::ForeignKeys && !keys_alterable);
        let why = if self.applying.is_some() {
            Some("The changes are being applied")
        } else {
            blocked.then_some("This database can't add or drop a table's foreign keys in place")
        };
        let mut tools = vec![
            Button::new("structure-add")
                .icon(IconName::Plus)
                .label(label)
                .outline()
                .xsmall()
                .disabled(blocked)
                .tooltip(why.unwrap_or(label))
                .on_click(cx.listener(move |this, _, window, cx| add(this, window, cx)))
                .into_any_element(),
            Button::new("structure-drop")
                .icon(IconName::Trash)
                .label("Drop")
                .outline()
                .xsmall()
                .disabled(blocked)
                .tooltip(why.unwrap_or("Drop the selected rows, or keep them again"))
                .on_click(cx.listener(|this, _, window, cx| this.toggle_selected(window, cx)))
                .into_any_element(),
        ];
        if self.section == Section::Columns {
            let has_key = self
                .read
                .as_ref()
                .is_some_and(|read| read.columns.iter().any(|c| c.primary_key));
            let fixed = primary_key_refusal(server, has_key);
            tools.push(
                Button::new("structure-primary-key")
                    .icon(IconName::Key)
                    .label("Primary key")
                    .outline()
                    .xsmall()
                    .disabled(self.applying.is_some() || fixed.is_some())
                    .tooltip(
                        why.map(Into::into)
                            .or(fixed)
                            .unwrap_or_else(|| "Choose the columns of the primary key".into()),
                    )
                    .on_click(cx.listener(|this, _, window, cx| this.set_primary_key(window, cx)))
                    .into_any_element(),
            );
        }
        tools
    }
}

/// Hooks for the workspace tests, which drive editing without a pointer.
#[cfg(test)]
impl StructurePane {
    pub fn draft_changes(&self) -> usize {
        self.draft.as_ref().map_or(0, |draft| draft.changes().len())
    }

    pub fn edit_draft(&mut self, edit: impl FnOnce(&mut StructureDraft), cx: &mut Context<Self>) {
        if let Some(draft) = &mut self.draft {
            edit(draft);
        }
        self.show_draft(cx);
    }

    pub fn test_apply(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<SharedString> {
        match self.plan()? {
            Ok(plan) => {
                self.apply(&plan, window, cx);
                None
            }
            Err(why) => Some(why),
        }
    }
}
