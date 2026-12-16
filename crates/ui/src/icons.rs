//! 内嵌 Lucide 图标字体（`assets/lucide.woff2`）与 Open-DevEco 应用 SVG 矢量图标（`assets/icon.svg`）。
//! 码点均与 `assets/lucide.css` 一一对应。

#![allow(dead_code)]

/// 跨平台共享的 Lucide 图标字体字节（`lucide.woff2`）。
pub const LUCIDE_FONT: &[u8] = include_bytes!("../../../assets/lucide.woff2");

/// `assets/lucide.woff2` 与 `assets/lucide.css` 中声明的字体族名称。
pub const LUCIDE_FAMILY: &str = "lucide";

/// Open-DevEco 品牌 SVG 矢量图标源码。
pub const APP_ICON_SVG: &str = include_str!("../../../assets/icon.svg");

// ── 通用导航与操作 ──────────────────────────────────────────────────────────
pub const SEARCH: &str = "\u{e151}";
pub const SEARCH_CODE: &str = "\u{e4ab}";
pub const SETTINGS: &str = "\u{e154}";
pub const SLIDERS_HORIZONTAL: &str = "\u{e29a}";
pub const WRENCH: &str = "\u{e1b1}";
pub const PLUS: &str = "\u{e13d}";
pub const X: &str = "\u{e1b2}";
pub const CHECK: &str = "\u{e06c}";
pub const CHECK_CHECK: &str = "\u{e38e}";
pub const CHECK_CIRCLE: &str = "\u{e07c}";
pub const COPY: &str = "\u{e09e}";
pub const PENCIL: &str = "\u{e1f9}";
pub const TRASH_2: &str = "\u{e18e}";
pub const SAVE: &str = "\u{e14d}";
pub const SAVE_ALL: &str = "\u{e40f}";
pub const REFRESH_CW: &str = "\u{e145}";
pub const REFRESH_CCW: &str = "\u{e144}";
pub const ROTATE_CCW: &str = "\u{e148}";
pub const ROTATE_CW: &str = "\u{e149}";
pub const DOWNLOAD: &str = "\u{e0b2}";
pub const UPLOAD: &str = "\u{e19e}";
pub const EXTERNAL_LINK: &str = "\u{e0b9}";
pub const LINK: &str = "\u{e102}";
pub const FILTER: &str = "\u{e0dc}";
pub const LIST_FILTER: &str = "\u{e460}";
pub const LOCATE_FIXED: &str = "\u{e1db}";
pub const EYE: &str = "\u{e0ba}";
pub const EYE_OFF: &str = "\u{e0bb}";
pub const SCAN_EYE: &str = "\u{e536}";
pub const PIN: &str = "\u{e259}";
pub const PIN_OFF: &str = "\u{e2b6}";
pub const BOOKMARK: &str = "\u{e060}";
pub const HEART: &str = "\u{e0f2}";
pub const STAR: &str = "\u{e176}";
pub const TAG: &str = "\u{e17f}";
pub const SPARKLES: &str = "\u{e412}";
pub const LOADER_2: &str = "\u{e10a}";

// ── 方向箭头与折叠 ──────────────────────────────────────────────────────────
pub const ARROW_LEFT: &str = "\u{e048}";
pub const ARROW_RIGHT: &str = "\u{e049}";
pub const ARROW_UP: &str = "\u{e04a}";
pub const ARROW_DOWN: &str = "\u{e042}";
pub const ARROW_DOWN_TO_LINE: &str = "\u{e455}";
pub const ARROW_UP_FROM_LINE: &str = "\u{e45a}";
pub const CHEVRON_UP: &str = "\u{e070}";
pub const CHEVRON_DOWN: &str = "\u{e06d}";
pub const CHEVRON_LEFT: &str = "\u{e06e}";
pub const CHEVRON_RIGHT: &str = "\u{e06f}";
pub const CHEVRONS_DOWN_UP: &str = "\u{e228}";
pub const ELLIPSIS: &str = "\u{e0b6}";
pub const ELLIPSIS_VERTICAL: &str = "\u{e0b7}";

