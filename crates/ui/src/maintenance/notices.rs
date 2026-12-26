use super::*;
use crate::{
    controls::primary_button,
    windows::{tool_window, window_title_bar},
};
use nsh_core::desktop::WindowKind;
use open_deveco_core::AppUpdateInfo;
use std::{collections::VecDeque, path::PathBuf};

#[derive(Clone, PartialEq)]
pub(super) enum Notice {
    Release(AppUpdateInfo),
    Crash(PathBuf),
    Memory(u64),
    Report,
    Feedback,
    Message(&'static str, String),
}
impl Notice {
    fn title(&self) -> &'static str {
        match self {
            Self::Release(_) => "maintenance.available",
            Self::Crash(_) => "maintenance.crash",
            Self::Memory(_) => "maintenance.pressure",
            Self::Report => "maintenance.issue",
            Self::Feedback => "maintenance.feedback",
            Self::Message(key, _) => key,
        }
    }
    fn text(&self) -> String {
        match self {
            Self::Release(info) => format!(
                "Open-DevEco {} → {}\n\n{}",
                env!("CARGO_PKG_VERSION"),
                info.version,
                info.notes
            ),
            Self::Crash(path) => format!(
                "{}\n\n{}",
                nsh_core::t!("maintenance.local"),
                path.display()
            ),
            Self::Memory(used) => format!("{used} MB\n\n{}", nsh_core::t!("maintenance.advice")),
            Self::Report | Self::Feedback => format!(
                "{}\n\nOpen-DevEco {} · {} {}",
                nsh_core::t!("maintenance.draft"),
                env!("CARGO_PKG_VERSION"),
                std::env::consts::OS,
                std::env::consts::ARCH
            ),
            Self::Message(_, msg) => msg.clone(),
        }
    }
}

#[derive(Clone, Default)]
struct Notices(VecDeque<Notice>);

fn queue() -> Signal<Notices> {
    projects::local()
}
fn current() -> Option<Notice> {
    queue().with(|q| q.0.front().cloned())
}
pub(super) fn show(notice: Notice) {
    queue().update(|q| {
        if !q.0.contains(&notice) {
            q.0.push_back(notice)
        }
    });
}
fn close() {
    queue().update(|q| {
        q.0.pop_front();
    });
}
pub(crate) fn report() {
    show(Notice::Report)
}

/// Open the prepared feedback page directly, ahead of any queued notices.
pub(crate) fn open_feedback() {
    queue().update(|q| {
        q.0.retain(|notice| !matches!(notice, Notice::Report | Notice::Feedback));
        q.0.push_front(Notice::Feedback);
    });
}

pub(crate) fn feedback_open() -> bool {
    matches!(current(), Some(Notice::Feedback))
}

fn issue_url() -> String {
    format!(
        "https://github.com/harmony-contrib/open-deveco/issues/new?title=%5BIDE%5D%20&body=Open-DevEco%20{}%20%7C%20{}%20{}%0A%0A%23%23%20Steps%20to%20reproduce%0A%0A%23%23%20Expected%20result%0A%0A%23%23%20Actual%20result%0A",
        env!("CARGO_PKG_VERSION"),
        std::env::consts::OS,
        std::env::consts::ARCH
    )
}

