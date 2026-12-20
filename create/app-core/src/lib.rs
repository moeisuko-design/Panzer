pub mod db;
pub mod input;
pub mod lifecycle;
pub mod models;

pub use db::{CoreDb, DbError};
pub use input::{CoreCommand, InputProfile, Point2D, Rect2D, StrokePoint};
pub use lifecycle::{ModuleLifecycle, ModuleRegistry, ModuleTransition};
pub use models::{
    AppSettings, Bookmark, DashboardSnapshot, FileKind, HistoryEntry, ModuleId, ModuleUsage,
    RecentFile,
};
