//! Keyboard focus follows the visible order, including folded and filtered rows.
use std::collections::BTreeMap;
use std::ops::Bound::{Excluded, Unbounded};

use nsh_base::{ButtonElement, button, theme};
use nsh_core::element::{KeyOptions, after_render, on_key_with};
use nsh_core::prelude::*;
use nsh_core::{RevealOptions, ScrollAlignment};

type Entries = BTreeMap<usize, (usize, ElementRef)>;

#[derive(Clone, Copy)]
pub(crate) struct Rows(Stored<Entries>, ScrollAlignment);

impl Rows {
    pub fn new() -> Self {
        Self::with_alignment(ScrollAlignment::Start)
    }

    pub(crate) fn with_alignment(alignment: ScrollAlignment) -> Self {
        Self(stored(BTreeMap::new()), alignment)
    }

    fn go(self, index: usize, depth: usize, key: &str) {
        let target = self.0.with(|entries| {
            let mut before = entries.range(..index).rev();
            let mut after = entries.range((Excluded(index), Unbounded));
            match key {
                "home" => entries.first_key_value(),
                "end" => entries.last_key_value(),
                "up" => before.next(),
                "down" => after.next(),
                "left" => before.find(|(_, (d, _))| *d < depth),
                "right" => after.next().filter(|(_, (d, _))| *d > depth),
                _ => entries.get_key_value(&index),
            }
            .map(|(_, (_, anchor))| *anchor)
        });
        if let Some(target) = target {
            target.focus();
        }
    }

    pub(crate) fn restore_after_render(self, index: usize) {
        after_render(move || self.go(index, 0, "current"));
    }

    pub fn leaf(self, rank: impl Fn() -> usize + Copy + 'static, depth: usize) -> ButtonElement {
        self.node(rank, depth, element_ref(), || None, || {})
    }

    // Grouped search results rebuild their rows on disclosure. Keep focus
    // on the replacement header, whose rank is unaffected by its children.
    pub fn group(self, index: usize, open: bool, toggle: impl Fn() + 'static) -> ButtonElement {
        let toggle = stored(toggle);
        let press = move || {
            toggle.with(|toggle| toggle());
            self.restore_after_render(index);
        };
        self.node(move || index, 0, element_ref(), move || Some(open), press)
            .on_press(press)
    }

    pub fn node(
        self,
        rank: impl Fn() -> usize + Copy + 'static,
        depth: usize,
        anchor: ElementRef,
        expanded: impl Fn() -> Option<bool> + Copy + 'static,
        toggle: impl Fn() + 'static,
    ) -> ButtonElement {
        self.bind(rank, depth, anchor, expanded, toggle);
        button()
            .element_ref(&anchor)
            .expanded(expanded)
            .on_press_down(move || anchor.focus())
            .focus(|s| s.outline(px(1.)).outline_color(|| theme().ring))
    }

    // A row that needs the native PressEvent (e.g. double-click) can
    // share keyboard traversal without going through Button's unit event.
    pub fn bind(
        self,
        rank: impl Fn() -> usize + Copy + 'static,
        depth: usize,
        anchor: ElementRef,
        expanded: impl Fn() -> Option<bool> + Copy + 'static,
        toggle: impl Fn() + 'static,
    ) {
        let focused = signal(false);
        anchor.on_focus_in(move || {
            focused.set(true);
            anchor.reveal(RevealOptions::default().vertical(self.1));
        });
        anchor.on_focus_out(move || focused.set(false));
        effect(move || {
            let index = rank();
            self.0
                .with(|entries| entries.insert(index, (depth, anchor)));
            cleanup(move || {
                self.0.try_with(|entries| {
                    if entries.get(&index).is_some_and(|(_, a)| *a == anchor) {
                        entries.remove(&index);
                    }
                });
            });
        });
        let toggle = stored(toggle);
        effect(move || {
            if !focused.get() {
                return;
            }
            for key in ["home", "end", "up", "down", "left", "right"] {
                on_key_with(
                    key,
                    KeyOptions {
                        for_focus: true,
                        repeat: true,
                        ..Default::default()
                    },
                    move |_| {
                        if matches!(
                            (key, expanded()),
                            ("left", Some(true)) | ("right", Some(false))
                        ) {
                            toggle.with(|f| f());
                        } else {
                            self.go(rank(), depth, key);
                        }
                    },
                );
            }
        });
    }
}
