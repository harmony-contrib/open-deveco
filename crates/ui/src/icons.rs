//! Open-DevEco 品牌标识与 Lucide 矢量图标。

mod path;
mod semantic;
pub(crate) mod svg;
pub(crate) use semantic::*;

use nsh_core::element::ImageSrc;
pub(crate) use path::PathIcon;

/// Open-DevEco 品牌 SVG 矢量图标源码。
pub const APP_ICON_SVG: &str = include_str!("../../../assets/icon.svg");

/// 构建期生成的具名图标，如 `Lucide::Search`，支持静态值与响应式切换。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Lucide(&'static str);

include!(concat!(env!("OUT_DIR"), "/lucide.rs"));

nsh_core::static_reactive!(Lucide: Lucide);

impl Lucide {
    pub(crate) fn source(self) -> ImageSrc {
        self.0.into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nsh_core::canvas::ViewPaint;

    #[test]
    fn lucide_catalog_contains_renderable_theme_aware_svgs() {
        for &(name, icon) in CATALOG {
            let (mime, bytes) = nsh_core::image::decode_data_uri(icon.0).expect("SVG data URI");
            assert_eq!(mime, "image/svg+xml", "{name}");
            let source = std::str::from_utf8(&bytes).expect("UTF-8 SVG");
            let drawing =
                nsh_core::svg::drawing(source).unwrap_or_else(|err| panic!("{name}: {err:?}"));
            assert!(
                drawing.view_paints.iter().any(|(_, paint)| matches!(
                    paint,
                    ViewPaint::StrokeCurrentColor | ViewPaint::FillCurrentColor
                )),
                "{name} should inherit its tint"
            );
        }
    }
}
