//! Publish parser colors without parsing twice or calling NSH from a worker.
//! One mailbox per engine. The bounded snapshots are keyed by exact source,
//! language and generation, so a late result cannot decorate a newer edit.
use nsh_core::prelude::{cleanup, spawn};
use std::{
    collections::VecDeque,
    future::poll_fn,
    sync::{Arc, Mutex},
    task::{Poll, Waker},
};

use super::ColoredRanges;

struct Preview {
    generation: u64,
    language: &'static str,
    source: String,
    spans: ColoredRanges,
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

    pub(super) fn ranges(generation: u64, language: &str, source: &str) -> ColoredRanges {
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
    use super::Overlay;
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
                            let tokens = vec![(0..3, 0x334455)];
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
                if Overlay::ranges(23, "demo", "let") == vec![(0..3, 0x334455)] {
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
