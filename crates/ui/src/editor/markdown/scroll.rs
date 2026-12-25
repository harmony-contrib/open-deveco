//! Translate the two different scroll extents without feeding a programmatic
//! movement back into its origin. No editor polling or reactive scroll effect.
use super::PreviewMode;
use crate::plugins::EditorTarget;
use nsh_base::editor::EditorEvent;
use nsh_core::prelude::*;

#[derive(Clone, Copy, Default)]
struct Axis {
    y: f32,
    limit: f32,
}

impl Axis {
    fn fraction(self) -> Option<f32> {
        (self.limit > 0.).then(|| (self.y / self.limit).clamp(0., 1.))
    }

    fn follow(&mut self, ratio: f32) -> Option<f32> {
        let y = self.limit * ratio;
        if self.limit <= 0. || (self.y - y).abs() <= 0.5 {
            return None;
        }
        // Mark the destination before issuing the command. Its scroll event
        // acknowledges this position instead of moving the other pane.
        self.y = y;
        Some(y)
    }
}

// Images, fenced code, headings and blank source lines have very different
// heights. Interpolate between adjacent top-level Markdown blocks rather
// than assuming that a percentage of one pane represents the same text.
#[derive(Clone, Copy, Default)]
struct Anchor {
    line: f32,
    top: f32,
}

#[derive(Default)]
struct Positions {
    source: Axis,
    preview: Axis,
    anchors: Vec<Anchor>,
    line_height: f32,
    hold_source_until: Option<std::time::Instant>,
}

impl Positions {
    fn destination(&self, source: bool) -> Option<f32> {
        let (from, to) = if source {
            (self.source, self.preview)
        } else {
            (self.preview, self.source)
        };
        let ratio = from.fraction()?;
        if self.anchors.is_empty()
            || self.line_height <= 0.
            || to.limit <= 0.
            || ratio == 0.
            || ratio == 1.
        {
            return Some(ratio);
        }
        let coords = |anchor: &Anchor| {
            let y = anchor.line * self.line_height;
            if source {
                (y, anchor.top)
            } else {
                (anchor.top, y)
            }
        };
        let next = self.anchors.partition_point(|a| coords(a).0 <= from.y);
        let (x0, y0) = next
            .checked_sub(1)
            .map_or((0., 0.), |i| coords(&self.anchors[i]));
        let (x1, y1) = self
            .anchors
            .get(next)
            .map_or((from.limit, to.limit), coords);
        if x1 <= x0 || y1 < y0 {
            return Some(ratio);
        }
        Some(((y0 + (from.y - x0) * (y1 - y0) / (x1 - x0)) / to.limit).clamp(0., 1.))
    }

    fn source_held(&mut self) -> bool {
        match self.hold_source_until {
            Some(until) if std::time::Instant::now() < until => true,
            _ => {
                self.hold_source_until = None;
                false
            }
        }
    }

    fn moved(&mut self, source: bool, y: f32, limit: f32, linked: bool) -> Option<f32> {
        let from = if source {
            &mut self.source
        } else {
            &mut self.preview
        };
        let changed = (from.y - y).abs() > 0.5 || (from.limit - limit).abs() > 0.5;
        *from = Axis { y, limit };
        if !linked || !changed {
            return None;
        }
        let ratio = self.destination(source)?;
        if source {
            self.preview.follow(ratio)
        } else {
            self.source.follow(ratio)
        }
    }
}

#[derive(Clone, Copy)]
pub(in crate::editor) struct ScrollSync {
    target: EditorTarget,
    mode: Signal<PreviewMode>,
    positions: Stored<Positions>,
    pub(super) preview: ElementRef,
}

impl ScrollSync {
    pub(in crate::editor) fn new(
        split: impl Into<crate::store::GroupId>,
        mode: Signal<PreviewMode>,
    ) -> Self {
        let split = split.into();
        let positions = stored(Positions::default());
        let path = computed(move || crate::store::pane_path(split));
        effect(move || {
            path.with(|_| ());
            positions.replace(Positions::default());
        });
        effect(move || {
            let line_height = crate::store::pane_line_height(split);
            path.with(|_| ());
            positions.with(|p| p.line_height = line_height);
        });
        Self {
            target: EditorTarget::from_group(split),
            mode,
            positions,
            preview: element_ref(),
        }
    }

