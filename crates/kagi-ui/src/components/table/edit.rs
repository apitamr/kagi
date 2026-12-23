/*!
 * In-place cell editing for [`Table`]: the cell cursor, the text or custom
 * editor, and committing or rejecting an edit. The table never changes its
 * own rows: it emits [`TableEvent::CellEdited`] and the caller applies the
 * value with [`Table::set_cell`] or turns it down with [`Table::reject_edit`].
 */

use std::rc::Rc;

use gpui::{
    Action, AnyElement, App, AppContext, Context, Entity, Focusable, KeyBinding, KeyContext,
    KeyDownEvent, SharedString, Subscription, WeakEntity, Window, actions,
};

use super::{KEY_CONTEXT, Table, TableEvent};
use crate::components::{
    DEFAULT_CELL, InputEvent, InputNewLine, InputSubmit, NULL_CELL, TextInput, input, keys_label,
};
use crate::styled::Sizable;

/**
 * The keys of a long value's editor as bound now (an app can rebind them under
 * `TableCellEditor > TextInput`); an unbound one is left out.
 */
pub(super) fn editor_hint(cx: &App) -> String {
    let stack: Vec<KeyContext> = [EDITOR_CONTEXT, input::KEY_CONTEXT]
        .into_iter()
        .filter_map(|name| KeyContext::try_from(name).ok())
        .collect();
    let keymap = cx.key_bindings();
    let keymap = keymap.borrow();
    // The last binding whose keys reach the action here, as dispatch picks.
    let keys = |action: &dyn Action| {
        keymap
            .bindings_for_action(action)
            .rev()
            .find(|binding| {
                let (found, _) = keymap.bindings_for_input(binding.keystrokes(), &stack);
                found
                    .first()
                    .is_some_and(|found| found.action().partial_eq(action))
            })
            .map(|binding| keys_label(binding.keystrokes()))
    };
    [
        (keys(&InputSubmit), "save"),
        (keys(&CancelEdit), "cancel"),
        (keys(&InputNewLine), "new line"),
    ]
    .into_iter()
    .filter_map(|(keys, what)| keys.map(|keys| format!("{keys} {what}")))
    .collect::<Vec<_>>()
    .join(" \u{b7} ")
}

/// Lines a long value's editor shows before it scrolls.
pub(super) const EXPANDED_ROWS: usize = 6;

actions!(
    table,
    [
        EditCell,
        MoveCellLeft,
        MoveCellRight,
        CommitEditNext,
        CommitEditPrev,
        CancelEdit,
    ]
);

/**
 * Key context of the element around an open cell editor. The table drops
 * its own context while editing, so its row keys don't reach past the
 * editor.
 */
pub(super) const EDITOR_CONTEXT: &str = "TableCellEditor";

pub(super) fn bind_keys(cx: &mut App) {
    let table = Some(KEY_CONTEXT);
    let editor = Some(EDITOR_CONTEXT);
    cx.bind_keys([
        KeyBinding::new("enter", EditCell, table),
        KeyBinding::new("f2", EditCell, table),
        KeyBinding::new("left", MoveCellLeft, table),
        KeyBinding::new("right", MoveCellRight, table),
        KeyBinding::new("tab", CommitEditNext, editor),
        KeyBinding::new("shift-tab", CommitEditPrev, editor),
        KeyBinding::new("escape", CancelEdit, editor),
    ]);
}

pub(super) type EditorRenderer = Rc<dyn Fn(&CellEditor, &mut Window, &mut App) -> AnyElement>;

/// How a column's cells are edited; see [`super::Column::editable`].
#[derive(Clone)]
pub(super) enum ColumnEditor {
    Text,
    Custom(EditorRenderer),
}

/**
 * What a custom cell editor gets; see [`super::Column::editor`]. Call
 * [`Self::commit`] with the new value (e.g. from a `Select`'s `on_change`)
 * or [`Self::cancel`].
 */
