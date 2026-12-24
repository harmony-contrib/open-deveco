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

use super::{EditorColors, TokenSpans};

struct Preview {
    generation: u64,
    language: &'static str,
    source: String,
    spans: EditorColors,
    tokens: TokenSpans,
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
        spans: EditorColors,
        tokens: TokenSpans,
    ) {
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
                tokens,
            });
            inbox.previews.truncate(4);
            inbox.dirty = true;
            inbox.waiter.take()
        };
        if let Some(waker) = wake {
            waker.wake();
        }
    }

    fn preview(
        generation: u64,
        language: &str,
        source: &str,
    ) -> Option<(EditorColors, TokenSpans)> {
        let bus = crate::projects::local::<Self>().get();
        let inbox = bus.0.lock().unwrap_or_else(|e| e.into_inner());
        inbox
            .previews
            .iter()
            .find(|p| p.generation == generation && p.language == language && p.source == source)
            .map(|p| (p.spans.clone(), p.tokens.clone()))
    }

    pub(super) fn ranges(generation: u64, language: &str, source: &str) -> EditorColors {
        Self::preview(generation, language, source)
            .map(|(spans, _)| spans)
            .unwrap_or_default()
    }

    pub(super) fn tokens(generation: u64, language: &str, source: &str) -> TokenSpans {
        Self::preview(generation, language, source)
            .map(|(_, tokens)| tokens)
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::Overlay;
    use crate::highlighter::positioned;
    use nsh_base::button;
    use nsh_base::editor::{EditorPosition, EditorRange};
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
                            let color = vec![(0..3, Hsla::parse_hex("#334455").unwrap().into())];
                            let kind = vec![(0..3, nsh_base::editor::EditorToken::Keyword)];
                            worker.publish(
                                22,
                                "demo",
                                "old".into(),
                                positioned::<crate::highlighter::SyntaxStyle>("old", &color).into(),
                                positioned::<nsh_base::editor::EditorToken>("old", &kind).into(),
                            );
                            worker.publish(
                                23,
                                "demo",
                                "let".into(),
                                positioned::<crate::highlighter::SyntaxStyle>("let", &color).into(),
                                positioned::<nsh_base::editor::EditorToken>("let", &kind).into(),
                            );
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
