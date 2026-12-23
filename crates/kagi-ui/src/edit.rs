/*!
 * The edit actions every editable component takes (undo, redo, the
 * clipboard, selecting all), shared so one app menu item reaches whichever
 * of them has focus.
 */

use gpui::actions;

actions!(
    edit,
    [
        /// Undoes the last edit.
        Undo,
        /// Redoes the edit last undone.
        Redo,
        /// Cuts the selection to the clipboard.
        Cut,
        /// Copies the selection to the clipboard.
        Copy,
        /// Pastes the clipboard.
        Paste,
        /// Selects everything.
        SelectAll,
    ]
);
