//! A narrow vector vocabulary for plugin icons. Input is geometry only.
//! No XML, resource names, CSS, links or other plugin-controlled markup is interpreted.
use std::{fmt::Write, sync::OnceLock};

use nsh_core::element::ImageSrc;

/// Shared by all matching rows and tabs for the lifetime of a catalog.
#[derive(Debug)]
pub(crate) struct PathIcon {
    geometry: String,
    source: OnceLock<ImageSrc>,
}

impl PathIcon {
    pub(crate) fn parse(raw: &str) -> Option<Self> {
        Some(Self {
            geometry: normalize(raw)?,
            source: OnceLock::new(),
        })
    }

    fn svg(&self) -> String {
        format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" width="24" height="24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="{}"/></svg>"#,
            self.geometry
        )
    }

    pub(crate) fn source(&self) -> ImageSrc {
        self.source
            .get_or_init(|| ImageSrc::svg_markup(&self.svg()))
            .clone()
    }
}

/// Absolute SVG commands, repeated parameter groups and finite decimal
/// coordinates on a 24×24 grid. Re-emit parsed numbers, never the source string.
fn normalize(raw: &str) -> Option<String> {
    if raw.len() > 2048 || !raw.is_ascii() {
        return None;
    }
    let mut rest = raw.trim_ascii();
    if !rest.starts_with('M') {
        return None;
    }
    let mut geometry = String::new();
    let mut previous = None;
    let mut drawn = false;
    for _ in 0..128 {
        if rest.is_empty() {
            break;
        }
        let explicit = rest.as_bytes()[0].is_ascii_uppercase();
        let command = if explicit {
            let command = rest.as_bytes()[0];
            rest = &rest[1..];
            command
        } else {
            previous?
        };
        let count = match command {
            b'M' | b'L' => 2,
            b'H' | b'V' => 1,
            b'Q' => 4,
            b'C' => 6,
            b'Z' if drawn => 0,
            _ => return None,
        };
        geometry.push(command as char);
        for i in 0..count {
            let value = rest.trim_ascii_start();
            let value = if i > 0 || !explicit {
                if let Some(next) = value.strip_prefix(',') {
                    next.trim_ascii_start()
                } else if value.len() < rest.len() {
                    value
                } else {
                    return None;
                }
            } else {
                value
            };
            let end = value
                .bytes()
                .take_while(|b| b.is_ascii_digit() || *b == b'.')
                .count();
            let n = value[..end].parse::<f64>().ok()?;
            if !(0.0..=24.0).contains(&n) {
                return None;
            }
            write!(geometry, " {n}").ok()?;
            rest = &value[end..];
        }
        drawn |= count != 0 && command != b'M';
        previous = match command {
            b'M' => Some(b'L'),
            b'Z' => None,
            _ => Some(command),
        };
        // Keep whitespace if it separates two implicit coordinate groups.
        let trimmed = rest.trim_ascii_start();
        if trimmed.is_empty() || trimmed.as_bytes()[0].is_ascii_uppercase() {
            rest = trimmed;
        }
    }
    (rest.is_empty() && drawn).then_some(geometry)
}

#[cfg(test)]
mod tests {
    use super::*;
    use nsh_core::canvas::ViewPaint;

    #[test]
    fn geometry_is_cached_on_first_use_and_tracks_the_host_tint() {
        let icon =
            PathIcon::parse("M3,3 H18 Q21 3 21 6 V18 C21 20 20 21 18 21 L3 21Z M6 8 12 12 6 16")
                .unwrap();
        assert!(icon.source.get().is_none());
        let initial = icon.source();
        assert_eq!(icon.source.get(), Some(&initial));
        assert_eq!(initial, icon.source());
        let drawing = nsh_core::svg::drawing(&icon.svg()).expect("renderable host SVG");
        assert!(
            drawing
                .view_paints
                .iter()
                .any(|(_, paint)| matches!(paint, ViewPaint::StrokeCurrentColor))
        );
    }

    #[test]
    fn malformed_geometry_links_and_markup_are_never_accepted() {
        for input in [
            "",
            "M 0 0",
            "M0,0 L1",
            "M0 0 H25",
            "M1 1 L0 -1",
            "M1 1L2e3 3",
            "M1 1LNaN 2",
            "M0 0z",
            "M0 0H3 G5",
            "M3 3L4,5,,6,7",
            "M1 1L2 3Z4 5",
            "<svg><path/></svg>",
            "M0 0H2\"/><use href=\"x",
            "https://example.org/a.svg",
            "data:image/svg+xml,...",
            "../assets/icon.svg",
            "M0 0 L1 2 url(x)",
            "M3 3L4 5&#34;",
        ] {
            assert!(PathIcon::parse(input).is_none(), "{input:?}");
        }
        assert!(PathIcon::parse(&format!("M0 0{}", "H1".repeat(128))).is_none());
        assert!(PathIcon::parse(&format!("M0 0 H1{}", " ".repeat(2048))).is_none());
    }
}
