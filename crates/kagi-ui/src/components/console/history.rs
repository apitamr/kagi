//! The commands typed into the console, walked with Up and Down. No GPUI.

/// Commands entered, oldest first, with a cursor for browsing them.
#[derive(Debug)]
pub struct CommandHistory {
    entries: Vec<String>,
    capacity: usize,
    /// The entry being shown, or `None` while the user's own text is.
    cursor: Option<usize>,
    draft: String,
}

impl CommandHistory {
    /// An empty history keeping at most `capacity` commands.
    #[must_use]
    pub fn new(capacity: usize) -> Self {
        Self {
            entries: Vec::new(),
            capacity,
            cursor: None,
            draft: String::new(),
        }
    }

    /// The commands, oldest first.
    #[must_use]
    pub fn entries(&self) -> &[String] {
        &self.entries
    }

    /**
     * Records a command that was entered and stops browsing. Empty
     * commands and a repeat of the last one are not kept.
     */
    pub fn record(&mut self, command: &str) {
        self.cursor = None;
        self.draft.clear();
        if command.trim().is_empty() || self.entries.last().is_some_and(|last| last == command) {
            return;
        }
        self.entries.push(command.to_owned());
        let over = self.entries.len().saturating_sub(self.capacity);
        self.entries.drain(..over);
    }

    /**
     * Steps to the previous command. `current` is what the input holds,
     * kept as the draft when browsing starts. Stays on the oldest command
     * at the end; `None` when there are no commands.
     */
    pub fn previous(&mut self, current: &str) -> Option<&str> {
        let last = self.entries.len().checked_sub(1)?;
        let ix = match self.cursor {
            None => {
                current.clone_into(&mut self.draft);
                last
            }
            Some(ix) => ix.saturating_sub(1),
        };
        self.cursor = Some(ix);
        self.entries.get(ix).map(String::as_str)
    }

    /**
     * Steps to the next command, and past the newest back to the draft.
     * `None` when not browsing.
     */
    pub fn next(&mut self) -> Option<&str> {
        let ix = self.cursor?;
        if ix + 1 < self.entries.len() {
            self.cursor = Some(ix + 1);
            self.entries.get(ix + 1).map(String::as_str)
        } else {
            self.cursor = None;
            Some(&self.draft)
        }
    }

    /// Stops browsing without changing the text (the user edited it).
    pub fn stop(&mut self) {
        self.cursor = None;
    }
}
