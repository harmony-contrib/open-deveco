//! Code-view typography separated from the interface font size.
//!
//! NSH's global text scale implements the interface font size and reaches
//! every text node, code views included. Code views keep their own font size
//! and row height by dividing that multiplier out of the props they pass;
//! IDE zoom stays separate (a desktop host applies it as surface UI scale,
//! while an embedded host keeps it in the remaining global text scale), so
//! zooming the whole IDE still grows code views while changing UI text size
//! does not.
use crate::{i18n::tr, store};
use nsh_base::{DiffViewElement, EditorElement};
use nsh_core::{
    element::{Style, StyleRefinement},
    prelude::*,
};

/// Standard CSS/OpenType font weights offered by the Typography settings.
pub(crate) const STANDARD_FONT_WEIGHTS: [u16; 9] = [100, 200, 300, 400, 500, 600, 700, 800, 900];

const TWO_WEIGHTS: &[u16] = &[400, 700];
const SINGLE_WEIGHT: &[u16] = &[400];
const LIGHT_TO_BOLD: &[u16] = &[300, 400, 500, 600, 700];
const THIN_TO_BOLD: &[u16] = &[100, 200, 300, 400, 500, 600, 700];
const THIN_TO_EXTRA_BOLD: &[u16] = &[100, 200, 300, 400, 500, 600, 700, 800];
const EXTRA_LIGHT_TO_BOLD: &[u16] = &[200, 300, 400, 500, 600, 700];
const EXTRA_LIGHT_TO_BLACK: &[u16] = &[200, 300, 400, 500, 600, 700, 800, 900];

/// Fonts whose available weights are narrower than the standard range. Unknown
/// families keep all standard weights selectable; the NSH renderer chooses the
/// nearest available face when a family does not provide every weight.
const FONT_WEIGHT_SUPPORT: &[(&[&str], &[u16])] = &[
    (
        &[
            "andale mono",
            "apple color emoji",
            "apple braille",
            "lucida console",
            "noto color emoji",
            "symbol",
        ],
        SINGLE_WEIGHT,
    ),
    (
        &[
            "menlo",
            "consolas",
            "courier new",
            "courier",
            "monaco",
            "dejavu sans mono",
            "liberation mono",
            "ubuntu mono",
            "pt mono",
            "anonymous pro",
            "hack",
        ],
        TWO_WEIGHTS,
    ),
    (&["fira code", "fira mono"], LIGHT_TO_BOLD),
    (&["jetbrains mono"], THIN_TO_EXTRA_BOLD),
    (&["cascadia code", "cascadia mono"], EXTRA_LIGHT_TO_BOLD),
    (&["source code pro"], EXTRA_LIGHT_TO_BLACK),
    (&["roboto mono", "ibm plex mono"], THIN_TO_BOLD),
    (&["sf mono"], LIGHT_TO_BOLD),
];

/// Available weights for `family`, or all standard weights for an unknown
/// family. Generic families use the common regular/bold pair.
pub(crate) fn font_weight_support(family: &str) -> &'static [u16] {
    let family = family.split(',').next().unwrap_or_default().trim();
    if family.is_empty()
        || ["monospace", "sans-serif", "serif", "system-ui"]
            .iter()
            .any(|generic| family.eq_ignore_ascii_case(generic))
    {
        return TWO_WEIGHTS;
    }
    for (names, weights) in FONT_WEIGHT_SUPPORT {
        if names.iter().any(|name| family.eq_ignore_ascii_case(name)) {
            return weights;
        }
    }
    &STANDARD_FONT_WEIGHTS
}

pub(crate) fn weight_is_supported(family: &str, weight: u16) -> bool {
    font_weight_support(family).contains(&weight)
}

/// Snaps a weight to a standard OpenType step, preferring the lighter step on
/// ties.
pub(crate) fn standard_font_weight(weight: u16) -> u16 {
    let target = weight.clamp(100, 900);
    STANDARD_FONT_WEIGHTS
        .into_iter()
        .min_by_key(|w| (w.abs_diff(target), *w))
        .unwrap_or(400)
}

/// Resolves a requested weight to the nearest weight `family` supports.
pub(crate) fn resolve_font_weight(family: &str, requested: u16) -> u16 {
    let supported = font_weight_support(family);
    if supported.contains(&requested) {
        return requested;
    }
    let target = requested.clamp(100, 900);
    supported
        .iter()
        .copied()
        .min_by_key(|w| (w.abs_diff(target), *w))
        .unwrap_or(400)
}

pub(crate) fn font_weight_key(weight: u16) -> &'static str {
    match standard_font_weight(weight) {
        100 => "prefs.weight_thin",
        200 => "prefs.weight_extra_light",
        300 => "prefs.weight_light",
        400 => "prefs.weight_regular",
        500 => "prefs.weight_medium",
        600 => "prefs.weight_semi_bold",
        700 => "prefs.weight_bold",
        800 => "prefs.weight_extra_bold",
        _ => "prefs.weight_black",
    }
}

