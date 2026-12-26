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

const ECHO_TOLERANCE: f32 = 1.0;
const MAX_PENDING_ECHOES: usize = 32;
const ECHO_TTL: std::time::Duration = std::time::Duration::from_millis(1500);
const DRIVE_HOLD: std::time::Duration = std::time::Duration::from_millis(120);

#[derive(Default)]
struct Positions {
    source: Axis,
    preview: Axis,
    anchors: Vec<Anchor>,
    line_height: f32,
    hold_source_until: Option<std::time::Instant>,
    drive_source_until: Option<std::time::Instant>,
    drive_preview_until: Option<std::time::Instant>,
    pending_source: std::collections::VecDeque<(f32, std::time::Instant)>,
    pending_preview: std::collections::VecDeque<(f32, std::time::Instant)>,
}

impl Positions {
    fn is_held(slot: &mut Option<std::time::Instant>, now: std::time::Instant) -> bool {
        match *slot {
            Some(until) if now < until => true,
            _ => {
                *slot = None;
                false
            }
        }
    }

    fn extend_hold(slot: &mut Option<std::time::Instant>, until: std::time::Instant) {
        *slot = Some(match *slot {
            Some(existing) if existing > until => existing,
            _ => until,
        });
    }

    fn axis_mut(&mut self, source: bool) -> &mut Axis {
        if source {
            &mut self.source
        } else {
            &mut self.preview
        }
    }

    fn pending_mut(
        &mut self,
        target_is_source: bool,
    ) -> &mut std::collections::VecDeque<(f32, std::time::Instant)> {
        if target_is_source {
            &mut self.pending_source
        } else {
            &mut self.pending_preview
        }
    }

    fn drive_until_mut(&mut self, target_is_source: bool) -> &mut Option<std::time::Instant> {
        if target_is_source {
            &mut self.drive_source_until
        } else {
            &mut self.drive_preview_until
        }
    }

    fn push_pending(&mut self, target_is_source: bool, y: f32, now: std::time::Instant) {
        let queue = self.pending_mut(target_is_source);
        while queue.len() >= MAX_PENDING_ECHOES {
            queue.pop_front();
        }
        queue.push_back((y, now));
    }

    fn consume_echo(&mut self, source: bool, y: f32, now: std::time::Instant) -> Option<bool> {
        let queue = self.pending_mut(source);
        while queue
            .front()
            .is_some_and(|(_, at)| now.saturating_duration_since(*at) > ECHO_TTL)
        {
            queue.pop_front();
        }
        let idx = queue
            .iter()
            .position(|(target, _)| (*target - y).abs() <= ECHO_TOLERANCE)?;
        queue.drain(..=idx);
        let has_newer = !queue.is_empty();
        if !has_newer {
            *self.drive_until_mut(source) = None;
        }
        Some(has_newer)
    }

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

    #[cfg(test)]
    fn moved(&mut self, source: bool, y: f32, limit: f32, linked: bool) -> Option<f32> {
        self.moved_at(source, y, limit, linked, std::time::Instant::now())
    }

    fn moved_at(
        &mut self,
        source: bool,
        y: f32,
        limit: f32,
        linked: bool,
        now: std::time::Instant,
    ) -> Option<f32> {
        if let Some(has_newer) = self.consume_echo(source, y, now) {
            let from = self.axis_mut(source);
            if has_newer {
                from.limit = limit;
            } else {
                *from = Axis { y, limit };
            }
            return None;
        }
        let keep_pending_y = !linked && !self.pending_mut(source).is_empty();
        let from = self.axis_mut(source);
        let changed = (from.y - y).abs() > 0.5 || (from.limit - limit).abs() > 0.5;
        if keep_pending_y {
            from.limit = limit;
        } else {
            *from = Axis { y, limit };
        }
        if !linked || !changed {
            return None;
        }
        self.pending_mut(source).clear();
        let ratio = self.destination(source)?;
        let target = if source {
            self.preview.follow(ratio)?
        } else {
            self.source.follow(ratio)?
        };
        self.push_pending(!source, target, now);
        Some(target)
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
        self.positions
            .with(|p| Positions::extend_hold(&mut p.hold_source_until, until));
    }

    pub(in crate::editor) fn source_scrolled(self, event: &EditorEvent) {
        if let EditorEvent::Scroll(offset, content, size) = event {
            let linked = self.mode.get_untracked() == PreviewMode::Split;
            let y = self.positions.with(|p| {
                let now = std::time::Instant::now();
                let held = Positions::is_held(&mut p.hold_source_until, now)
                    || Positions::is_held(&mut p.drive_source_until, now);
                let y = p.moved_at(
                    true,
                    offset.y.0,
                    content.height.0 - size.height.0,
                    linked && !held,
                    now,
                );
                if y.is_some() {
                    Positions::extend_hold(&mut p.drive_preview_until, now + DRIVE_HOLD);
                }
                y
            });
            if let Some(y) = y {
                self.preview.scroll_to(point(px(0.), px(y)), false);
            }
        }
    }