    pub(super) fn reset_blocks(self, count: usize) {
        self.positions
            .with(|p| p.anchors = vec![Anchor::default(); count]);
    }

    pub(super) fn block(self, index: usize, line: usize, top: f32) {
        self.positions.with(|p| {
            if let Some(anchor) = p.anchors.get_mut(index) {
                *anchor = Anchor {
                    line: line.saturating_sub(1) as f32,
                    top,
                };
            }
        });
    }

    pub(super) fn hold_anchor_scroll(self, duration: std::time::Duration) {
        let until = std::time::Instant::now() + duration;
        self.positions.with(|p| {
            p.hold_source_until = Some(match p.hold_source_until {
                Some(existing) if existing > until => existing,
                _ => until,
            });
        });
    }

    pub(in crate::editor) fn source_scrolled(self, event: &EditorEvent) {
        if let EditorEvent::Scroll(offset, content, size) = event {
            let linked = self.mode.get_untracked() == PreviewMode::Split;
            let y = self.positions.with(|p| {
                let held = p.source_held();
                p.moved(
                    true,
                    offset.y.0,
                    content.height.0 - size.height.0,
                    linked && !held,
                )
            });
            if let Some(y) = y {
                self.preview.scroll_to(point(px(0.), px(y)), false);
            }
        }
    }

    pub(super) fn preview_resized(self, height: f32) {
        let linked = self.mode.get_untracked() == PreviewMode::Split;
        let y = self.positions.with(|p| {
            p.preview.limit = height.max(0.);
            if linked && !p.source_held() {
                p.preview.follow(p.destination(true)?)
            } else {
                None
            }
        });
        if let Some(y) = y {
            self.preview.scroll_to(point(px(0.), px(y)), false);
        }
    }

    pub(super) fn preview_scrolled(self, event: &nsh_core::element::ScrollEvent) {
        let linked = self.mode.get_untracked() == PreviewMode::Split;
        let y = self.positions.with(|p| {
            p.moved(
                false,
                event.offset.y.0,
                event.content_size.height.0 - event.size.height.0,
                linked,
            )
        });
        if let Some(y) = y
            && let Some((_, api)) = self.target.api()
        {
            let mut offset = api.scroll_offset();
            offset.y = px(y);
            api.set_scroll_offset(offset);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn an_image_before_a_paragraph_changes_its_offset_in_both_directions() {
        let mut p = Positions {
            line_height: 20.,
            anchors: vec![
                Anchor { line: 0., top: 0. },
                Anchor {
                    line: 4.,
                    top: 320.,
                },
                Anchor {
                    line: 8.,
                    top: 360.,
                },
            ],
            ..Default::default()
        };
        p.moved(true, 0., 800., true);
        p.moved(false, 0., 640., true);
        assert_eq!(p.moved(true, 80., 800., true), Some(320.));
        assert_eq!(p.moved(false, 320., 640., true), None);
        assert!((p.moved(false, 340., 640., true).unwrap() - 120.).abs() < 0.01);
        assert_eq!(p.moved(true, 120., 800., true), None);
        assert_eq!(p.moved(false, 640., 640., true), Some(800.));
    }

    #[test]
    fn split_scroll_is_bidirectional_and_command_echoes_stop() {
        let mut p = Positions::default();
        assert_eq!(p.moved(true, 0., 1000., true), None);
        assert_eq!(p.moved(false, 0., 401., true), None);
        assert_eq!(p.moved(true, 500., 1000., true), Some(200.5));
        assert_eq!(p.moved(false, 201., 401., true), None);
        assert_eq!(p.moved(false, 401., 401., true), Some(1000.));
        assert_eq!(p.moved(true, 1000., 1000., true), None);
        assert_eq!(p.moved(false, 0., 0., true), None);
        assert_eq!(p.moved(true, 0., 1000., false), None);
        assert_eq!(p.moved(false, 120., 240., false), None);
        assert_eq!(p.source.y, 0.);
    }
}