// ── 文件、目录与资源树 ──────────────────────────────────────────────────────
pub const FOLDER: &str = "\u{e0d7}";
pub const FOLDER_OPEN: &str = "\u{e247}";
pub const FOLDER_PLUS: &str = "\u{e0d9}";
pub const FOLDER_TREE: &str = "\u{e33c}";
pub const FOLDER_ROOT: &str = "\u{e4c8}";
pub const FOLDER_SYNC: &str = "\u{e4c9}";
pub const FOLDER_SEARCH: &str = "\u{e339}";
pub const FOLDER_GIT_2: &str = "\u{e40a}";
pub const FILE_CODE: &str = "\u{e0c3}";
pub const FILE_TEXT: &str = "\u{e0cc}";
pub const FILE_PLUS: &str = "\u{e0c9}";
pub const FILE_DIFF: &str = "\u{e317}";
pub const FILE_SEARCH: &str = "\u{e0cb}";
pub const FILE_CHECK: &str = "\u{e0c1}";
pub const BRACES: &str = "\u{e36a}";
pub const CODE: &str = "\u{e093}";
pub const CODE_2: &str = "\u{e206}";
pub const LIST_TREE: &str = "\u{e408}";
pub const BOOK_OPEN: &str = "\u{e05f}";
pub const SCROLL_TEXT: &str = "\u{e45f}";

// ── Git、差异对比与历史 ─────────────────────────────────────────────────────
pub const GIT_BRANCH: &str = "\u{e0e2}";
pub const GIT_COMMIT_HORIZONTAL: &str = "\u{e0e3}";
pub const GIT_MERGE: &str = "\u{e0e4}";
pub const GIT_PULL_REQUEST: &str = "\u{e0e5}";
pub const GIT_COMPARE: &str = "\u{e359}";
pub const GIT_FORK: &str = "\u{e28d}";
pub const GIT_GRAPH: &str = "\u{e554}";
pub const DIFF: &str = "\u{e30c}";
pub const HISTORY: &str = "\u{e1f5}";
pub const CLOCK: &str = "\u{e087}";

// ── 构建、运行、调试与终端 ──────────────────────────────────────────────────
pub const PLAY: &str = "\u{e13c}";
pub const PAUSE: &str = "\u{e12e}";
pub const SQUARE: &str = "\u{e167}";
pub const STEP_FORWARD: &str = "\u{e3ea}";
pub const BUG: &str = "\u{e20c}";
pub const HAMMER: &str = "\u{e0ec}";
pub const TERMINAL: &str = "\u{e181}";
pub const ROCKET: &str = "\u{e286}";
pub const ZAP: &str = "\u{e1b4}";
pub const PLUG: &str = "\u{e37f}";
pub const CIRCLE_DOT: &str = "\u{e345}";

// ── 预览器、设备管理与布局面板 ──────────────────────────────────────────────
pub const SMARTPHONE: &str = "\u{e163}";
pub const SMARTPHONE_CHARGING: &str = "\u{e22e}";
pub const TABLET: &str = "\u{e17e}";
pub const MONITOR: &str = "\u{e11d}";
pub const LAPTOP: &str = "\u{e1cd}";
pub const WATCH: &str = "\u{e1ad}";
pub const TV: &str = "\u{e195}";
pub const PANEL_LEFT: &str = "\u{e12a}";
pub const PANEL_RIGHT: &str = "\u{e431}";
pub const PANEL_BOTTOM: &str = "\u{e42c}";
pub const COLUMNS_2: &str = "\u{e098}";
pub const ROWS_2: &str = "\u{e439}";
pub const LAYOUT_GRID: &str = "\u{e0ff}";
pub const LAYOUT_LIST: &str = "\u{e1d9}";
pub const LAYERS: &str = "\u{e529}";
pub const MAXIMIZE: &str = "\u{e112}";
pub const MAXIMIZE_2: &str = "\u{e113}";
pub const MINIMIZE: &str = "\u{e11a}";
pub const MINIMIZE_2: &str = "\u{e11b}";
pub const ZOOM_IN: &str = "\u{e1b6}";
pub const ZOOM_OUT: &str = "\u{e1b7}";