#[derive(Clone)]
pub struct CellEditor {
    /// Row index in the original `rows` order.
    pub row: usize,
    /// Column index.
    pub column: usize,
    /**
     * The value the editor opens with: the cell's text, or the rejected
     * value after [`Table::reject_edit`].
     */
    pub value: SharedString,
    /**
     * The message from [`Table::reject_edit`], if the last commit was
     * turned down.
     */
    pub error: Option<SharedString>,
    pub(super) table: WeakEntity<Table>,
}

impl CellEditor {
    /**
     * Ends the edit with `value`. The table emits
     * [`TableEvent::CellEdited`] unless the value is unchanged.
     */
    pub fn commit(&self, value: impl Into<SharedString>, window: &mut Window, cx: &mut App) {
        let value = value.into();
        let (row, column) = (self.row, self.column);
        self.table
            .update(cx, |table, cx| {
                if table.editing_cell() == Some((row, column)) {
                    table.commit(value, Step::Stay, window, cx);
                }
            })
            .ok();
    }

    /// Ends the edit without a change.
    pub fn cancel(&self, window: &mut Window, cx: &mut App) {
        let (row, column) = (self.row, self.column);
        self.table
            .update(cx, |table, cx| {
                if table.editing_cell() == Some((row, column)) {
                    table.cancel_edit(window, cx);
                }
            })
            .ok();
    }
}

/// The open editor.
pub(super) struct Editing {
    /// Data index.
    pub row: usize,
    pub column: usize,
    /// What the editor opened with.
    pub value: SharedString,
    pub error: Option<SharedString>,
    /// The text editor; `None` for a custom one.
    pub input: Option<Entity<TextInput>>,
    /**
     * The text editor opens as a larger multi-line box over the grid: the
     * value doesn't fit the cell (it is wider, or has line breaks), or
     * [`super::Table::expand_editor`] is on.
     */
    pub expanded: bool,
    _subscription: Option<Subscription>,
}

/// Where the cell cursor goes after a commit.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Step {
    /// Stays on the cell and takes focus back.
    Stay,
    /// Stays on the cell; focus has already moved elsewhere.
    Away,
    /// The same column in the next row.
    Down,
    /// Opens the next editable cell (wrapping to the next row).
    Next,
    /// Opens the previous editable cell.
    Prev,
}

impl Table {
    /// The cell being edited, as (data row, column).
    #[must_use]
    pub fn editing_cell(&self) -> Option<(usize, usize)> {
        self.editing.as_ref().map(|edit| (edit.row, edit.column))
    }

    /**
     * Opens the editor on a cell (data row, column), as if the user had
     * double-clicked it. Does nothing if the column isn't editable.
     */
    pub fn edit_cell(
        &mut self,
        row: usize,
        column: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(display_ix) = self.display_ix(row) else {
            return;
        };
        if self.columns.get(column).is_none_or(|c| c.editor.is_none())
            || !self.visibility.is_visible(column)
        {
            return;
        }
        self.finish_edit(window, cx);
        self.select_display(display_ix, false, false, cx);
        self.set_active_column(column, cx);
        self.begin_edit(None, None, window, cx);
    }

    /**
     * Turns down the last [`TableEvent::CellEdited`]: reopens the editor
     * on that cell with the rejected value and shows `message` under it.
     * Call it from the event's subscriber instead of applying the value.
     */
    pub fn reject_edit(
        &mut self,
        message: impl Into<SharedString>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((row, column, value)) = self.last_commit.take() else {
            return;
        };
        let Some(display_ix) = self.display_ix(row) else {
            return;
        };
        // A Tab commit has already opened the next cell.
        self.editing = None;
        self.select_display(display_ix, false, false, cx);
        self.set_active_column(column, cx);
        self.begin_edit(Some(value), Some(message.into()), window, cx);
    }

