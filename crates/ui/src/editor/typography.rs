//! Code-view typography separated from the interface font size.
//!
//! NSH's global text scale implements the interface font size and reaches
//! every text node, code views included. Code views keep their own font size
//! and row height by dividing that multiplier out of the props they pass;
//! IDE zoom stays separate (a desktop host applies it as surface UI scale,
//! while an embedded host keeps it in the remaining global text scale), so
//! zooming the whole IDE still grows code views while changing UI text size
//! does not.
use crate::store;
use nsh_base::{DiffViewElement, EditorElement};
use nsh_core::{
    element::{Style, StyleRefinement},
    prelude::*,
};

/// Fixed-size code views (snippets, diffs, Markdown blocks and studio
/// previews) that follow the editor typography rather than UI text size.
pub(crate) trait CodeViewTypography: Sized {
    fn fixed_code_typography(self, font_size: f32, line_height: f32) -> Self;
}

impl CodeViewTypography for EditorElement {
    fn fixed_code_typography(self, font_size: f32, line_height: f32) -> Self {
        self.font_size(move || px(store::code_view_points(font_size)))
            .line_height(move || px(store::code_view_points(line_height)))
    }
}

impl CodeViewTypography for DiffViewElement {
    fn fixed_code_typography(self, font_size: f32, line_height: f32) -> Self {
        self.font_size(move || px(store::code_view_points(font_size)))
            .line_height(move || px(store::code_view_points(line_height)))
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
