//! The part of Transcript Toolkit that has no user interface: it finds agent transcripts,
//! reads chats, rebuilds file versions, searches, hides secrets and keeps the vault.
//! The `ttk` command and the Windows app are both thin layers over this crate.

pub mod agents;
pub mod audit;
pub mod brief;
pub mod chat;
pub mod export;
pub mod find;
pub mod guard;
pub mod handoff;
pub mod paths;
pub mod project;
pub mod redact;
pub mod replay;
pub mod scan;
pub mod search;
pub mod settings;
pub mod sort;
pub mod store;
pub mod update;
pub mod vault;
pub mod when;
pub mod words;