    pub(super) fn has_editors(&self) -> bool {
        self.columns.iter().any(|column| column.editor.is_some())
    }

    /**
     * Whether the table has a cell cursor: it has editable columns, or is
     * a grid of cell ranges.
     */
    pub(super) fn has_cell_cursor(&self) -> bool {
        self.has_editors() || (self.cell_ranges && !self.columns.is_empty())
    }

    /**
     * Column of the cell cursor: the last one moved to, else the first
     * editable one (a grid: the first). `None` without a cell cursor.
     */
    pub(super) fn cursor_column(&self) -> Option<usize> {
        if !self.has_cell_cursor() {
            return None;
        }
        self.active_column.or_else(|| {
            self.visibility
                .shown()
                .iter()
                .copied()
                .find(|&ix| self.columns[ix].editor.is_some())
                .or(Some(self.visibility.first()))
        })
    }

    pub(super) fn cell_value(&self, row: usize, column: usize) -> SharedString {
        self.row_cells(row)
            .and_then(|cells| cells.get(column))
            .cloned()
            .unwrap_or_default()
    }

    /**
     * Opens the editor on the cursor's cell with `value` (default: the
     * cell's text).
     */
    pub(super) fn begin_edit(
        &mut self,
        value: Option<SharedString>,
        error: Option<SharedString>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (Some(row), Some(column)) = (self.active, self.cursor_column()) else {
            return;
        };
        let Some(editor) = self.columns.get(column).and_then(|c| c.editor.clone()) else {
            return;
        };
        let mut value = value.unwrap_or_else(|| self.cell_value(row, column));
        // A NULL or DEFAULT cell opens empty.
        if value == NULL_CELL || value == DEFAULT_CELL {
            value = SharedString::default();
        }
        let expanded =
            matches!(editor, ColumnEditor::Text) && (self.expand_editor || Self::too_long(&value));
        let (input, subscription) = match editor {
            ColumnEditor::Text => {
                let input = cx.new(|cx| {
                    let input = TextInput::new(window, cx).plain(true).with_size(self.size);
                    // Multi-line before the text, so its line breaks stay.
                    let mut input = if expanded {
                        input.multi_line(EXPANDED_ROWS)
                    } else {
                        input
                    };
                    input.set_text(value.clone(), cx);
                    let end = input.text().len();
                    input.set_selection(end..end, cx);
                    input
                });
                let subscription = cx.subscribe_in(&input, window, Self::on_input_event);
                window.focus(&input.focus_handle(cx), cx);
                (Some(input), Some(subscription))
            }
            ColumnEditor::Custom(_) => {
                /*
                 * The editor's first control takes focus once it is drawn
                 * (see `focus_editor_control`); until then the wrapper has it.
                 */
                window.focus(&self.editor_focus, cx);
                self.pending_editor_focus = true;
                (None, None)
            }
        };
        self.editing = Some(Editing {
            row,
            column,
            value,
            error,
            input,
            expanded,
            _subscription: subscription,
        });
        if let Some(display_ix) = self.display_ix(row) {
            self.scroll_handle.scroll_to_item(display_ix);
        }
        cx.notify();
    }

    /**
     * Whether `value` needs the larger editor: it has line breaks. A
     * single line, however long, edits in its cell, which scrolls.
     */
    fn too_long(value: &str) -> bool {
        value.contains(['\n', '\r'])
    }

    /**
     * Called from render: once the frame that first draws a custom editor
     * is done, moves focus from the wrapper to the editor's first control.
     * If it has none, the wrapper keeps focus so Escape and Tab still work.
     */
    pub(super) fn focus_editor_control(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !std::mem::take(&mut self.pending_editor_focus) {
            return;
        }
        cx.defer_in(window, |this, window, cx| {
            let wrapper = &this.editor_focus;
            if wrapper.is_focused(window) {
                window.focus_next(cx);
                if !wrapper.contains_focused(window, cx) {
                    window.focus(wrapper, cx);
                }
            }
        });
    }

