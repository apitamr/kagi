//! Moving data in and out: copy, import, export, dumps, and file transfers.

pub(in crate::views::workspace) mod copy_as;
pub mod download;
pub mod dump;
pub(in crate::views::workspace) mod export;
pub(in crate::views::workspace) mod import;
pub(crate) mod publish;
pub(in crate::views::workspace) mod save_as;
pub mod transfer;
pub(in crate::views::workspace) mod upload;
