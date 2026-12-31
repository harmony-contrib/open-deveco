//! Project-local product information, also usable before opening a project.
use crate::{
    controls::{app_icon, hint_tooltip, primary_button, secondary_button},
    i18n::{tr, tr_string},
    modals::dialogs::{dialog_footer, dialog_surface},
    projects,
    windows::tool_window,
};
use nsh_base::{button, theme};
use nsh_core::{desktop::WindowKind, element::ClipboardWrite, prelude::*};

#[derive(Default, Clone)]
struct About(bool);

pub(crate) fn show_about() {
    projects::local::<About>().set(About(true));
}

pub(super) fn is_open() -> bool {
    projects::local::<About>().with(|state| state.0)
}

fn close() {
    projects::local::<About>().set(About(false));
}

fn product() -> String {
    format!("Open-DevEco {}", env!("CARGO_PKG_VERSION"))
}

fn details() -> String {
    let profile = if cfg!(debug_assertions) {
        nsh_core::t!("maintenance.development")
    } else {
        nsh_core::t!("maintenance.release")
    };
    format!(
        "{} · {profile}\n{} · {} ({})",
        nsh_core::t!("maintenance.build"),
        nsh_core::t!("maintenance.platform"),
        std::env::consts::OS,
        std::env::consts::ARCH,
    )
}

const AUTHORS: [(&str, &str); 2] = [
    ("Michael.Ding", "https://github.com/michael-eddy"),
    ("Richerfu", "https://github.com/richerfu"),
];

fn authors_text() -> String {
    format!(
        "{} · {}",
        nsh_core::t!("maintenance.authors"),
        AUTHORS
            .iter()
            .map(|(name, _)| *name)
            .collect::<Vec<_>>()
            .join(", "),
    )
}

fn license() -> String {
    format!(
        "{} · {}",
        nsh_core::t!("maintenance.license"),
        env!("CARGO_PKG_LICENSE")
    )
}

/// Product information copied by the About dialog and Welcome shortcuts.
/// Keeps local paths out so the summary can be pasted into issue reports.
fn clipboard_text() -> String {
    format!(
        "{}\n{}\n{}\n{}",
        product(),
        details(),
        authors_text(),
        license()
    )
}

/// One-step copy for Welcome brand header and its options menu, with notice
/// feedback on success or failure.
pub(crate) fn copy_about() {
    let result = set_clipboard_text(clipboard_text());
    // Menus unmount before the host answers the write; keep the feedback
    // task on the app owner so it is not cancelled with the menu item.
    crate::plugins::app_owner().run(move || {
        spawn(async move {
            if matches!(result.await, ClipboardWrite::Failed) {
                crate::store::notices::post(
                    crate::store::notices::Level::Error,
                    nsh_core::t!("maintenance.copy_failed"),
                    None,
                );
            } else {
                crate::store::notices::post(
                    crate::store::notices::Level::Success,
                    nsh_core::t!("maintenance.about_copied"),
                    None,
                );
            }
        });
    });
}