    pub(super) fn preview_resized(self, height: f32) {
        let linked = self.mode.get_untracked() == PreviewMode::Split;
        let y = self.positions.with(|p| {
            let now = std::time::Instant::now();
            p.preview.limit = height.max(0.);
            let held = Positions::is_held(&mut p.hold_source_until, now)
                || Positions::is_held(&mut p.drive_source_until, now);
            if !linked || held {
                return None;
            }
            let y = p.preview.follow(p.destination(true)?)?;
            p.push_pending(false, y, now);
            Positions::extend_hold(&mut p.drive_preview_until, now + DRIVE_HOLD);
            Some(y)
        });
        if let Some(y) = y {
            self.preview.scroll_to(point(px(0.), px(y)), false);
        }
    }

    pub(super) fn preview_scrolled(self, event: &nsh_core::element::ScrollEvent) {
        let linked = self.mode.get_untracked() == PreviewMode::Split;
        let y = self.positions.with(|p| {
            let now = std::time::Instant::now();
            let held = Positions::is_held(&mut p.drive_preview_until, now);
            let y = p.moved_at(
                false,
                event.offset.y.0,
                event.content_size.height.0 - event.size.height.0,
                linked && !held,
                now,
            );
            if y.is_some() {
                Positions::extend_hold(&mut p.drive_source_until, now + DRIVE_HOLD);
            }
            y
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

    #[test]
    fn multi_frame_preview_drag_ignores_lagged_source_echoes_then_allows_go_to_top() {
        let t0 = std::time::Instant::now();
        let mut p = Positions::default();
        assert_eq!(p.moved_at(true, 500., 1000., true, t0), None);
        assert_eq!(p.moved_at(false, 300., 600., true, t0), None);

        // Multi-frame preview drag up toward top pushes sequential source targets.
        let s1 = p.moved_at(false, 280., 600., true, t0).unwrap();
        let s2 = p.moved_at(false, 260., 600., true, t0).unwrap();
        let s3 = p.moved_at(false, 240., 600., true, t0).unwrap();
        Positions::extend_hold(&mut p.drive_source_until, t0 + DRIVE_HOLD);
        assert!(s1 > s2 && s2 > s3);

        // Simulate anchor hold expiry mid-drag: lagged source_scrolled echoes arrive
        // both during DRIVE_HOLD and after DRIVE_HOLD expires (e.g. slow CI frames).
        let lagged = t0 + DRIVE_HOLD + std::time::Duration::from_millis(50);
        // Frame 1 echo arrives out-of-sync with latest p.source.y (which is already at s3).
        assert_eq!(p.moved_at(true, s1, 1000., true, lagged), None);
        assert_eq!(p.preview.y, 240.);
        assert_eq!(p.source.y, s3);

        // Frame 2 coalesced away; clamped echo during DRIVE_HOLD also never bounces.
        assert_eq!(
            p.moved_at(
                true,
                s2 - 2.0,
                1000.,
                false,
                t0 + std::time::Duration::from_millis(10)
            ),
            None
        );
        assert_eq!(p.preview.y, 240.);
        assert_eq!(p.source.y, s3);

        // Final pending echo s3 drains pending_source and clears drive_source_until.
        assert_eq!(p.moved_at(true, s3, 1000., true, lagged), None);
        assert!(p.drive_source_until.is_none());
        assert_eq!(p.preview.y, 240.);

        // Subsequent genuine source scroll (e.g. "Go to top" -> 0.0) syncs preview immediately.
        assert_eq!(p.moved_at(true, 0., 1000., true, lagged), Some(0.));
        assert_eq!(p.preview.y, 0.);
    }

    #[test]
    fn multi_frame_source_drag_ignores_lagged_preview_echoes() {
        let t0 = std::time::Instant::now();
        let mut p = Positions::default();
        assert_eq!(p.moved_at(true, 0., 1000., true, t0), None);
        assert_eq!(p.moved_at(false, 0., 600., true, t0), None);

        let p1 = p.moved_at(true, 100., 1000., true, t0).unwrap();
        let p2 = p.moved_at(true, 200., 1000., true, t0).unwrap();
        let p3 = p.moved_at(true, 300., 1000., true, t0).unwrap();

        let later = t0 + std::time::Duration::from_millis(200);
        assert_eq!(p.moved_at(false, p1, 600., true, later), None);
        assert_eq!(p.source.y, 300.);
        assert_eq!(p.preview.y, p3);
        // Skipping p2 and acking p3 drains the queue without bouncing source backwards.
        assert_eq!(p.moved_at(false, p3 + 0.5, 600., true, later), None);
        assert_eq!(p.source.y, 300.);
        assert!(p2 < p3);
    }
}
