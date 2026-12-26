//! Native Rust rewrite of Crystal's `GuiEdit` layout editor.
//!
//! The on-disk layout format and the `UiDump\*.json` / `Data\UI\*.json` contract
//! stay compatible with the C# client.  The library is UI-agnostic so the CLI
//! (`--shot`, `--selftest`, `--sync`, `--generate`) can be used without a
//! display; the desktop shell lives behind the default `gui` feature.

pub mod builder;
pub mod cli;
pub mod edit;
pub mod library;
pub mod model;
pub mod names;
mod names_data;
pub mod publish;
pub mod render;
pub mod sync;
pub mod text;

#[cfg(feature = "gui")]
pub mod app;

pub use model::{load_document, save_document_atomic, NodeId, UiClientInfo, UiDocument, UiNode};
