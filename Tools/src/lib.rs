//! RustCrystal 工具集：图库编辑器、图库查看器、自动补丁管理工具。
//!
//! 对应 C# 项目 `LibraryEditor`、`LibraryViewer`、`AutoPatcherAdminV2` 的 Rust 重写，
//! 统一使用 eframe/egui 构建现代化桌面窗体。

pub mod theme;
pub mod ui;

pub mod library;
pub mod patcher;

/// 工具集版本标识。
pub const TOOLS_VERSION: &str = env!("CARGO_PKG_VERSION");
