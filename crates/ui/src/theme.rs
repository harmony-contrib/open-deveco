//! DevEco Studio 明暗语义主题 Token 配置（兼容 `nsh_base::theme_overrides`）。

use nsh_base::theme_overrides;
use nsh_core::prelude::*;

pub(crate) const DEVECO_THEME_JSON: &str = r##"{
  "cssVars": {
    "theme": {
      "radius": "6px"
    },
    "light": {
      "project-badge": "#798c46",
      "icon-code": "#007077",
      "icon-data": "#7744ab",
      "icon-success": "#127248",
      "icon-warning": "#8b5500",
      "background": "#ffffff",
      "foreground": "#353631",
      "card": "#f7f6f2",
      "card-foreground": "#353631",
      "popover": "#ffffff",
      "popover-foreground": "#353631",
      "primary": "#275ecc",
      "primary-foreground": "#ffffff",
      "secondary": "#ffffff",
      "secondary-foreground": "#2a3548",
      "muted": "#ecebe5",
      "muted-foreground": "#606371",
      "accent": "#e9e8e1",
      "accent-foreground": "#353631",
      "destructive": "#b4233a",
      "border": "#e3e2db",
      "input": "#bdc8d8",
      "ring": "#2862cf",
      "sidebar": "#f2f1eb",
      "sidebar-foreground": "#393a35",
      "sidebar-primary": "#e6e5dd",
      "sidebar-primary-foreground": "#33352f",
      "sidebar-accent": "#e9e8e1",
      "sidebar-accent-foreground": "#353631",
      "sidebar-border": "#e3e2db",
      "sidebar-ring": "#2862cf"
    },
    "dark": {
      "project-badge": "#687c3f",
      "icon-code": "#68cfdb",
      "icon-data": "#c6a5fc",
      "icon-success": "#68d6a4",
      "icon-warning": "#f9c46b",
      "background": "#1e1f22",
      "foreground": "#e5eaf3",
      "card": "#25262a",
      "card-foreground": "#e5eaf3",
      "popover": "#262b36",
      "popover-foreground": "#e5eaf3",
      "primary": "#3064d4",
      "primary-foreground": "#ffffff",
      "secondary": "#303746",
      "secondary-foreground": "#e2e8f2",
      "muted": "#303236",
      "muted-foreground": "#a4afc2",
      "accent": "#393b40",
      "accent-foreground": "#f1f5fc",
      "destructive": "#ff8993",
      "border": "#393b40",
      "input": "#485367",
      "ring": "#78a9ff",
      "sidebar": "#2b2d30",
      "sidebar-foreground": "#d1daea",
      "sidebar-primary": "#2e4366",
      "sidebar-primary-foreground": "#d2e4ff",
      "sidebar-accent": "#393b40",
      "sidebar-accent-foreground": "#f1f5fc",
      "sidebar-border": "#393b40",
      "sidebar-ring": "#78a9ff"
    }
  }
}"##;

pub(crate) const SUCCESS: AdaptiveColor = AdaptiveColor::rgb(0x127248, 0x68d6a4);
pub(crate) const WARNING: AdaptiveColor = AdaptiveColor::rgb(0x8b5500, 0xf9c46b);

/// 在根组件初始化时应用 DevEco 风格主题 Token。
pub fn apply_ide_theme() {
    set_tokens(theme_overrides(DEVECO_THEME_JSON).expect("invalid built-in IDE theme"));
}

pub(crate) fn active_plugin_theme(
    catalog: &open_deveco_core::plugin::Catalog,
) -> Option<&open_deveco_core::plugin::Theme> {
    let id = catalog.active_theme.as_ref()?;
    catalog.themes.iter().find(|theme| &theme.id == id)
}

pub(crate) fn apply_plugin_theme(catalog: &open_deveco_core::plugin::Catalog) {
    let Some(theme) = active_plugin_theme(catalog) else {
        return apply_ide_theme();
    };
    let json = serde_json::json!({
        "cssVars": {"light": theme.colors, "dark": theme.colors}
    });
    match theme_overrides(&json.to_string()) {
        Ok(overrides) => {
            let base = theme_overrides(DEVECO_THEME_JSON).expect("invalid built-in IDE theme");
            set_tokens(overrides.over(&base));
        }
        Err(err) => {
            log::warn!("Failed to apply theme {}: {err}", theme.id);
            apply_ide_theme();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icon_roles_stay_visible_on_selected_and_idle_rows() {
        let colors = theme_overrides(DEVECO_THEME_JSON).unwrap();
        for role in [
            "icon-code",
            "icon-data",
            "icon-warning",
            "icon-success",
            "ring",
            "muted-foreground",
        ] {
            let ink = colors.color(role).unwrap();
            for surface in ["background", "sidebar", "sidebar-primary"] {
                let bg = colors.color(surface).unwrap();
                assert!(
                    ink.light.contrast_ratio(bg.light) >= 3.,
                    "light {role} on {surface}"
                );
                assert!(
                    ink.dark.contrast_ratio(bg.dark) >= 3.,
                    "dark {role} on {surface}"
                );
            }
        }
    }

    #[test]
    fn text_and_selection_remain_readable_in_both_color_schemes() {
        let tokens = theme_overrides(DEVECO_THEME_JSON).unwrap();
        for (fg, bg) in [
            ("foreground", "background"),
            ("muted-foreground", "card"),
            ("muted-foreground", "sidebar"),
            ("muted-foreground", "muted"),
            ("primary-foreground", "primary"),
            ("secondary-foreground", "secondary"),
            ("popover-foreground", "popover"),
            ("sidebar-primary-foreground", "sidebar-primary"),
            ("destructive", "card"),
        ] {
            let text = tokens.color(fg).unwrap();
            let surface = tokens.color(bg).unwrap();
            assert!(
                text.light.contrast_ratio(surface.light) >= 4.5,
                "light {fg} on {bg}"
            );
            assert!(
                text.dark.contrast_ratio(surface.dark) >= 4.5,
                "dark {fg} on {bg}"
            );
        }
    }
}
