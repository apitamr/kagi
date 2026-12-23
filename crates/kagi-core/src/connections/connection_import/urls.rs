//! A list of connection URLs, one a line; blank lines and `#` comments are skipped.

use super::{ConnectionImport, ImportSource};
use crate::connections::draft::non_empty;
use crate::{Engine, ProfileDraft, UrlDraft, type_label};

/// The connections the URLs in `text` name.
pub(super) fn read(text: &str) -> Result<ConnectionImport, String> {
    let mut import = ConnectionImport::new(ImportSource::Urls);
    for (index, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let name = format!("Line {}", index + 1);
        match UrlDraft::parse(line) {
            Ok(url) => {
                let mut draft = url.draft;
                if !draft.engine.is_file_based() {
                    draft.name = server_name(&draft);
                }
                import.push(&name, &draft);
            }
            Err(reason) => import.skip(&name, reason),
        }
    }
    if import.connections.is_empty() && import.skipped.is_empty() {
        return Err("The file has no connections: give URLs one a line, \
                    or TablePlus's or DBeaver's connections file"
            .into());
    }
    Ok(import)
}

/// `shop · MySQL`: a list's URLs often share one host (Redis's database is a number, so its host).
fn server_name(draft: &ProfileDraft) -> String {
    let place = non_empty(&draft.database)
        .filter(|_| draft.engine != Engine::Redis)
        .unwrap_or_else(|| draft.host.trim().to_owned());
    let label = type_label(draft.engine, draft.database_type.as_deref());
    format!("{place} \u{b7} {label}")
}