// ── 依赖包 (OHPM)、性能分析 (Profiler) 与系统状态 ───────────────────────────
pub const PACKAGE: &str = "\u{e129}";
pub const PACKAGE_PLUS: &str = "\u{e268}";
pub const PACKAGE_CHECK: &str = "\u{e266}";
pub const PACKAGE_SEARCH: &str = "\u{e269}";
pub const PACKAGE_X: &str = "\u{e26a}";
pub const PACKAGE_OPEN: &str = "\u{e2cc}";
pub const BLOCKS: &str = "\u{e4fa}";
pub const PUZZLE: &str = "\u{e29c}";
pub const ACTIVITY: &str = "\u{e038}";
pub const CPU: &str = "\u{e0a9}";
pub const FLAME: &str = "\u{e0d2}";
pub const GAUGE: &str = "\u{e1bf}";
pub const MEMORY_STICK: &str = "\u{e445}";
pub const HARD_DRIVE: &str = "\u{e0ed}";
pub const DATABASE: &str = "\u{e0ad}";
pub const SERVER: &str = "\u{e153}";
pub const GLOBE: &str = "\u{e0e8}";
pub const SHIELD_CHECK: &str = "\u{e1ff}";
pub const KEY_ROUND: &str = "\u{e4a3}";
pub const LOCK: &str = "\u{e10b}";
pub const UNLOCK: &str = "\u{e10c}";

