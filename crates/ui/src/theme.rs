//! DevEco Studio 暗色语义主题 Token 配置（兼容 `nsh_base::theme_overrides`）。

use nsh_base::theme_overrides;
use nsh_core::prelude::*;

const DEVECO_THEME_JSON: &str = r##"{
  "cssVars": {
    "theme": {
      "radius": "4px"
    },
    "light": {
      "primary": "#2f65ca",
      "primary-foreground": "#ffffff"
    },
    "dark": {
      "background": "#2b2b2b",
      "foreground": "#bbbbbb",
      "card": "#3c3f41",
      "card-foreground": "#bbbbbb",
      "popover": "#3c3f41",
      "popover-foreground": "#bbbbbb",
      "primary": "#2f65ca",
      "primary-foreground": "#ffffff",
      "secondary": "#4c5052",
      "secondary-foreground": "#bbbbbb",
      "muted": "#313335",
      "muted-foreground": "#808080",
      "accent": "#4e5254",
      "accent-foreground": "#ffffff",
      "border": "#323232",
      "input": "#45494a",
      "ring": "#4a88ff",
      "sidebar": "#3c3f41",
      "sidebar-foreground": "#bbbbbb",
      "sidebar-primary": "#2f65ca",
      "sidebar-primary-foreground": "#ffffff",
      "sidebar-accent": "#4e5254",
      "sidebar-accent-foreground": "#ffffff",
      "sidebar-border": "#323232",
      "sidebar-ring": "#4a88ff"
    }
  }
}"##;

/// 在根组件初始化时应用 DevEco 风格主题 Token。
pub fn apply_ide_theme() {
    if let Ok(tokens) = theme_overrides(DEVECO_THEME_JSON) {
        set_tokens(tokens);
    }
}
