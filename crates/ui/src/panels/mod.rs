//! 主工作区停靠功能面板（一面板一文件）。

pub mod build_logs;
pub mod debug;
pub mod hilog;
pub mod inspector;
pub mod previewer;
pub mod problems;
pub mod profiler;
pub mod project_tree;
pub mod references;
pub mod resource_index;
pub mod structure_outline;
pub mod terminal;

pub use build_logs::logs_panel;
pub use debug::debug_panel;
pub use hilog::hilog_panel;
pub use inspector::inspector_body;
pub use previewer::previewer_body;
pub use problems::problems_panel;
pub use profiler::profiler_body;
pub use project_tree::left_explorer_panel;
pub use references::references_panel;
pub use terminal::terminal_panel;
