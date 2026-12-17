//! DevEco Studio 明暗语义主题 Token 配置（兼容 `nsh_base::theme_overrides`）。

use nsh_base::theme_overrides;
use nsh_core::prelude::*;

pub(crate) const DEVECO_THEME_JSON: &str = r##"{
  "cssVars": {
    "theme": {
      "radius": "6px"
    },
    "light": {
      "background": "#ffffff",
      "foreground": "#202837",
      "card": "#f8f9fc",
      "card-foreground": "#202837",
      "popover": "#ffffff",
      "popover-foreground": "#202837",
      "primary": "#275ecc",
      "primary-foreground": "#ffffff",
      "secondary": "#ffffff",
      "secondary-foreground": "#2a3548",
      "muted": "#edf0f6",
      "muted-foreground": "#576479",
      "accent": "#e6ebf3",
      "accent-foreground": "#202837",
      "destructive": "#b4233a",
      "border": "#dce2eb",
      "input": "#bdc8d8",
      "ring": "#2862cf",
      "sidebar": "#f2f5fa",
      "sidebar-foreground": "#354057",
      "sidebar-primary": "#dce9ff",
      "sidebar-primary-foreground": "#194da9",
      "sidebar-accent": "#e6ebf3",
      "sidebar-accent-foreground": "#202837",
      "sidebar-border": "#dce2eb",
      "sidebar-ring": "#2862cf"
    },
    "dark": {
      "background": "#191c23",
      "foreground": "#e5eaf3",
      "card": "#20242d",
      "card-foreground": "#e5eaf3",
      "popover": "#262b36",
      "popover-foreground": "#e5eaf3",
      "primary": "#3064d4",
      "primary-foreground": "#ffffff",
      "secondary": "#303746",
      "secondary-foreground": "#e2e8f2",
      "muted": "#272c37",
      "muted-foreground": "#a4afc2",
      "accent": "#343c4b",
      "accent-foreground": "#f1f5fc",
      "destructive": "#ff8993",
      "border": "#343b49",
      "input": "#485367",
      "ring": "#80acff",
      "sidebar": "#232833",
      "sidebar-foreground": "#d1daea",
      "sidebar-primary": "#273f67",
      "sidebar-primary-foreground": "#afcfff",
      "sidebar-accent": "#343c4b",
      "sidebar-accent-foreground": "#f1f5fc",
      "sidebar-border": "#343b49",
      "sidebar-ring": "#80acff"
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