    fn on_input_event(
        &mut self,
        input: &Entity<TextInput>,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(edit) = self.editing.as_mut() else {
            return;
        };
        // A Tab commit may have opened another cell before this arrived.
        if edit.input.as_ref() != Some(input) {
            return;
        }
        match event {
            InputEvent::Submit(text) => self.commit(text.clone(), Step::Down, window, cx),
            /*
             * Leaving a rejected value unchanged gives up on it rather than
             * committing it again and pulling focus back.
             */
            InputEvent::Blur if edit.error.is_some() => self.cancel_edit(window, cx),
            InputEvent::Blur => {
                let text = input.read(cx).text().clone();
                self.commit(text, Step::Away, window, cx);
            }
            InputEvent::Change(_) => {
                if edit.error.take().is_some() {
                    cx.notify();
                }
            }
            InputEvent::Focus => {}
        }
    }

    /**
     * Closes the editor with `value`, emits [`TableEvent::CellEdited`] if
     * it changed, then moves the cursor by `step`.
     */
    pub(super) fn commit(
        &mut self,
        value: SharedString,
        step: Step,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(edit) = self.editing.take() else {
            return;
        };
        let (row, column) = (edit.row, edit.column);
        let current = self.cell_value(row, column);
        // Leaving a NULL or DEFAULT cell empty keeps it so.
        let unchanged = current == value
            || ((current == NULL_CELL || current == DEFAULT_CELL) && value.is_empty());
        if !unchanged {
            self.last_commit = Some((row, column, value.clone()));
            cx.emit(TableEvent::CellEdited { row, column, value });
        }
        if step != Step::Away {
            window.focus(&self.focus_handle, cx);
        }
        match step {
            Step::Stay | Step::Away => {}
            Step::Down => self.select_display(self.next_display(), false, false, cx),
            Step::Next | Step::Prev => {
                if let Some((display_ix, column)) = self.step_editable(row, column, step) {
                    self.select_display(display_ix, false, false, cx);
                    self.set_active_column(column, cx);
                    self.begin_edit(None, None, window, cx);
                }
            }
        }
        cx.notify();
    }

    /// As (display row, column).
    fn step_editable(&self, row: usize, column: usize, step: Step) -> Option<(usize, usize)> {
        let editable: Vec<usize> = self
            .visibility
            .shown()
            .iter()
            .copied()
            .filter(|&ix| self.columns[ix].editor.is_some())
            .collect();
        let display_ix = self.display_ix(row)?;
        // Before and after are places in the display order, not indexes.
        let place = |ix: usize| self.visibility.position(ix);
        if step == Step::Next {
            if let Some(&next) = editable.iter().find(|&&ix| place(ix) > place(column)) {
                return Some((display_ix, next));
            }
            (display_ix + 1 < self.order.len()).then(|| (display_ix + 1, editable[0]))
        } else {
            if let Some(&prev) = editable.iter().rev().find(|&&ix| place(ix) < place(column)) {
                return Some((display_ix, prev));
            }
            let last = *editable.last()?;
            display_ix.checked_sub(1).map(|prev_row| (prev_row, last))
        }
    }

