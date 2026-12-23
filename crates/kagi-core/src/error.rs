use crate::Engine;

/// Everything that can go wrong in the domain layer.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum Error {
    /// The profile is missing or has an invalid field.
    #[error("invalid connection profile: {0}")]
    InvalidProfile(&'static str),
    /// No driver for this engine is compiled in or implemented yet.
    #[error("{} is not supported yet", .0.label())]
    Unsupported(Engine),
    /// The server could not be reached or refused the credentials.
    #[error("{0}")]
    Connection(String),
    /// The server rejected or failed a query.
    #[error("{0}")]
    Query(String),
    /// What the user wrote can't be used as asked; the message says why.
    #[error("{0}")]
    Invalid(String),
    /// The connection went away: opening it again may help.
    #[error("{0}")]
    Lost(String),
    /// The table can't be read whole: its rows show once `column` is filtered (Redis's `items`).
    #[error("{message}")]
    FilterNeeded {
        /// The column to filter by.
        column: String,
        /// How to pick the rows, for the user.
        message: String,
    },
    /// The statement was stopped because the user asked ([`crate::Canceller`]).
    #[error("Query cancelled")]
    Cancelled,
    /**
     * A save failed after its first `done` changes were written, which a
     * server without transactions (`CrateDB`) can't take back.
     */
    #[error("{message}")]
    PartlySaved {
        /// How many of the save's changes, in order, were written.
        done: usize,
        /// What went wrong, and that those stay.
        message: String,
    },
    /// A dump's or restore's program isn't installed; the message says how to get it.
    #[error("{program} wasn't found. {}", crate::tool_hint(program))]
    ToolMissing {
        /// The program looked for (`mongodump`).
        program: String,
    },
    /// Saved profiles or secrets could not be read or written.
    #[error("{0}")]
    Storage(String),
    /// An update could not be checked for, downloaded or installed.
    #[error("{0}")]
    Update(String),
}

impl Error {
    /// `self` as [`Error::PartlySaved`] when `server` wrote `done` changes before it and can't undo them.
    #[must_use]
    pub fn after_written(self, done: usize, server: &str) -> Self {
        let kept = match done {
            0 => return self,
            1 => {
                format!("The change before it was saved: {server} has no transactions to undo it.")
            }
            n => format!(
                "The {n} changes before it were saved: {server} has no transactions to undo them."
            ),
        };
        let reason = match self {
            Self::Cancelled => "Stopped.".to_owned(),
            other => other.to_string(),
        };
        Self::PartlySaved {
            done,
            message: format!("{reason} {kept}"),
        }
    }

    /// A connection that went away, with the client's or server's `detail`.
    #[must_use]
    pub fn lost(detail: impl std::fmt::Display) -> Self {
        Self::Lost(format!("The connection to the server was lost ({detail})."))
    }

    /// An object asked for by name that the database no longer has.
    #[must_use]
    pub fn gone(name: &str) -> Self {
        Self::Query(format!(
            "\u{201c}{name}\u{201d} is gone; refresh the schema."
        ))
    }
}

/// Result alias for the domain layer.
pub type Result<T, E = Error> = std::result::Result<T, E>;
