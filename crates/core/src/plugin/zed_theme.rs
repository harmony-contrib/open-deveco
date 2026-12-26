//! Zed Theme Family v0.2.0 parser, #RRGGBBAA premultiplied alpha compositor,
//! and semantic token normalization into Open-DevEco `Theme` descriptors.
use super::super::{Theme, ThemeAppearance, ThemeFontStyle, ThemePlayerColor, ThemeSyntaxStyle};
use serde_json::{Map, Value};
use std::collections::BTreeMap;

const DARK_BASE_BG: [u8; 4] = [0x1e, 0x1f, 0x22, 0xff];
const DARK_BASE_FG: [u8; 4] = [0xe5, 0xea, 0xf3, 0xff];
const LIGHT_BASE_BG: [u8; 4] = [0xff, 0xff, 0xff, 0xff];
const LIGHT_BASE_FG: [u8; 4] = [0x35, 0x36, 0x31, 0xff];

const ANSI_KEYS: [&str; 16] = [
    "terminal.ansi.black",
    "terminal.ansi.red",
    "terminal.ansi.green",
    "terminal.ansi.yellow",
    "terminal.ansi.blue",
    "terminal.ansi.magenta",
    "terminal.ansi.cyan",
    "terminal.ansi.white",
    "terminal.ansi.bright_black",
    "terminal.ansi.bright_red",
    "terminal.ansi.bright_green",
    "terminal.ansi.bright_yellow",
    "terminal.ansi.bright_blue",
    "terminal.ansi.bright_magenta",
    "terminal.ansi.bright_cyan",
    "terminal.ansi.bright_white",
];

/// Parse `#RGB`, `#RGBA`, `#RRGGBB`, or `#RRGGBBAA` into 8-bit RGBA bytes.
pub fn parse_hex_rgba(raw: &str) -> Option<[u8; 4]> {
    let hex = raw.trim().strip_prefix('#')?;
    if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let nibble = |b: u8| -> u8 {
        let v = match b {
            b'0'..=b'9' => b - b'0',
            b'a'..=b'f' => b - b'a' + 10,
            _ => b - b'A' + 10,
        };
        v * 17
    };
    let byte = |hi: u8, lo: u8| -> u8 {
        let hi_v = match hi {
            b'0'..=b'9' => hi - b'0',
            b'a'..=b'f' => hi - b'a' + 10,
            _ => hi - b'A' + 10,
        };
        let lo_v = match lo {
            b'0'..=b'9' => lo - b'0',
            b'a'..=b'f' => lo - b'a' + 10,
            _ => lo - b'A' + 10,
        };
        (hi_v << 4) | lo_v
    };
    let b = hex.as_bytes();
    match b.len() {
        3 => Some([nibble(b[0]), nibble(b[1]), nibble(b[2]), 255]),
        4 => Some([nibble(b[0]), nibble(b[1]), nibble(b[2]), nibble(b[3])]),
        6 => Some([byte(b[0], b[1]), byte(b[2], b[3]), byte(b[4], b[5]), 255]),
        8 => Some([
            byte(b[0], b[1]),
            byte(b[2], b[3]),
            byte(b[4], b[5]),
            byte(b[6], b[7]),
        ]),
        _ => None,
    }
}

/// Format RGBA bytes into lowercase `#rrggbb` (when opaque) or `#rrggbbaa`.
pub fn format_hex_rgba(rgba: [u8; 4]) -> String {
    let [r, g, b, a] = rgba;
    if a == 255 {
        format!("#{r:02x}{g:02x}{b:02x}")
    } else {
        format!("#{r:02x}{g:02x}{b:02x}{a:02x}")
    }
}

/// Normalize `#RGB`, `#RGBA`, `#RRGGBB`, or `#RRGGBBAA` hex color strings.
pub fn normalize_hex_color(raw: &str) -> Option<String> {
    parse_hex_rgba(raw).map(format_hex_rgba)
}