    /// Closes the editor without a change.
    pub(super) fn cancel_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.editing.take().is_some() {
            window.focus(&self.focus_handle, cx);
            cx.notify();
        }
    }

    /**
     * Ends an open edit before the pointer moves elsewhere: a text editor
     * commits what it holds, a custom one closes.
     */
    pub(super) fn finish_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(edit) = &self.editing else {
            return;
        };
        match &edit.input {
            Some(input) if edit.error.is_none() => {
                let text = input.read(cx).text().clone();
                self.commit(text, Step::Stay, window, cx);
            }
            _ => self.cancel_edit(window, cx),
        }
    }

    fn commit_and_step(&mut self, step: Step, window: &mut Window, cx: &mut Context<Self>) {
        let Some(edit) = &self.editing else {
            return;
        };
        let value = match &edit.input {
            Some(input) => input.read(cx).text().clone(),
            None => self.cell_value(edit.row, edit.column),
        };
        self.commit(value, step, window, cx);
    }

    pub(super) fn commit_next(
        &mut self,
        _: &CommitEditNext,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.commit_and_step(Step::Next, window, cx);
    }

    pub(super) fn commit_prev(
        &mut self,
        _: &CommitEditPrev,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.commit_and_step(Step::Prev, window, cx);
    }

    pub(super) fn cancel(&mut self, _: &CancelEdit, window: &mut Window, cx: &mut Context<Self>) {
        self.cancel_edit(window, cx);
    }

    pub(super) fn edit_action(
        &mut self,
        _: &EditCell,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.active.is_none() || self.cursor_column().is_none() {
            cx.propagate();
            return;
        }
        self.begin_edit(None, None, window, cx);
    }

    pub(super) fn move_left(&mut self, _: &MoveCellLeft, _: &mut Window, cx: &mut Context<Self>) {
        self.move_cursor(false, cx);
    }

    pub(super) fn move_right(&mut self, _: &MoveCellRight, _: &mut Window, cx: &mut Context<Self>) {
        self.move_cursor(true, cx);
    }

    fn move_cursor(&mut self, right: bool, cx: &mut Context<Self>) {
        let Some(column) = self.cursor_column() else {
            cx.propagate();
            return;
        };
        let column = self.visibility.step(column, if right { 1 } else { -1 });
        self.place_cursor(column, cx);
    }

    /**
     * Puts the cell cursor on `column` of the active row (the first row
     * when none is), scrolled into view: a "go to column" over a wide
     * grid. Returns whether it moved: not without a cell cursor or a row
     * to hold it, nor to a hidden or missing column.
     */
    pub fn go_to_column(&mut self, column: usize, cx: &mut Context<Self>) -> bool {
        if !self.has_cell_cursor()
            || self.order.is_empty()
            || column >= self.columns.len()
            || !self.visibility.is_visible(column)
        {
            return false;
        }
        self.place_cursor(column, cx);
        true
    }

    fn place_cursor(&mut self, column: usize, cx: &mut Context<Self>) {
        self.set_active_column(column, cx);
        self.reveal_column(column);
        self.range_anchor = None;
        if self.active.is_none() && !self.order.is_empty() {
            self.select_display(0, false, false, cx);
        }
        cx.notify();
    }

    /**
     * Moves the cell cursor to `column`, saying so with
     * [`TableEvent::RangeChange`] when the cell in front changes column
     * (a row change says so itself), so a viewer of that cell follows.
     */
    pub(super) fn set_active_column(&mut self, column: usize, cx: &mut Context<Self>) {
        if self.active_column != Some(column) {
            self.active_column = Some(column);
            cx.emit(TableEvent::RangeChange);
        }
    }

    /**
     * Typing on the cell cursor opens its editor: a text editor starts
     * with the typed character, a custom one just opens.
     */
    pub(super) fn on_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.editing.is_some() || !self.focus_handle.is_focused(window) || self.active.is_none()
        {
            return;
        }
        let keystroke = &event.keystroke;
        let modifiers = keystroke.modifiers;
        if modifiers.control || modifiers.alt || modifiers.platform || modifiers.function {
            return;
        }
        let Some(typed) = keystroke
            .key_char
            .as_ref()
            .filter(|text| !text.is_empty() && !text.chars().any(char::is_control))
        else {
            return;
        };
        let Some(editor) = self
            .cursor_column()
            .and_then(|column| self.columns[column].editor.as_ref())
        else {
            return;
        };
        let value = matches!(editor, ColumnEditor::Text).then(|| typed.clone().into());
        self.begin_edit(value, None, window, cx);
        cx.stop_propagation();
    }
}