fn content() -> View {
    nsh_core::element::on_key_with(
        "escape",
        nsh_core::element::KeyOptions {
            when: nsh_core::keymap::When::Always,
            over_focused: nsh_core::keymap::OverFocused::Always,
            ..Default::default()
        },
        move |_| close(),
    );
    let window = nsh_core::element::desktop::current_window();
    let root = element_ref();
    effect(move || {
        if current().is_some() {
            let root = root;
            let window = window.clone();
            nsh_core::element::after_render(move || {
                window.focus();
                root.focus();
            });
        }
    });
    view()
        .test_id("maintenance.notice")
        .size_full()
        .flex_col()
        .focusable(true)
        .element_ref(&root)
        .bg(|| theme().sidebar)
        .text_color(|| theme().foreground)
        .child(window_title_bar(
            Lucide::Settings,
            || match current() {
                Some(Notice::Feedback) => tr("maintenance.feedback")(),
                _ => tr("maintenance.tools")(),
            },
            None,
        ))
        .child(
            view()
                .w_full()
                .min_h(px(0.))
                .flex_1()
                .flex_col()
                .p_4()
                .gap_3()
                .child(
                    text(|| {
                        current()
                            .map(|n| nsh_core::t!(n.title()))
                            .unwrap_or_default()
                    })
                    .font_weight(FontWeight::SEMIBOLD),
                )
                .child(
                    scroll().w_full().flex_1().min_h(px(0.)).child(
                        text(|| current().map(|n| n.text()).unwrap_or_default())
                            .w_full()
                            .text_size(px(13.)),
                    ),
                )
                .child(
                    row()
                        .justify_end()
                        .child(when(
                            || matches!(current(), Some(Notice::Release(_))),
                            || {
                                view()
                                    .flex_row()
                                    .gap_2()
                                    .child(secondary_button(tr("maintenance.ignore"), || {
                                        if let Some(Notice::Release(info)) = current() {
                                            store::quick_preference(|p| {
                                                p.maintenance.ignored_version =
                                                    Some(info.version.clone())
                                            });
                                            close();
                                        }
                                    }))
                                    .child(primary_button(tr("maintenance.download"), || {
                                        if let Some(Notice::Release(info)) = current() {
                                            drop(nsh_core::element::open_url(info.url));
                                            close();
                                        }
                                    }))
                            },
                        ))
                        .child(when(
                            || matches!(current(), Some(Notice::Crash(_))),
                            || {
                                view()
                                    .flex_row()
                                    .gap_2()
                                    .child(secondary_button(tr("maintenance.open"), || {
                                        if let Some(Notice::Crash(path)) = current() {
                                            drop(nsh_core::element::open_path(&path));
                                        }
                                    }))
                                    .child(secondary_button(tr("maintenance.issue"), || {
                                        queue().update(|q| {
                                            if let Some(n) = q.0.front_mut() {
                                                *n = Notice::Report;
                                            }
                                        });
                                    }))
                            },
                        ))
                        .child(when(
                            || matches!(current(), Some(Notice::Report | Notice::Feedback)),
                            || {
                                primary_button(tr("maintenance.github"), || {
                                    drop(nsh_core::element::open_url(issue_url()));
                                    close();
                                })
                            },
                        ))
                        .child(
                            secondary_button(
                                || match current() {
                                    Some(Notice::Feedback) => tr("maintenance.cancel")(),
                                    _ => tr("prefs.ok")(),
                                },
                                close,
                            )
                            .min_w(px(72.)),
                        ),
                ),
        )
}

pub(crate) fn is_open() -> bool {
    current().is_some()
}