/// Porter-Duff Source-Over premultiplied alpha compositing of `fg` over `bg`.
pub fn composite_over(fg: [u8; 4], bg: [u8; 4]) -> [u8; 4] {
    if fg[3] == 255 {
        return fg;
    }
    if fg[3] == 0 {
        return bg;
    }
    let sa = f32::from(fg[3]) / 255.0;
    let ba = f32::from(bg[3]) / 255.0;
    let out_a = sa + ba * (1.0 - sa);
    if out_a <= 0.0 {
        return [0, 0, 0, 0];
    }
    let mix = |f: u8, b: u8| -> u8 {
        let premult = f32::from(f) * sa + f32::from(b) * ba * (1.0 - sa);
        (premult / out_a).round().clamp(0.0, 255.0) as u8
    };
    [
        mix(fg[0], bg[0]),
        mix(fg[1], bg[1]),
        mix(fg[2], bg[2]),
        (out_a * 255.0).round().clamp(0.0, 255.0) as u8,
    ]
}

fn srgb_luminance([r, g, b, _]: [u8; 4]) -> f32 {
    let lin = |c: u8| -> f32 {
        let v = f32::from(c) / 255.0;
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * lin(r) + 0.7152 * lin(g) + 0.0722 * lin(b)
}

fn contrast_ratio(a: [u8; 4], b: [u8; 4]) -> f32 {
    let la = srgb_luminance(a);
    let lb = srgb_luminance(b);
    let (hi, lo) = if la >= lb { (la, lb) } else { (lb, la) };
    (hi + 0.05) / (lo + 0.05)
}

fn best_contrast_ink(bg: [u8; 4], preferred: [u8; 4], root_bg: [u8; 4]) -> [u8; 4] {
    let candidates = [
        preferred,
        root_bg,
        [0xff, 0xff, 0xff, 0xff],
        [0x11, 0x11, 0x1b, 0xff],
    ];
    for candidate in candidates {
        if contrast_ratio(candidate, bg) >= 4.5 {
            return candidate;
        }
    }
    candidates
        .into_iter()
        .max_by(|a, b| contrast_ratio(*a, bg).total_cmp(&contrast_ratio(*b, bg)))
        .unwrap_or(preferred)
}

fn read_color_over(
    style: &Map<String, Value>,
    key: &str,
    bg: [u8; 4],
    path: &str,
) -> Result<Option<[u8; 4]>, String> {
    let Some(value) = style.get(key) else {
        return Ok(None);
    };
    if value.is_null() {
        return Ok(None);
    }
    let raw = value
        .as_str()
        .ok_or_else(|| format!("{path}: expected hex color string for `{key}`"))?;
    let parsed = parse_hex_rgba(raw)
        .ok_or_else(|| format!("{path}: invalid hex color `{raw}` for `{key}`"))?;
    Ok(Some(composite_over(parsed, bg)))
}

fn first_color(
    style: &Map<String, Value>,
    keys: &[&str],
    bg: [u8; 4],
    path: &str,
) -> Result<Option<[u8; 4]>, String> {
    for &key in keys {
        if let Some(color) = read_color_over(style, key, bg, path)? {
            return Ok(Some(color));
        }
    }
    Ok(None)
}

pub(super) fn parse_appearance(
    raw: Option<&str>,
    path: &str,
) -> Result<Option<ThemeAppearance>, String> {
    match raw.map(str::trim) {
        None | Some("") => Ok(None),
        Some("light") => Ok(Some(ThemeAppearance::Light)),
        Some("dark") => Ok(Some(ThemeAppearance::Dark)),
        Some(other) => Err(format!("{path}: unsupported theme appearance `{other}`")),
    }
}

fn parse_syntax_entry(
    tok: &str,
    spec: &Value,
    editor_bg: [u8; 4],
    path: &str,
) -> Result<Option<ThemeSyntaxStyle>, String> {
    if let Some(raw) = spec.as_str() {
        let parsed = parse_hex_rgba(raw)
            .ok_or_else(|| format!("{path}: invalid hex color `{raw}` for syntax `{tok}`"))?;
        let hex = format_hex_rgba(if parsed[3] == 255 {
            parsed
        } else {
            composite_over(parsed, editor_bg)
        });
        return Ok(Some(ThemeSyntaxStyle {
            color: Some(hex),
            ..Default::default()
        }));
    }
    let Some(obj) = spec.as_object() else {
        return Ok(None);
    };

    let background_color = match obj.get("background_color") {
        None | Some(Value::Null) => None,
        Some(v) => {
            let raw = v.as_str().ok_or_else(|| {
                format!("{path}: expected hex color string for `syntax.{tok}.background_color`")
            })?;
            let parsed = parse_hex_rgba(raw).ok_or_else(|| {
                format!("{path}: invalid hex color `{raw}` for `syntax.{tok}.background_color`")
            })?;
            Some(format_hex_rgba(composite_over(parsed, editor_bg)))
        }
    };

    let color = match obj.get("color") {
        None | Some(Value::Null) => None,
        Some(v) => {
            let raw = v.as_str().ok_or_else(|| {
                format!("{path}: expected hex color string for `syntax.{tok}.color`")
            })?;
            let parsed = parse_hex_rgba(raw).ok_or_else(|| {
                format!("{path}: invalid hex color `{raw}` for `syntax.{tok}.color`")
            })?;
            let backdrop = background_color
                .as_deref()
                .and_then(parse_hex_rgba)
                .unwrap_or(editor_bg);
            Some(format_hex_rgba(composite_over(parsed, backdrop)))
        }
    };

    let font_style = match obj.get("font_style") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => match s.trim().to_ascii_lowercase().as_str() {
            "normal" => Some(ThemeFontStyle::Normal),
            "italic" => Some(ThemeFontStyle::Italic),
            "oblique" => Some(ThemeFontStyle::Oblique),
            other => {
                return Err(format!(
                    "{path}: invalid font_style `{other}` for syntax `{tok}`"
                ));
            }
        },
        Some(_) => {
            return Err(format!(
                "{path}: expected string font_style for syntax `{tok}`"
            ));
        }
    };

    let font_weight = match obj.get("font_weight") {
        None | Some(Value::Null) => None,
        Some(Value::Number(num)) => {
            let w = num
                .as_u64()
                .ok_or_else(|| format!("{path}: invalid font_weight `{num}` for syntax `{tok}`"))?;
            Some((w.clamp(100, 900)) as u16)
        }
        Some(Value::String(s)) => Some(match s.trim().to_ascii_lowercase().as_str() {
            "thin" => 100,
            "extra_light" | "extralight" => 200,
            "light" => 300,
            "normal" | "regular" => 400,
            "medium" => 500,
            "semibold" | "semi_bold" => 600,
            "bold" => 700,
            "extrabold" | "extra_bold" => 800,
            "black" => 900,
            other => {
                return Err(format!(
                    "{path}: invalid font_weight `{other}` for syntax `{tok}`"
                ));
            }
        }),
        Some(_) => {
            return Err(format!("{path}: invalid font_weight for syntax `{tok}`"));
        }
    };

    if color.is_none()
        && background_color.is_none()
        && font_style.is_none()
        && font_weight.is_none()
    {
        return Ok(None);
    }

    Ok(Some(ThemeSyntaxStyle {
        color,
        background_color,
        font_style,
        font_weight,
    }))
}

