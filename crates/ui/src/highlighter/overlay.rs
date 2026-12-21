//! Publish parser colors without parsing twice or calling NSH from a worker.
//! One mailbox per project window. The bounded snapshots are keyed by exact source,
//! language and generation, so a late result cannot decorate a newer edit.
use nsh_core::prelude::{cleanup, spawn};
use std::{
    collections::VecDeque,
    future::poll_fn,
    sync::{Arc, Mutex},
    task::{Poll, Waker},
};

use super::{ColoredRanges, EditorColors};
use nsh_base::editor::{EditorPosition, EditorRange};

struct Preview {
    generation: u64,
    language: &'static str,
    source: String,
    spans: EditorColors,
}

#[derive(Default)]
struct Inbox {
    generation: u64,
    previews: VecDeque<Preview>,
    waiter: Option<Waker>,
    dirty: bool,
}

#[derive(Clone, Default)]
pub(super) struct Overlay(Arc<Mutex<Inbox>>);

impl Overlay {
    pub(super) fn initialize() {
        let signal = crate::projects::local::<Self>();
        let bus = signal.get_untracked();
        let worker = bus.clone();
        cleanup(move || {
            let mut inbox = bus.0.lock().unwrap_or_else(|e| e.into_inner());
            inbox.waiter = None;
            inbox.previews.clear();
        });
        spawn(async move {
            loop {
                poll_fn(|cx| {
                    let mut inbox = worker.0.lock().unwrap_or_else(|e| e.into_inner());
                    if std::mem::take(&mut inbox.dirty) {
                        Poll::Ready(())
                    } else {
                        inbox.waiter = Some(cx.waker().clone());
                        Poll::Pending
                    }
                })
                .await;
                // Only the engine notifies subscribers. Work is coalesced
                // across views between ticks.
                signal.update(|_| {});
            }
        });
    }

    pub(super) fn bind(generation: u64) -> Self {
        let bus = crate::projects::local::<Self>().get_untracked();
        {
            let mut inbox = bus.0.lock().unwrap_or_else(|e| e.into_inner());
            if inbox.generation != generation {
                inbox.previews.clear();
                inbox.generation = generation;
            }
        }
        bus
    }

    pub(super) fn publish(
        &self,
        generation: u64,
        language: &'static str,
        source: String,
        spans: ColoredRanges,
    ) {
        if source.len() > 64 * 1024 {
            return;
        }
        // Captures are sorted and disjoint. Convert to NSH positions once
        // on the parser worker, before acquiring the shared mailbox lock.
        let mut cursor = 0;
        let mut position = EditorPosition::default();
        let spans = spans
            .into_iter()
            .map(|(range, tint)| {
                crate::editor::advance(&mut position, &source[cursor..range.start]);
                let start = position;
                crate::editor::advance(&mut position, &source[range.clone()]);
                cursor = range.end;
                (EditorRange::new(start, position), tint)
            })
            .collect();
        let wake = {
            let mut inbox = self.0.lock().unwrap_or_else(|e| e.into_inner());
            if inbox.generation != generation {
                return;
            }
            inbox.previews.push_front(Preview {
                generation,
                language,
                source,
                spans,
            });
            inbox.previews.truncate(4);
            inbox.dirty = true;
            inbox.waiter.take()
        };
        if let Some(waker) = wake {
            waker.wake();
        }
    }

    pub(super) fn ranges(generation: u64, language: &str, source: &str) -> EditorColors {
        let bus = crate::projects::local::<Self>().get();
        let inbox = bus.0.lock().unwrap_or_else(|e| e.into_inner());
        inbox
            .previews
            .iter()
            .find(|p| p.generation == generation && p.language == language && p.source == source)
            .map(|p| p.spans.clone())
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::{EditorPosition, EditorRange, Overlay};
    use nsh_base::button;
    use nsh_core::prelude::*;
    use nsh_testing::Headless;

    #[component]
    fn ColorPreview() -> impl IntoElement {
        Overlay::initialize();
        let bus = Overlay::bind(23);
        view()
            .flex_col()
            .child(
                button()
                    .on_press(move || {
                        let worker = bus.clone();
                        std::thread::spawn(move || {
                            let tokens = vec![(0..3, Hsla::parse_hex("#334455").unwrap().into())];
                            worker.publish(22, "demo", "old".into(), tokens.clone());
                            worker.publish(23, "demo", "let".into(), tokens);
                        });
                    })
                    .child(text("Highlight")),
            )
            .child(text(|| {
                assert!(Overlay::ranges(22, "demo", "old").is_empty());
                assert!(Overlay::ranges(23, "demo", "123").is_empty());
                assert!(Overlay::ranges(23, "other", "let").is_empty());
                if Overlay::ranges(23, "demo", "let").as_ref()
                    == [(
                        EditorRange::new(EditorPosition::default(), EditorPosition::new(0, 3)),
                        Hsla::parse_hex("#334455").unwrap().into(),
                    )]
                {
                    "Current colors"
                } else {
                    "Awaiting colors"
                }
            }))
    }

    #[test]
    fn worker_wakes_theme_subscribers_only_for_exact_captures() -> Result<(), String> {
        let mut ui = Headless::start(nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
            ColorPreview,
        >()))
        .expect("theme overlay");
        ui.wait_for("Awaiting colors")?;
        ui.press("Highlight")?;
        ui.wait_for("Current colors")
    }
}