fn content() -> impl IntoElement {
    crate::modals::dismiss_on_escape(close);
    let copy = element_ref();
    let copying = signal(false);
    let failed = signal(false);
    nsh_core::element::after_render(move || copy.focus());
    dialog_surface(crate::icons::Lucide::Info, "maintenance.about")
        .child(
            scroll().flex_1().min_h(px(0.)).w_full().child(
                view()
                    .w_full()
                    .p_5()
                    .flex_row()
                    .gap_4()
                    .child(app_icon(60.))
                    .child(
                        view()
                            .flex_1()
                            .min_w(px(0.))
                            .flex_col()
                            .gap_3()
                            .child(
                                text(product())
                                    .text_size(px(20.))
                                    .font_weight(FontWeight::BOLD),
                            )
                            .child(text(details).text_size(px(13.)))
                            .child(
                                view()
                                    .flex_row()
                                    .flex_wrap()
                                    .items_center()
                                    .gap_1p5()
                                    .child(
                                        text(move || {
                                            format!("{} ·", nsh_core::t!("maintenance.authors"))
                                        })
                                        .text_size(px(13.)),
                                    )
                                    .children(AUTHORS.iter().enumerate().map(
                                        |(i, &(name, url))| {
                                            let label = if i + 1 < AUTHORS.len() {
                                                format!("{name},")
                                            } else {
                                                name.to_owned()
                                            };
                                            button()
                                                .test_id(&format!(
                                                    "about.author.{}",
                                                    name.to_ascii_lowercase()
                                                ))
                                                .cursor_pointer()
                                                .rounded(px(3.))
                                                .hover(|s| s.bg(|| theme().accent))
                                                .focus_visible(|s| {
                                                    s.outline(px(2.)).outline_color(|| theme().ring)
                                                })
                                                .on_press(move || {
                                                    drop(nsh_core::element::open_url(
                                                        url.to_owned(),
                                                    ));
                                                })
                                                .child(
                                                    text(label)
                                                        .text_size(px(13.))
                                                        .text_color(crate::theme::link),
                                                )
                                        },
                                    )),
                            )
                            .child(
                                view().flex_row().child(
                                    button()
                                        .test_id("about.license")
                                        .cursor_pointer()
                                        .rounded(px(3.))
                                        .hover(|s| s.bg(|| theme().accent))
                                        .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
                                        .on_press(|| {
                                            drop(nsh_core::element::open_url(
                                                "https://github.com/harmony-contrib/open-deveco/blob/main/LICENSE".to_owned(),
                                            ));
                                        })
                                        .child(text(license).text_size(px(13.)).text_color(crate::theme::link))
                                ),
                            )
                            .child(when(
                                move || failed.get(),
                                || {
                                    text(tr("maintenance.copy_failed"))
                                        .text_color(|| theme().destructive)
                                },
                            )),
                    ),
            ),
        )
        .child(
            dialog_footer()
                .flex_wrap()
                .child(secondary_button(tr("modals.close"), close))
                .child(
                    primary_button(tr("maintenance.copy_close"), move || {
                        let result = set_clipboard_text(clipboard_text());
                        copying.set(true);
                        spawn(async move {
                            if matches!(result.await, ClipboardWrite::Failed) {
                                failed.set(true);
                                copying.set(false);
                            } else {
                                close();
                            }
                        });
                    })
                    .test_id("about.copy")
                    .tooltip(hint_tooltip(tr("maintenance.copy_hint")))
                    .element_ref(&copy)
                    .disabled(move || copying.get()),
                ),
        )
}

pub(crate) fn about_window() -> impl IntoElement {
    tool_window(
        "ide-about",
        WindowKind::Dialog,
        (720., 340.),
        tr_string("maintenance.about"),
        is_open,
        |open| {
            if !open {
                close();
            }
        },
        content,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use nsh_engine::{EngineConfig, Size};
    use nsh_testing::Headless;

    #[component]
    fn Harness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        view()
            .size_full()
            .child(secondary_button("About", show_about))
            .child(about_window())
    }

    #[test]
    fn about_shows_build_platform_and_license_and_can_reopen() -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<Harness>());
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.viewport = Size::new(px(1160.), px(740.));
        let mut app = Headless::start(config).unwrap();
        for action in ["escape", "Close", "native", "id:about.copy"] {
            app.wait_for("About")?;
            app.press("About")?;
            app.wait_for("id:about.copy")?;
            app.wait_for(&product())?;
            app.wait_for("text:/Michael\\.Ding/")?;
            app.wait_for("text:/Richerfu/")?;
            app.wait_for("text:/GPL-3.0/")?;
            assert!(
                app.screen()
                    .texts()
                    .iter()
                    .any(|t| t.contains(std::env::consts::ARCH))
            );
            match action {
                "escape" => app.press_key(action)?,
                "native" => app.press_window_close("ide-about-8")?,
                _ => app.press(action)?,
            }
            app.wait_for_gone("id:about.copy", std::time::Duration::from_secs(1))?;
        }
        Ok(())
    }
}