/// Normalize a single Zed Theme Family v0.2.0 `style` object + `appearance`
/// into an Open-DevEco [`Theme`], compositing `#RRGGBBAA` alpha layers against
/// their owning parent surfaces.
pub fn normalize_zed_theme_entry(
    plugin_id: &str,
    id: String,
    name: String,
    appearance: Option<ThemeAppearance>,
    style: &Map<String, Value>,
    path: &str,
) -> Result<Theme, String> {
    // Reject obvious malformed color values while skipping metadata keys like
    // `"background.appearance": "opaque"`.
    for (k, v) in style {
        if let Some(s) = v.as_str()
            && s.trim_start().starts_with('#')
            && parse_hex_rgba(s).is_none()
        {
            return Err(format!("{path}: invalid hex color `{s}` for `{k}`"));
        }
    }

    let inferred = appearance.or_else(|| {
        style
            .get("background")
            .or_else(|| style.get("editor.background"))
            .and_then(Value::as_str)
            .and_then(parse_hex_rgba)
            .map(|rgba| {
                if srgb_luminance(rgba) >= 0.45 {
                    ThemeAppearance::Light
                } else {
                    ThemeAppearance::Dark
                }
            })
    });
    let is_light = inferred == Some(ThemeAppearance::Light);
    let base_bg = if is_light {
        LIGHT_BASE_BG
    } else {
        DARK_BASE_BG
    };
    let base_fg = if is_light {
        LIGHT_BASE_FG
    } else {
        DARK_BASE_FG
    };

    // 1. Hierarchical surfaces (root -> containers -> interactive elements).
    let root_bg = first_color(
        style,
        &[
            "background",
            "editor.background",
            "surface.background",
            "panel.background",
        ],
        base_bg,
        path,
    )?
    .unwrap_or(base_bg);
    let surface_bg =
        read_color_over(style, "surface.background", root_bg, path)?.unwrap_or(root_bg);
    let elevated_bg = read_color_over(style, "elevated_surface.background", surface_bg, path)?
        .unwrap_or(surface_bg);
    let panel_bg = read_color_over(style, "panel.background", root_bg, path)?.unwrap_or(surface_bg);
    let tab_bar_bg =
        read_color_over(style, "tab_bar.background", root_bg, path)?.unwrap_or(surface_bg);
    let toolbar_bg =
        read_color_over(style, "toolbar.background", root_bg, path)?.unwrap_or(surface_bg);
    let title_bar_bg =
        read_color_over(style, "title_bar.background", root_bg, path)?.unwrap_or(surface_bg);
    let status_bar_bg =
        read_color_over(style, "status_bar.background", root_bg, path)?.unwrap_or(surface_bg);
    let editor_bg = read_color_over(style, "editor.background", root_bg, path)?.unwrap_or(root_bg);
    let terminal_bg =
        read_color_over(style, "terminal.background", editor_bg, path)?.unwrap_or(editor_bg);

    let editor_gutter_bg =
        read_color_over(style, "editor.gutter.background", editor_bg, path)?.unwrap_or(editor_bg);
    let editor_active_line_bg = first_color(
        style,
        &[
            "editor.active_line.background",
            "editor.highlighted_line.background",
        ],
        editor_bg,
        path,
    )?;
    let tab_active_bg = read_color_over(style, "tab.active_background", tab_bar_bg, path)?;
    let tab_inactive_bg = read_color_over(style, "tab.inactive_background", tab_bar_bg, path)?;
    let element_bg =
        read_color_over(style, "element.background", surface_bg, path)?.unwrap_or(surface_bg);
    let element_hover_bg = read_color_over(style, "element.hover", element_bg, path)?;
    let element_active_bg = read_color_over(style, "element.active", element_bg, path)?;
    let element_selected_bg = read_color_over(style, "element.selected", element_bg, path)?;
    let ghost_bg =
        read_color_over(style, "ghost_element.background", panel_bg, path)?.unwrap_or(panel_bg);
    let ghost_hover_bg = read_color_over(style, "ghost_element.hover", ghost_bg, path)?;
    let ghost_selected_bg = read_color_over(style, "ghost_element.selected", ghost_bg, path)?;
    let scrollbar_track_bg = read_color_over(style, "scrollbar.track.background", editor_bg, path)?;

    // 2. Foregrounds & borders composited over owning container layers.
    let text_fg =
        first_color(style, &["text", "editor.foreground"], root_bg, path)?.unwrap_or(base_fg);
    let text_muted = first_color(
        style,
        &["text.muted", "text.placeholder", "editor.line_number"],
        root_bg,
        path,
    )?;
    let text_accent = read_color_over(style, "text.accent", surface_bg, path)?;
    let editor_fg =
        read_color_over(style, "editor.foreground", editor_bg, path)?.unwrap_or(text_fg);
    let editor_line_number =
        read_color_over(style, "editor.line_number", editor_gutter_bg, path)?.or(text_muted);
    let border = read_color_over(style, "border", surface_bg, path)?;
    let border_variant = read_color_over(style, "border.variant", surface_bg, path)?.or(border);
    let border_focused = read_color_over(style, "border.focused", surface_bg, path)?;
    let border_selected = read_color_over(style, "border.selected", surface_bg, path)?;
    let icon_color = read_color_over(style, "icon", surface_bg, path)?;
    let icon_accent = read_color_over(style, "icon.accent", surface_bg, path)?;
    let link_hover = read_color_over(style, "link_text.hover", root_bg, path)?;

    // 3. Semantic diagnostics & VCS states.
    let error_color = read_color_over(style, "error", root_bg, path)?;
    let warning_color = read_color_over(style, "warning", root_bg, path)?;
    let info_color = read_color_over(style, "info", root_bg, path)?;
    let success_color = read_color_over(style, "success", root_bg, path)?;
    let conflict_color = read_color_over(style, "conflict", root_bg, path)?;
    let created_color = read_color_over(style, "created", root_bg, path)?;
    let modified_color = read_color_over(style, "modified", root_bg, path)?;
    let deleted_color = read_color_over(style, "deleted", root_bg, path)?;

    // 4. Terminal ANSI 16 palette.
    let mut ansi = vec![String::new(); 16];
    let mut has_ansi = false;
    for (idx, ansi_key) in ANSI_KEYS.iter().enumerate() {
        if let Some(rgba) = read_color_over(style, ansi_key, terminal_bg, path)? {
            ansi[idx] = format_hex_rgba(rgba);
            has_ansi = true;
        }
    }
    if !has_ansi {
        ansi.clear();
    }
    let terminal_fg =
        read_color_over(style, "terminal.foreground", terminal_bg, path)?.unwrap_or(editor_fg);

    // 5. Players & Accents.
    let mut players = Vec::new();
    if let Some(items) = style.get("players").and_then(Value::as_array) {
        for (idx, entry) in items.iter().enumerate() {
            let Some(obj) = entry.as_object() else {
                continue;
            };
            let cursor = read_color_over(obj, "cursor", editor_bg, path)?.map(format_hex_rgba);
            let background =
                read_color_over(obj, "background", editor_bg, path)?.map(format_hex_rgba);
            let selection =
                read_color_over(obj, "selection", editor_bg, path)?.map(format_hex_rgba);
            let _ = idx;
            players.push(ThemePlayerColor {
                cursor,
                background,
                selection,
            });
        }
    }
    let first_player_cursor = players
        .first()
        .and_then(|p| p.cursor.as_deref())
        .and_then(parse_hex_rgba);
    let first_player_selection = players
        .first()
        .and_then(|p| p.selection.as_deref())
        .and_then(parse_hex_rgba);

    let mut accents = Vec::new();
    if let Some(items) = style.get("accents").and_then(Value::as_array) {
        for entry in items {
            if let Some(raw) = entry.as_str() {
                let parsed = parse_hex_rgba(raw)
                    .ok_or_else(|| format!("{path}: invalid accent hex color `{raw}`"))?;
                accents.push(format_hex_rgba(composite_over(parsed, root_bg)));
            }
        }
    }
    let first_accent = accents.first().and_then(|s| parse_hex_rgba(s));

    // 6. Syntax highlights & rich styles (color, background_color, font_style, font_weight).
    let mut syntax = BTreeMap::new();
    let mut syntax_styles = BTreeMap::new();
    if let Some(tokens) = style.get("syntax").and_then(Value::as_object) {
        for (tok, spec) in tokens {
            if let Some(parsed) = parse_syntax_entry(tok, spec, editor_bg, path)? {
                if let Some(hex) = &parsed.color {
                    syntax.insert(tok.clone(), hex.clone());
                }
                syntax_styles.insert(tok.clone(), parsed);
            }
        }
    }

    // 7. Map Zed tokens onto Open-DevEco `base.json` semantic token slots.
    let mut colors = BTreeMap::new();
    let mut put = |k: &str, rgba: Option<[u8; 4]>| {
        if let Some(v) = rgba {
            colors.insert(k.to_owned(), format_hex_rgba(v));
        }
    };

    let muted_surface = read_color_over(style, "tab_bar.background", root_bg, path)?
        .or_else(|| {
            read_color_over(style, "element.background", surface_bg, path)
                .ok()
                .flatten()
        })
        .or(Some(toolbar_bg))
        .filter(|c| {
            *c != root_bg
                || style.contains_key("tab_bar.background")
                || style.contains_key("toolbar.background")
        })
        .or(Some(status_bar_bg))
        .or(Some(title_bar_bg));
    let primary = text_accent
        .or(first_accent)
        .or(first_player_cursor)
        .or(border_focused)
        .or(icon_accent);
    let destructive = error_color
        .or(deleted_color)
        .or_else(|| ansi.get(1).and_then(|s| parse_hex_rgba(s)));
    let sidebar_primary = element_selected_bg
        .or(ghost_selected_bg)
        .or(first_player_selection)
        .or(element_active_bg)
        .or(tab_active_bg);
    let muted_fg = text_muted.or(editor_line_number);
    let ring = border_focused
        .or(border_selected)
        .or(text_accent)
        .or(first_accent);
    let ansi_green = ansi.get(2).and_then(|s| parse_hex_rgba(s));
    let ansi_yellow = ansi.get(3).and_then(|s| parse_hex_rgba(s));
    let ansi_blue = ansi.get(4).and_then(|s| parse_hex_rgba(s));
    let ansi_white = ansi.get(15).and_then(|s| parse_hex_rgba(s));
    let syntax_type = syntax.get("type").and_then(|s| parse_hex_rgba(s));

    put("background", Some(root_bg));
    put("foreground", Some(text_fg));
    put("card", Some(surface_bg));
    put("card-foreground", Some(text_fg));
    put("popover", Some(elevated_bg));
    put("popover-foreground", Some(text_fg));
    put("tooltip", Some(elevated_bg));
    put("tooltip-foreground", Some(text_fg));
    put("tooltip-muted", muted_fg);
    put("tooltip-border", border_variant);
    put("sidebar", Some(panel_bg));
    put("sidebar-foreground", Some(text_fg));
    put("sidebar-primary", sidebar_primary);
    if let Some(sp) = sidebar_primary {
        put(
            "sidebar-primary-foreground",
            Some(best_contrast_ink(sp, text_fg, root_bg)),
        );
    }
    put(
        "sidebar-accent",
        ghost_hover_bg.or(element_hover_bg).or(tab_inactive_bg),
    );
    put("sidebar-accent-foreground", Some(text_fg));
    put("sidebar-border", border_variant);
    put("sidebar-ring", ring);
    put("muted", muted_surface);
    put("muted-foreground", muted_fg);
    put(
        "accent",
        element_hover_bg
            .or(ghost_hover_bg)
            .or(tab_inactive_bg)
            .or(Some(element_bg)),
    );
    put("accent-foreground", Some(text_fg));
    put(
        "secondary",
        style
            .contains_key("element.background")
            .then_some(element_bg)
            .or(tab_inactive_bg)
            .or(Some(surface_bg)),
    );
    put("secondary-foreground", Some(text_fg));
    put("primary", primary);
    if let Some(p) = primary {
        put(
            "primary-foreground",
            Some(best_contrast_ink(p, root_bg, text_fg)),
        );
    }
    put("destructive", destructive);
    if let Some(d) = destructive {
        put(
            "destructive-foreground",
            Some(best_contrast_ink(d, root_bg, text_fg)),
        );
    }
    put("border", border);
    put("button-border", border.or(border_variant));
    put("input", border.or(border_variant));
    put("ring", ring);
    put(
        "link-foreground",
        link_hover.or(text_accent).or(info_color).or(first_accent),
    );
    put("error", error_color.or(destructive));
    put("accessible-error", error_color.or(destructive));
    put(
        "warning",
        warning_color
            .or(modified_color)
            .or(conflict_color)
            .or(ansi_yellow),
    );
    put("success", created_color.or(success_color).or(ansi_green));
    put(
        "accessible-success",
        info_color.or(created_color).or(text_accent),
    );
    put("diff-added", created_color.or(success_color).or(ansi_green));
    put("diff-removed", deleted_color.or(error_color));
    put("icon-code", icon_color.or(icon_accent).or(first_accent));
    put(
        "icon-data",
        syntax_type
            .or_else(|| accents.get(1).and_then(|s| parse_hex_rgba(s)))
            .or(icon_accent),
    );
    put(
        "icon-success",
        created_color.or(success_color).or(ansi_green),
    );
    put(
        "icon-warning",
        warning_color.or(modified_color).or(ansi_yellow),
    );
    put(
        "project-badge",
        first_accent
            .or(first_player_cursor)
            .or(created_color)
            .or(primary),
    );
    put("hilog-fatal", conflict_color.or(error_color));
    put("hilog-error", error_color.or(destructive));
    put("hilog-warn", warning_color.or(modified_color));
    put("hilog-info", info_color.or(text_accent).or(ansi_blue));
    put("hilog-debug", muted_fg);
    put("chart-hit", created_color.or(success_color));
    put("chart-low", warning_color);
    put("chart-high", error_color.or(destructive));
    put("chart-hover", info_color.or(text_accent));
    put("chart-ink", Some(root_bg));
    put("preview-surface", Some(surface_bg));
    put("preview-shell", Some(panel_bg));
    put("preview-frame", border.or(muted_fg));
    put("preview-focus", ring);
    put("preview-content", Some(text_fg));
    put("preview-muted", muted_fg);
    put("preview-divider", border_variant);
    put("preview-placeholder", Some(element_bg));
    put("preview-track", scrollbar_track_bg.or(muted_surface));
    put("preview-button", primary);
    if let Some(p) = primary {
        put(
            "preview-on-button",
            Some(best_contrast_ink(p, root_bg, text_fg)),
        );
    }

    // Editor & Terminal surface overrides (`THEME_SURFACE_ROLES`).
    put("editor-background", Some(editor_bg));
    put("editor-foreground", Some(editor_fg));
    put("editor-muted", editor_active_line_bg.or(muted_surface));
    put("editor-muted-foreground", editor_line_number);
    put(
        "editor-sidebar-primary",
        first_player_selection.or(sidebar_primary),
    );
    put("editor-sidebar-primary-foreground", Some(editor_fg));
    put("editor-ring", first_player_cursor.or(ring));

    put("terminal-background", Some(terminal_bg));
    put("terminal-foreground", Some(terminal_fg));
    put("terminal-muted", muted_surface);
    put("terminal-muted-foreground", muted_fg);
    put(
        "terminal-sidebar-primary",
        first_player_selection.or(sidebar_primary),
    );
    put("terminal-sidebar-primary-foreground", Some(terminal_fg));
    put("terminal-ring", first_player_cursor.or(ansi_white).or(ring));

    Ok(Theme {
        plugin_id: plugin_id.to_owned(),
        id,
        name,
        appearance: inferred,
        colors,
        syntax,
        syntax_styles,
        ansi,
        players,
        accents,
    })
}

