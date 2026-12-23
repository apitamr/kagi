/*!
 * Selecting log lines and copying them. A selection is a run of entries
 * (a line with line breaks is one entry), kept by entry number so it
 * survives filtering and the oldest lines being dropped.
 */

use gpui::{ClipboardItem, Context, Window};

use super::log::format_clock;
use super::{Console, LEVEL_CHARS, log::Row};

impl Console {
    /**
     * The selected entries' text as the log shows it (time, level, text),
     * one row per line, or `None` when nothing is selected. Entries the
     * filter hides are left out.
     */
    #[must_use]
    pub fn selected_text(&self) -> Option<String> {
        let (anchor, head) = self.lines?;
        let (low, high) = (anchor.min(head), anchor.max(head));
        let text = self
            .log
            .rows_of(low, high)
            .map(|row| self.row_line(row))
            .collect::<Vec<_>>()
            .join("\n");
        (!text.is_empty()).then_some(text)
    }

    /// Clears the line selection.
    pub fn clear_selection(&mut self, cx: &mut Context<Self>) {
        if self.lines.take().is_some() {
            cx.notify();
        }
    }

    /// Whether `row` belongs to a selected entry.
    pub(super) fn row_selected(&self, row: &Row) -> bool {
        self.lines.is_some_and(|(anchor, head)| {
            (anchor.min(head)..=anchor.max(head)).contains(&row.entry)
        })
    }

    /// A row as one line of text; continuation rows are indented to line the text up.
    pub(super) fn row_line(&self, row: &Row) -> String {
        let time = row
            .time
            .map_or_default(|ms| format!("{} ", format_clock(ms, self.utc_offset)));
        if row.first {
            format!("{time}{:<LEVEL_CHARS$} {}", row.level.label(), row.text)
        } else {
            let indent = time.chars().count() + LEVEL_CHARS + 1;
            format!("{:indent$}{}", "", row.text)
        }
        .trim_end()
        .to_owned()
    }

    /// A press on a row; focus moves to the log so the keys act on it.
    pub(super) fn press_row(
        &mut self,
        entry: u64,
        extend: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.log_focus, cx);
        self.lines = match (self.lines, extend) {
            (Some((anchor, _)), true) => Some((anchor, entry)),
            _ => Some((entry, entry)),
        };
        cx.notify();
    }

    /// Moves the selection to the neighboring entry; with nothing selected it starts at the newest.
    pub(super) fn step_selection(&mut self, forward: bool, extend: bool, cx: &mut Context<Self>) {
        let newest = self.log.newest_entry();
        let head = match self.lines {
            Some((_, head)) => self.log.neighbor_entry(head, forward).or(Some(head)),
            None => newest,
        };
        let Some(head) = head else {
            return;
        };
        let anchor = match (self.lines, extend) {
            (Some((anchor, _)), true) => anchor,
            _ => head,
        };
        self.lines = Some((anchor, head));
        self.list.scroll_to_item(self.log.first_visible_from(head));
        cx.notify();
    }

    /// Cmd/Ctrl+A in the log: every visible entry.
    pub(super) fn select_all_lines(&mut self, cx: &mut Context<Self>) {
        let last = self.log.newest_entry();
        if let (Some(first), Some(last)) = (self.log.entry_at(0), last) {
            self.lines = Some((first, last));
            cx.notify();
        }
    }

    /// Cmd/Ctrl+C in the log: the selected lines to the clipboard.
    pub(super) fn copy_lines(&mut self, cx: &mut Context<Self>) {
        if let Some(text) = self.selected_text() {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }
}