pub(crate) fn font_weight_label(weight: u16) -> SharedString {
    let standard = standard_font_weight(weight);
    if standard == weight {
        format!("{} ({weight})", tr(font_weight_key(standard))()).into()
    } else {
        weight.to_string().into()
    }
}

pub(crate) fn main_font_weight() -> FontWeight {
    FontWeight(store::editor_pref(|p| {
        resolve_font_weight(&p.editor_font, p.font_weight)
    }))
}

pub(crate) fn bold_font_weight() -> FontWeight {
    FontWeight(store::editor_pref(|p| {
        resolve_font_weight(&p.editor_font, p.bold_font_weight)
    }))
}

/// Extra identical decorations needed to make NSH rebuild row spans when the
/// configured bold weight changes (row content equality does not include
/// decoration styles). The default weight needs no extra copies.
pub(crate) fn weight_refresh_repeats(weight: FontWeight) -> usize {
    if weight.0 == 700 {
        0
    } else {
        usize::from(weight.0 / 100).max(1)
    }
}

/// Captured main and bold font weights for asynchronous computed closures.
pub(crate) fn editor_typography() -> Memo<(FontWeight, FontWeight)> {
    let preferences = store::editor_typography_signal();
    computed(move || {
        let (family, main, bold) = preferences.get();
        (
            FontWeight(resolve_font_weight(&family, main)),
            FontWeight(resolve_font_weight(&family, bold)),
        )
    })
}

/// Fixed-size code views (snippets, diffs, Markdown blocks and studio
/// previews) that follow the editor typography rather than UI text size.
pub(crate) trait CodeViewTypography: Sized {
    fn fixed_code_typography(self, font_size: f32, line_height: f32) -> Self;
}

impl CodeViewTypography for EditorElement {
    fn fixed_code_typography(self, font_size: f32, line_height: f32) -> Self {
        self.font_size(move || px(store::code_view_points(font_size)))
            .line_height(move || px(store::code_view_points(line_height)))
            .style_with(move |s| s.font_weight(main_font_weight()))
    }
}

impl CodeViewTypography for DiffViewElement {
    fn fixed_code_typography(self, font_size: f32, line_height: f32) -> Self {
        self.font_size(move || px(store::code_view_points(font_size)))
            .line_height(move || px(store::code_view_points(line_height)))
            .style_with(move |s| s.font_weight(main_font_weight()))
    }
}

/// Document panes whose typography comes from the editor Font preferences
/// and the per-file presentation zoom.
pub(crate) trait PaneEditorTypography: Sized {
    fn pane_typography(self, split: crate::store::GroupId) -> Self;
}

impl PaneEditorTypography for EditorElement {
    fn pane_typography(self, split: crate::store::GroupId) -> Self {
        self.font_size(move || px(store::pane_editor_font_size(split)))
            .line_height(move || px(store::pane_editor_line_height(split)))
            .style_with(move |s| s.font_weight(main_font_weight()))
    }
}

/// Inline style for an editor decoration's label at a logical editor point
/// size (for example inlay hints at 12pt). Computed inside a reactive
/// decorations pass so an interface font-size change rebuilds it.
pub(crate) fn code_label_style(points: f32) -> Style {
    StyleRefinement::default()
        .text_size(px(store::code_view_points(points)))
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn supports_known_weight_ranges_and_generic_fallback() {
        assert_eq!(font_weight_support(""), TWO_WEIGHTS);
        assert_eq!(font_weight_support(" JetBrains Mono "), THIN_TO_EXTRA_BOLD);
        assert_eq!(font_weight_support("Menlo"), TWO_WEIGHTS);
        assert_eq!(font_weight_support("Andale Mono"), SINGLE_WEIGHT);
        assert_eq!(font_weight_support("Unknown Font"), &STANDARD_FONT_WEIGHTS);
        assert!(weight_is_supported("JetBrains Mono", 300));
        assert!(!weight_is_supported("Menlo", 300));
        assert!(!weight_is_supported("Andale Mono", 700));
    }

    #[test]
    fn resolves_unavailable_weights_to_nearest_supported_weight() {
        assert_eq!(resolve_font_weight("JetBrains Mono", 300), 300);
        assert_eq!(resolve_font_weight("Menlo", 300), 400);
        assert_eq!(resolve_font_weight("Menlo", 500), 400);
        assert_eq!(resolve_font_weight("Menlo", 600), 700);
        assert_eq!(resolve_font_weight("Menlo", 900), 700);
        assert_eq!(resolve_font_weight("Andale Mono", 700), 400);
        assert_eq!(resolve_font_weight("", 800), 700);
        assert_eq!(resolve_font_weight("Unknown Font", 450), 400);
    }

    #[test]
    fn weight_keys_cover_every_standard_step() {
        for weight in STANDARD_FONT_WEIGHTS {
            assert_eq!(standard_font_weight(weight), weight);
            assert!(!font_weight_key(weight).is_empty());
        }
        assert_eq!(standard_font_weight(450), 400);
        assert_eq!(font_weight_key(900), "prefs.weight_black");
    }
}