/// Parse a Zed Theme Family v0.2.0 JSON document (`$schema`, `name`, `author`, `themes: [...]`).
pub fn parse_zed_theme_family<F>(
    plugin_id: &str,
    path: &str,
    root: &Map<String, Value>,
    mut allocate_id: F,
) -> Result<Vec<Theme>, String>
where
    F: FnMut(&str) -> String,
{
    let entries = root
        .get("themes")
        .and_then(Value::as_array)
        .ok_or_else(|| format!("{path}: expected `themes` array"))?;
    if entries.is_empty() {
        return Err(format!("{path}: theme family contains no themes"));
    }
    let family_name = root.get("name").and_then(Value::as_str).unwrap_or_default();
    let mut parsed = Vec::with_capacity(entries.len());
    for (idx, item) in entries.iter().enumerate() {
        let entry = item
            .as_object()
            .ok_or_else(|| format!("{path}: invalid theme entry at index {idx}"))?;
        let theme_name = entry
            .get("name")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| (!family_name.trim().is_empty()).then_some(family_name.trim()))
            .ok_or_else(|| format!("{path}: missing theme name at index {idx}"))?
            .to_owned();
        let appearance = parse_appearance(entry.get("appearance").and_then(Value::as_str), path)?;
        let id = allocate_id(&theme_name);
        let style = match entry.get("style") {
            None | Some(Value::Null) => {
                return Err(format!("{path}: missing `style` object at index {idx}"));
            }
            Some(v) => v
                .as_object()
                .ok_or_else(|| format!("{path}: expected `style` object at index {idx}"))?,
        };
        parsed.push(normalize_zed_theme_entry(
            plugin_id, id, theme_name, appearance, style, path,
        )?);
    }
    Ok(parsed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_rgba_and_premultiplied_alpha_composite_accurately() {
        assert_eq!(parse_hex_rgba("#abc"), Some([0xaa, 0xbb, 0xcc, 255]));
        assert_eq!(parse_hex_rgba("#1234"), Some([0x11, 0x22, 0x33, 0x44]));
        assert_eq!(parse_hex_rgba("#282c34ff"), Some([0x28, 0x2c, 0x34, 255]));
        assert_eq!(parse_hex_rgba("invalid"), None);
        assert_eq!(parse_hex_rgba("#12345"), None);

        // #3e445180 composited over #282c34 => #333843
        assert_eq!(
            format_hex_rgba(composite_over(
                [0x3e, 0x44, 0x51, 0x80],
                [0x28, 0x2c, 0x34, 255]
            )),
            "#333843"
        );
        // Zero alpha falls back cleanly to parent background
        assert_eq!(
            composite_over([0xff, 0x00, 0x00, 0], [0x18, 0x18, 0x25, 255]),
            [0x18, 0x18, 0x25, 255]
        );
        // Partial alpha over partial-alpha parent yields valid premultiplied RGBA
        let blended = composite_over([0xff, 0x00, 0x00, 0x80], [0x00, 0x00, 0xff, 0x80]);
        assert!(blended[3] > 0x80 && blended[3] < 255);
        assert!(blended[0] > blended[2]);
    }

    #[test]
    fn parses_zed_theme_family_with_semantic_tokens_ansi_players_and_font_styles() {
        let doc: Value = serde_json::from_str(
            r##"{
            "$schema": "https://zed.dev/schema/themes/v0.2.0.json",
            "name": "Catppuccin",
            "author": "Catppuccin Org",
            "themes": [
                {
                    "name": "Catppuccin Latte",
                    "appearance": "light",
                    "style": {
                        "background.appearance": "opaque",
                        "background": "#eff1f5",
                        "surface.background": "#e6e9ef",
                        "elevated_surface.background": "#ccd0da",
                        "panel.background": "#dce0e8",
                        "editor.background": "#eff1f5",
                        "editor.foreground": "#4c4f69",
                        "editor.active_line.background": "#4c4f6912",
                        "editor.line_number": "#8c8fa1",
                        "text": "#4c4f69",
                        "text.muted": "#6c6f85",
                        "text.accent": "#1e66f5",
                        "border": "#ccd0da",
                        "border.focused": "#1e66f5",
                        "element.background": "#ccd0da",
                        "element.hover": "#bcc0cc",
                        "element.selected": "#acb0be",
                        "error": "#d20f39",
                        "warning": "#df8e1d",
                        "created": "#40a02b",
                        "deleted": "#d20f39",
                        "modified": "#df8e1d",
                        "info": "#04a5e5",
                        "terminal.background": "#e6e9ef",
                        "terminal.foreground": "#4c4f69",
                        "terminal.ansi.black": "#5c5f77",
                        "terminal.ansi.red": "#d20f39",
                        "terminal.ansi.bright_white": "#bcc0cc",
                        "players": [
                            {
                                "cursor": "#dc8a78",
                                "background": "#dc8a78",
                                "selection": "#1e66f533"
                            }
                        ],
                        "accents": ["#1e66f5", "#8839ef"],
                        "syntax": {
                            "comment": { "color": "#8c8fa1", "font_style": "italic" },
                            "keyword": { "color": "#8839ef", "font_weight": 700 },
                            "emphasis": { "font_style": "italic" },
                            "markup.highlight": { "color": "#4c4f69", "background_color": "#df8e1d40" }
                        }
                    }
                }
            ]
        }"##,
        )
        .unwrap();

        let themes = parse_zed_theme_family(
            "catppuccin",
            "themes/catppuccin.json",
            doc.as_object().unwrap(),
            |n| format!("catppuccin.{}", n.to_ascii_lowercase().replace(' ', "-")),
        )
        .unwrap();
        assert_eq!(themes.len(), 1);
        let t = &themes[0];
        assert_eq!(t.appearance, Some(ThemeAppearance::Light));
        assert_eq!(t.colors["background"], "#eff1f5");
        assert_eq!(t.colors["card"], "#e6e9ef");
        assert_eq!(t.colors["popover"], "#ccd0da");
        assert_eq!(t.colors["sidebar"], "#dce0e8");
        assert_eq!(t.colors["terminal-background"], "#e6e9ef");
        assert_eq!(t.colors["diff-added"], "#40a02b");
        assert_eq!(t.colors["diff-removed"], "#d20f39");
        assert_ne!(t.colors["editor-muted"], "#eff1f5");
        assert_eq!(t.ansi.len(), 16);
        assert_eq!(t.ansi[0], "#5c5f77");
        assert_eq!(t.ansi[1], "#d20f39");
        assert_eq!(t.ansi[15], "#bcc0cc");
        assert_eq!(t.players.len(), 1);
        assert_eq!(t.accents, vec!["#1e66f5", "#8839ef"]);
        assert_eq!(t.syntax["comment"], "#8c8fa1");
        assert_eq!(
            t.syntax_styles["comment"].font_style,
            Some(ThemeFontStyle::Italic)
        );
        assert_eq!(t.syntax_styles["keyword"].font_weight, Some(700));
        assert_eq!(t.syntax_styles["emphasis"].color, None);
        assert_eq!(
            t.syntax_styles["emphasis"].font_style,
            Some(ThemeFontStyle::Italic)
        );
        assert!(
            t.syntax_styles["markup.highlight"]
                .background_color
                .is_some()
        );
    }
}
