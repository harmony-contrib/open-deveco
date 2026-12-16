//! 内嵌 Lucide 图标字体（`assets/lucide.woff2`）与 Open-DevEco 应用 SVG 矢量图标（`assets/icon.svg`）。
//! 码点均与 `assets/lucide.css` 一一对应。

#![allow(dead_code)]

/// 跨平台共享的 Lucide 图标字体字节（`lucide.woff2`）。
pub const LUCIDE_FONT: &[u8] = include_bytes!("../../../assets/lucide.woff2");

/// `assets/lucide.woff2` 与 `assets/lucide.css` 中声明的字体族名称。
pub const LUCIDE_FAMILY: &str = "lucide";

/// Open-DevEco 品牌 SVG 矢量图标源码。
pub const APP_ICON_SVG: &str = include_str!("../../../assets/icon.svg");

pub const SEARCH: &str = "\u{e151}";
pub const SETTINGS: &str = "\u{e154}";
pub const FOLDER_PLUS: &str = "\u{e0d9}";
pub const FOLDER_OPEN: &str = "\u{e247}";
pub const FOLDER: &str = "\u{e0d7}";
pub const FOLDER_TREE: &str = "\u{e33c}";
pub const FOLDER_ROOT: &str = "\u{e4c8}";
pub const GIT_BRANCH: &str = "\u{e0e2}";
pub const ARROW_LEFT: &str = "\u{e048}";
pub const REFRESH_CW: &str = "\u{e145}";
pub const CHECK_CIRCLE: &str = "\u{e07c}";
pub const PLAY: &str = "\u{e13c}";
pub const PAUSE: &str = "\u{e12e}";
pub const SQUARE: &str = "\u{e167}";
pub const STEP_FORWARD: &str = "\u{e3ea}";
pub const ARROW_DOWN_TO_LINE: &str = "\u{e455}";
pub const ARROW_UP_FROM_LINE: &str = "\u{e45a}";
pub const BUG: &str = "\u{e20c}";
pub const HAMMER: &str = "\u{e0ec}";
pub const TERMINAL: &str = "\u{e181}";
pub const ACTIVITY: &str = "\u{e038}";
pub const LAYERS: &str = "\u{e529}";
pub const SMARTPHONE: &str = "\u{e163}";
pub const CPU: &str = "\u{e0a9}";
pub const PACKAGE: &str = "\u{e129}";
pub const LIST_TREE: &str = "\u{e408}";
pub const BOOK_OPEN: &str = "\u{e05f}";
pub const SLIDERS_HORIZONTAL: &str = "\u{e29a}";
pub const FILE_CODE: &str = "\u{e0c3}";
pub const FILE_TEXT: &str = "\u{e0cc}";
pub const BRACES: &str = "\u{e36a}";
pub const CHEVRON_DOWN: &str = "\u{e06d}";
pub const CHEVRON_RIGHT: &str = "\u{e06f}";
pub const PANEL_LEFT: &str = "\u{e12a}";
pub const PANEL_RIGHT: &str = "\u{e431}";
pub const PANEL_BOTTOM: &str = "\u{e42c}";
pub const X: &str = "\u{e1b2}";
pub const COPY: &str = "\u{e09e}";
pub const COLUMNS_2: &str = "\u{e098}";
pub const ROWS_2: &str = "\u{e439}";
pub const PIN: &str = "\u{e259}";
pub const PIN_OFF: &str = "\u{e2b6}";
pub const HISTORY: &str = "\u{e1f5}";
pub const PENCIL: &str = "\u{e1f9}";
pub const FILE_PLUS: &str = "\u{e0c9}";
pub const TRASH_2: &str = "\u{e18e}";
pub const WRENCH: &str = "\u{e1b1}";
pub const PLUS: &str = "\u{e13d}";
pub const LOCATE_FIXED: &str = "\u{e1db}";
pub const CHEVRONS_DOWN_UP: &str = "\u{e228}";