// ── 告警与提示 ──────────────────────────────────────────────────────────────
pub const ALERT_TRIANGLE: &str = "\u{e193}";
pub const ALERT_CIRCLE: &str = "\u{e077}";
pub const X_CIRCLE: &str = "\u{e084}";
pub const BAN: &str = "\u{e051}";
pub const INFO: &str = "\u{e0f9}";
pub const HELP_CIRCLE: &str = "\u{e082}";
pub const LIGHTBULB: &str = "\u{e1c2}";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_icon_codepoints_match_lucide_css() {
        let css = include_str!("../../../assets/lucide.css");
        let pairs = [
            ("search", SEARCH),
            ("search-code", SEARCH_CODE),
            ("settings", SETTINGS),
            ("sliders-horizontal", SLIDERS_HORIZONTAL),
            ("wrench", WRENCH),
            ("plus", PLUS),
            ("x", X),
            ("check", CHECK),
            ("check-check", CHECK_CHECK),
            ("check-circle", CHECK_CIRCLE),
            ("copy", COPY),
            ("pencil", PENCIL),
            ("trash-2", TRASH_2),
            ("save", SAVE),
            ("save-all", SAVE_ALL),
            ("refresh-cw", REFRESH_CW),
            ("refresh-ccw", REFRESH_CCW),
            ("rotate-ccw", ROTATE_CCW),
            ("rotate-cw", ROTATE_CW),
            ("download", DOWNLOAD),
            ("upload", UPLOAD),
            ("external-link", EXTERNAL_LINK),
            ("link", LINK),
            ("filter", FILTER),
            ("list-filter", LIST_FILTER),
            ("locate-fixed", LOCATE_FIXED),
            ("eye", EYE),
            ("eye-off", EYE_OFF),
            ("scan-eye", SCAN_EYE),
            ("pin", PIN),
            ("pin-off", PIN_OFF),
            ("bookmark", BOOKMARK),
            ("heart", HEART),
            ("star", STAR),
            ("tag", TAG),
            ("sparkles", SPARKLES),
            ("loader-2", LOADER_2),
            ("arrow-left", ARROW_LEFT),
            ("arrow-right", ARROW_RIGHT),
            ("arrow-up", ARROW_UP),
            ("arrow-down", ARROW_DOWN),
            ("arrow-down-to-line", ARROW_DOWN_TO_LINE),
            ("arrow-up-from-line", ARROW_UP_FROM_LINE),
            ("chevron-up", CHEVRON_UP),
            ("chevron-down", CHEVRON_DOWN),
            ("chevron-left", CHEVRON_LEFT),
            ("chevron-right", CHEVRON_RIGHT),
            ("chevrons-down-up", CHEVRONS_DOWN_UP),
            ("ellipsis", ELLIPSIS),
            ("ellipsis-vertical", ELLIPSIS_VERTICAL),
            ("folder", FOLDER),
            ("folder-open", FOLDER_OPEN),
            ("folder-plus", FOLDER_PLUS),
            ("folder-tree", FOLDER_TREE),
            ("folder-root", FOLDER_ROOT),
            ("folder-sync", FOLDER_SYNC),
            ("folder-search", FOLDER_SEARCH),
            ("folder-git-2", FOLDER_GIT_2),
            ("file-code", FILE_CODE),
            ("file-text", FILE_TEXT),
            ("file-plus", FILE_PLUS),
            ("file-diff", FILE_DIFF),
            ("file-search", FILE_SEARCH),
            ("file-check", FILE_CHECK),
            ("braces", BRACES),
            ("code", CODE),
            ("code-2", CODE_2),
            ("list-tree", LIST_TREE),
            ("book-open", BOOK_OPEN),
            ("scroll-text", SCROLL_TEXT),
            ("git-branch", GIT_BRANCH),
            ("git-commit-horizontal", GIT_COMMIT_HORIZONTAL),
            ("git-merge", GIT_MERGE),
            ("git-pull-request", GIT_PULL_REQUEST),
            ("git-compare", GIT_COMPARE),
            ("git-fork", GIT_FORK),
            ("git-graph", GIT_GRAPH),
            ("diff", DIFF),
            ("history", HISTORY),
            ("clock", CLOCK),
            ("play", PLAY),
            ("pause", PAUSE),
            ("square", SQUARE),
            ("step-forward", STEP_FORWARD),
            ("bug", BUG),
            ("hammer", HAMMER),
            ("terminal", TERMINAL),
            ("rocket", ROCKET),
            ("zap", ZAP),
            ("plug", PLUG),
            ("circle-dot", CIRCLE_DOT),
            ("smartphone", SMARTPHONE),
            ("smartphone-charging", SMARTPHONE_CHARGING),
            ("tablet", TABLET),
            ("monitor", MONITOR),
            ("laptop", LAPTOP),
            ("watch", WATCH),
            ("tv", TV),
            ("panel-left", PANEL_LEFT),
            ("panel-right", PANEL_RIGHT),
            ("panel-bottom", PANEL_BOTTOM),
            ("columns-2", COLUMNS_2),
            ("rows-2", ROWS_2),
            ("layout-grid", LAYOUT_GRID),
            ("layout-list", LAYOUT_LIST),
            ("layers", LAYERS),
            ("maximize", MAXIMIZE),
            ("maximize-2", MAXIMIZE_2),
            ("minimize", MINIMIZE),
            ("minimize-2", MINIMIZE_2),
            ("zoom-in", ZOOM_IN),
            ("zoom-out", ZOOM_OUT),
            ("package", PACKAGE),
            ("package-plus", PACKAGE_PLUS),
            ("package-check", PACKAGE_CHECK),
            ("package-search", PACKAGE_SEARCH),
            ("package-x", PACKAGE_X),
            ("package-open", PACKAGE_OPEN),
            ("blocks", BLOCKS),
            ("puzzle", PUZZLE),
            ("activity", ACTIVITY),
            ("cpu", CPU),
            ("flame", FLAME),
            ("gauge", GAUGE),
            ("memory-stick", MEMORY_STICK),
            ("hard-drive", HARD_DRIVE),
            ("database", DATABASE),
            ("server", SERVER),
            ("globe", GLOBE),
            ("shield-check", SHIELD_CHECK),
            ("key-round", KEY_ROUND),
            ("lock", LOCK),
            ("unlock", UNLOCK),
            ("alert-triangle", ALERT_TRIANGLE),
            ("alert-circle", ALERT_CIRCLE),
            ("x-circle", X_CIRCLE),
            ("ban", BAN),
            ("info", INFO),
            ("help-circle", HELP_CIRCLE),
            ("lightbulb", LIGHTBULB),
        ];

        for (css_name, glyph) in pairs {
            let mut chars = glyph.chars();
            let ch = chars.next().expect("glyph should have one char");
            assert!(chars.next().is_none(), "glyph `{css_name}` should be 1 char");
            let hex = format!("{:04x}", ch as u32);
            let needle = format!(".icon-{css_name}::before {{ content: \"\\{hex}\"; }}");
            assert!(
                css.contains(&needle),
                "expected `{needle}` in assets/lucide.css"
            );
        }
    }
}
