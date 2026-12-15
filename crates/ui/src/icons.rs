//! 内嵌 Lucide 图标字体（`assets/lucide.woff2`）与 Open-DevEco 应用 SVG 矢量图标（`assets/icon.svg`）。
//! 码点均与 `assets/lucide.css` 一一对应。

#![allow(dead_code)]

/// 跨平台共享的 Lucide 图标字体字节（`lucide.woff2`）。
pub const LUCIDE_FONT: &[u8] = include_bytes!("../../../assets/lucide.woff2");

/// `assets/lucide.woff2` 与 `assets/lucide.css` 中声明的字体族名称。
pub const LUCIDE_FAMILY: &str = "lucide";

/// Open-DevEco 品牌 SVG 矢量图标源码。
pub const APP_ICON_SVG: &str = include_str!("../../../assets/icon.svg");

/// `.icon-search` (`\e151`)
pub const SEARCH: &str = "\u{e151}";
/// `.icon-settings` (`\e154`)
pub const SETTINGS: &str = "\u{e154}";
/// `.icon-folder-plus` (`\e0d9`)
pub const FOLDER_PLUS: &str = "\u{e0d9}";
/// `.icon-folder-open` (`\e247`)
pub const FOLDER_OPEN: &str = "\u{e247}";
/// `.icon-git-branch` (`\e0e2`)
pub const GIT_BRANCH: &str = "\u{e0e2}";
/// `.icon-arrow-left` (`\e048`)
pub const ARROW_LEFT: &str = "\u{e048}";
/// `.icon-refresh-cw` (`\e145`)
pub const REFRESH_CW: &str = "\u{e145}";
/// `.icon-check-circle` (`\e07c`)
pub const CHECK_CIRCLE: &str = "\u{e07c}";
/// `.icon-play` (`\e13c`)
pub const PLAY: &str = "\u{e13c}";
/// `.icon-bug` (`\e20c`)
pub const BUG: &str = "\u{e20c}";
/// `.icon-terminal` (`\e181`)
pub const TERMINAL: &str = "\u{e181}";
/// `.icon-activity` (`\e038`)
pub const ACTIVITY: &str = "\u{e038}";
/// `.icon-layers` (`\e529`)
pub const LAYERS: &str = "\u{e529}";
/// `.icon-smartphone` (`\e163`)
pub const SMARTPHONE: &str = "\u{e163}";
/// `.icon-book-open` (`\e05f`)
pub const BOOK_OPEN: &str = "\u{e05f}";
/// `.icon-sliders-horizontal` (`\e29a`)
pub const SLIDERS_HORIZONTAL: &str = "\u{e29a}";
/// `.icon-folder-root` (`\e4c8`)
pub const FOLDER_ROOT: &str = "\u{e4c8}";
/// `.icon-file-code` (`\e0c3`)
pub const FILE_CODE: &str = "\u{e0c3}";
/// `.icon-braces` (`\e36a`)
pub const BRACES: &str = "\u{e36a}";