pub(crate) fn notice_window() -> impl IntoElement {
    tool_window(
        "ide-maintenance",
        WindowKind::Dialog,
        (560., 320.),
        || match current() {
            Some(Notice::Feedback) => nsh_core::t!("maintenance.feedback"),
            _ => nsh_core::t!("maintenance.tools"),
        },
        || current().is_some(),
        |open| {
            if !open {
                // A native close destroys the surface. Reset its open signal
                // even when more notices were waiting behind the current one.
                queue().update(|q| q.0.clear());
            }
        },
        content,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn issue_template_has_no_dynamic_reports_logs_or_project_paths() {
        let url = issue_url();
        assert!(
            url.starts_with("https://github.com/harmony-contrib/open-deveco/issues/new?title=")
        );
        assert!(url.contains(env!("CARGO_PKG_VERSION")));
        assert!(!url.contains("panic.txt") && !url.contains("file:") && !url.contains("token"));
        let cwd = std::env::current_dir().unwrap_or_default();
        let cwd = cwd.to_string_lossy();
        if !cwd.is_empty() {
            assert!(!url.contains(cwd.as_ref()));
        }
    }

    use nsh_engine::{EngineConfig, Size};
    use nsh_testing::Headless;
    use std::time::Duration;

    #[component]
    fn NoticesHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        show(Notice::Release(AppUpdateInfo {
            version: "1.2.3".into(),
            notes: "Improved project import".into(),
            url: "https://example.invalid/release".into(),
        }));
        show(Notice::Crash("previous-panic.txt".into()));
        view()
            .size_full()
            .child(secondary_button("Request another notice", report))
            .child(notice_window())
    }

    #[test]
    fn release_and_crash_notices_share_a_window_and_keep_reports_local() -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<NoticesHarness>());
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.viewport = Size::new(px(1060.), px(720.));
        let mut ui = Headless::start(config).unwrap();
        ui.wait_for("text:/Improved project import/")?;
        ui.wait_for("Ignore This Version")?;
        ui.press("OK")?;
        ui.wait_for("Open Report")?;
        ui.press("Report a Problem…")?;
        ui.wait_for("Open Draft on GitHub")?;
        ui.press("OK")?;
        ui.wait_for_gone("Open Draft on GitHub", Duration::from_secs(1))
    }

    #[component]
    fn FeedbackHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        show(Notice::Release(AppUpdateInfo {
            version: "1.2.3".into(),
            notes: "Improved project import".into(),
            url: "https://example.invalid/release".into(),
        }));
        view()
            .size_full()
            .child(secondary_button("Open feedback", open_feedback))
            .child(notice_window())
    }

    #[test]
    fn feedback_opens_directly_ahead_of_queued_notices_and_cancels_back() -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<FeedbackHarness>());
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.viewport = Size::new(px(1060.), px(720.));
        let mut ui = Headless::start(config).unwrap();
        ui.wait_for("Ignore This Version")?;
        ui.press("Open feedback")?;
        ui.wait_for("Feedback")?;
        ui.wait_for("Open Draft on GitHub")?;
        ui.wait_for("text:/No logs, attachments or crash reports are added/")?;
        ui.press("Cancel")?;
        ui.wait_for_gone("Open Draft on GitHub", Duration::from_secs(1))?;
        ui.wait_for("Ignore This Version")?;
        ui.press_key("escape")?;
        ui.wait_for_gone("Ignore This Version", Duration::from_secs(1))
    }

    #[test]
    fn escape_closes_the_feedback_preparation_without_submitting() -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<FeedbackHarness>());
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.viewport = Size::new(px(1060.), px(720.));
        let mut ui = Headless::start(config).unwrap();
        ui.wait_for("Ignore This Version")?;
        ui.press("Ignore This Version")?;
        ui.wait_for_gone("Ignore This Version", Duration::from_secs(1))?;
        ui.press("Open feedback")?;
        ui.wait_for("Open Draft on GitHub")?;
        ui.press_key("escape")?;
        ui.wait_for_gone("Open Draft on GitHub", Duration::from_secs(1))
    }

    #[test]
    fn native_close_clears_the_queue_and_later_notices_open() -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<NoticesHarness>());
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.viewport = Size::new(px(1060.), px(720.));
        let mut ui = Headless::start(config).unwrap();
        ui.wait_for("Ignore This Version")?;
        ui.press_window_close("ide-maintenance")?;
        ui.wait_for_gone("Ignore This Version", Duration::from_secs(1))?;
        ui.press("Request another notice")?;
        ui.wait_for("Open Draft on GitHub")?;
        ui.press_key("escape")?;
        ui.wait_for_gone("Open Draft on GitHub", Duration::from_secs(1))
    }

    #[component]
    fn SettingsHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        store::open_preferences();
        view().size_full().child(crate::windows::settings_window())
    }

    #[test]
    fn system_settings_reveal_updates_and_search_restores_the_full_path() -> Result<(), String> {
        let _service_lock = crate::maintenance::SERVICE_TEST_LOCK
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<SettingsHarness>());
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.viewport = Size::new(px(1060.), px(720.));
        let mut ui = Headless::start(config).unwrap();
        ui.wait_for("id:settings.appearance")?;
        ui.press("id:settings.appearance")?;
        ui.press("id:maintenance.system")?;
        ui.wait_for("id:maintenance.memory-unavailable")?;
        ui.wait_for(
            "This host does not provide memory sampling, so status-bar memory monitoring and warning thresholds are unavailable.",
        )?;
        ui.press("id:maintenance.updates")?;
        ui.wait_for("Release Channel")?;
        ui.type_text("id:settings-search", "updates")?;
        ui.wait_for("Automatically check updates for")?;
        ui.clear("id:settings-search")?;
        ui.wait_for("id:maintenance.updates")?;
        ui.press("id:settings.logging")?;
        ui.wait_for("Recent Errors")?;
        ui.press("Cancel")?;
        ui.wait_for_gone("id:settings-search", Duration::from_secs(1))
    }
}
