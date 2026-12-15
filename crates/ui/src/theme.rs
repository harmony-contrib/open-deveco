//! DevEco Studio 暗色语义主题 Token 配置（兼容 `nsh_base::theme_overrides`）。

use nsh_base::theme_overrides;
use nsh_core::prelude::*;

const DEVECO_THEME_JSON: &str = r##"{
  "cssVars": {
    "theme": {
      "radius": "6px"
    },
    "light": {
      "primary": "#2f65ca",
      "primary-foreground": "#ffffff"
    },
    "dark": {
      "background": "#2b2d30",
      "foreground": "#dfe1e5",
      "card": "#323438",
      "card-foreground": "#dfe1e5",
      "popover": "#323438",
      "popover-foreground": "#dfe1e5",
      "primary": "#2f65ca",
      "primary-foreground": "#ffffff",
      "secondary": "#3c3f41",
      "secondary-foreground": "#dfe1e5",
      "muted": "#36383c",
      "muted-foreground": "#8c919b",
      "accent": "#3d424b",
      "accent-foreground": "#ffffff",
      "border": "#43454a",
      "input": "#43454a",
      "ring": "#4b82e5",
      "sidebar": "#313335",
      "sidebar-foreground": "#dfe1e5",
      "sidebar-primary": "#2f65ca",
      "sidebar-primary-foreground": "#ffffff",
      "sidebar-accent": "#3d424b",
      "sidebar-accent-foreground": "#ffffff",
      "sidebar-border": "#3c3f41",
      "sidebar-ring": "#4b82e5"
    }
  }
}"##;

/// 在根组件初始化时应用 DevEco 风格主题 Token。
pub fn apply_ide_theme() {
    if let Ok(tokens) = theme_overrides(DEVECO_THEME_JSON) {
        set_tokens(tokens);
    }
}
