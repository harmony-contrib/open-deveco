//! Dockable UI Generation tool window. Uses the configured AI provider only
//! after explicit user confirmation and never uploads in the background.
use crate::editor::CodeViewTypography;
use crate::{
    controls::{button, icon_button, inline_input, primary_button, secondary_button, text_field},
    i18n::{tr, tr_string},
    icons::Lucide,
    plugins::EditorTarget,
    services::app_services,
    store::{self, BottomTab},
};
use base64::Engine as _;
use nsh_base::theme;
use nsh_core::{
    element::ImageSrc,
    file_dialog::{FileFilter, OpenDialog},
    prelude::*,
};
use open_deveco_core::ai::{AiContext, AiRequest, Task};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

const MAX_PNG: usize = 768 * 1024;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Target {
    #[default]
    Page,
    Component,
    Project,
}

impl Target {
    fn key(self) -> &'static str {
        match self {
            Self::Page => "ui_generation.page",
            Self::Component => "ui_generation.component",
            Self::Project => "ui_generation.project",
        }
    }
}

#[derive(Clone, Default)]
struct State {
    target: Target,
    description: String,
    image_name: String,
    image_base64: Option<String>,
    image_uri: Option<String>,
    pending: Option<Arc<AtomicBool>>,
    error: String,
    status: String,
    code: Option<String>,
    file_path: String,
}

fn state() -> Signal<State> {
    crate::projects::local::<State>()
}

#[allow(dead_code)]
pub(crate) fn reset() {
    state().set(State::default());
}

fn valid_mockup(bytes: &[u8]) -> bool {
    bytes.len() <= MAX_PNG && bytes.starts_with(b"\x89PNG\r\n\x1a\n")
}

fn ack(uri: SharedString) -> impl IntoElement {
    view()
        .w_full()
        .max_h(px(150.))
        .flex_row()
        .justify_center()
        .child(
            image(ImageSrc::from(uri))
                .max_w(relative(1.))
                .max_h(px(150.))
                .object_fit(ResizeMode::Contain),
        )
}

fn preview_code(value: String) -> impl IntoElement {
    nsh_base::editor()
        .classes(crate::theme::editor_classes())
        .w_full()
        .h(px(
            (value.lines().count() as f32 * 19. + 18.).clamp(60., 260.)
        ))
        .line_numbers(false)
        .language(Some("arkts".into()))
        .read_only(true)
        .value(Some(value.into()))
        .fixed_code_typography(12.5, 20.)
}

fn choose_mockup() {
    spawn(async move {
        let dialog = OpenDialog::files()
            .title(nsh_core::t!("ui_generation.choose_mockup"))
            .filter(FileFilter::new("PNG", ["png"]));
        match pick_paths(dialog).await {
            Ok(Some(paths)) => {
                if let Some(path) = paths.into_iter().next() {
                    load_mockup(&path);
                }
            }
            Ok(None) => {}
            Err(error) => state().update(|s| s.error = error),
        }
    });
}

fn load_mockup(path: &std::path::Path) {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) => {
            state().update(|s| {
                s.error = nsh_core::t!("ui_generation.unsupported_image");
                s.status = error.to_string();
            });
            return;
        }
    };
    if !valid_mockup(&bytes) {
        state().update(|s| {
            s.error = nsh_core::t!("ui_generation.unsupported_image");
            s.image_name.clear();
            s.image_base64 = None;
            s.image_uri = None;
        });
        return;
    }
    let encoded = base64::engine::general_purpose::STANDARD.encode(&bytes);
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let uri: SharedString = format!("data:image/png;base64,{encoded}").into();
    state().update(|s| {
        s.image_name = name;
        s.image_uri = Some(uri.to_string());
        s.image_base64 = Some(encoded);
        s.error.clear();
        s.status.clear();
    });
}

fn generate() {
    let snapshot = state().get_untracked();
    if snapshot.pending.is_some() {
        return;
    }
    if snapshot.description.trim().is_empty() && snapshot.image_base64.is_none() {
        state().update(|s| s.error = nsh_core::t!("ui_generation.empty"));
        return;
    }
    let Some(service) = app_services().ai else {
        state().update(|s| s.error = nsh_core::t!("ai.not_configured"));
        return;
    };
    let settings = service.settings();
    if !settings.enabled {
        state().update(|s| s.error = nsh_core::t!("ai.not_configured"));
        return;
    }
    let Ok(provider) = service.provider() else {
        state().update(|s| s.error = nsh_core::t!("ai.not_configured"));
        return;
    };
    let prompt = if snapshot.description.trim().is_empty() {
        nsh_core::t!("ui_generation.default_prompt")
    } else {
        snapshot.description.trim().to_owned()
    };
    let request = AiRequest {
        task: match snapshot.target {
            Target::Component => Task::Component,
            Target::Page | Target::Project => Task::UiGeneration,
        },
        prompt,
        context: AiContext {
            file_name: snapshot.image_name.clone(),
            screenshot: snapshot.image_base64.clone(),
            ..Default::default()
        },
        ..Default::default()
    };
    let cancel = Arc::new(AtomicBool::new(false));
    state().update(|s| {
        s.error.clear();
        s.status.clear();
        s.pending = Some(cancel.clone());
    });
    let worker = cancel.clone();
    crate::plugins::background_task(
        move |_| {
            let mut reply = String::new();
            provider
                .stream(&request, &worker, &mut |chunk| reply.push_str(chunk))
                .map(|()| reply)
                .map_err(|error| error.to_string())
        },
        move |result| {
            if cancel.load(Ordering::Acquire) {
                state().update(|s| s.pending = None);
                return;
            }
            let mut snippets = result.map(|reply| {
                crate::store::ai::parts(&reply)
                    .into_iter()
                    .filter_map(|part| match part {
                        crate::store::ai::Part::Code { value, .. } => Some(value.to_owned()),
                        crate::store::ai::Part::Text(_) => None,
                    })
                    .collect::<Vec<_>>()
            });
            state().update(|s| {
                s.pending = None;
                match snippets.as_mut() {
                    Ok(codes) if !codes.is_empty() => {
                        let code = codes.remove(0);
                        s.file_path = match s.target {
                            Target::Page => "entry/src/main/ets/pages/GeneratedPage.ets".into(),
                            Target::Component => {
                                "entry/src/main/ets/components/GeneratedComponent.ets".into()
                            }
                            Target::Project => "entry/src/main/ets/pages/GeneratedPage.ets".into(),
                        };
                        s.code = Some(code);
                        s.error.clear();
                    }
                    Ok(_) => s.error = nsh_core::t!("ai.expected_code"),
                    Err(error) => s.error = error.clone(),
                }
            });
        },
    );
}

fn stop() {
    state().update(|s| {
        if let Some(token) = s.pending.take() {
            token.store(true, Ordering::Release);
        }
    });
}

fn create_file() {
    let Some((path, code)) =
        state().with_untracked(|s| Some((s.file_path.trim().to_owned(), s.code.clone()?)))
    else {
        return;
    };
    if path.is_empty() {
        state().update(|s| s.error = nsh_core::t!("ui_generation.path_required"));
        return;
    }
    let root = store::current_project_root();
    match store::ai::edit::create(&root, &path, &code) {
        Ok(()) => state().update(|s| {
            s.error.clear();
            s.status = nsh_core::t!("ui_generation.created");
        }),
        Err(error) => state().update(|s| s.error = error),
    }
}

fn insert_cursor() {
    let Some(code) = state().with_untracked(|s| s.code.clone()) else {
        return;
    };
    store::ai::edit::insert(&code);
}

fn body() -> View {
    let configured = computed(store::ai::configured_ready);
    let pending = computed(|| state().with(|s| s.pending.is_some()));
    let mut content = view().w_full().min_w(px(0.)).flex_col().gap_2().p_3();
    content = content.child(when(
        move || !configured.get(),
        || {
            view()
                .w_full()
                .flex_col()
                .gap_2()
                .child(super::error_banner(|| tr("ui_generation.not_configured")()))
                .child(
                    secondary_button(tr("ui_generation.configure"), || {
                        store::select_settings_page(store::SettingsPage::Assistant)
                    })
                    .test_id("ui-generation-configure"),
                )
        },
    ));
    content = content
        .child(
            view()
                .flex_row()
                .flex_wrap()
                .gap_1()
                .items_center()
                .child(
                    text(tr("ui_generation.target"))
                        .text_size(px(12.))
                        .text_color(|| theme().muted_foreground),
                )
                .children(
                    [Target::Page, Target::Component, Target::Project].map(|target| {
                        let selected = move || state().with(|s| s.target == target);
                        button()
                            .test_id(target.key())
                            .selected(selected)
                            .style_when(selected, |s| s.bg(|| theme().accent))
                            .h(px(26.))
                            .px_2()
                            .rounded(px(4.))
                            .items_center()
                            .justify_center()
                            .on_press(move || state().update(|s| s.target = target))
                            .child(
                                text(tr(target.key()))
                                    .text_size(px(12.))
                                    .text_color(|| theme().foreground),
                            )
                            .into_element()
                    }),
                ),
        )
        .child(
            view()
                .w_full()
                .flex_col()
                .gap_1()
                .child(
                    text(tr("ui_generation.description"))
                        .text_size(px(12.))
                        .text_color(|| theme().muted_foreground),
                )
                .child(
                    inline_input()
                        .test_id("ui-generation-description")
                        .w_full()
                        .h(px(82.))
                        .multiline(true)
                        .placeholder(tr_string("ui_generation.description_placeholder"))
                        .value(|| state().with(|s| s.description.clone()))
                        .on_change(|value: &str| {
                            state().update(|s| {
                                s.description = value.to_owned();
                                s.error.clear();
                            })
                        }),
                ),
        )
        .child(
            view()
                .w_full()
                .flex_col()
                .gap_1()
                .child(
                    text(tr("ui_generation.mockup"))
                        .text_size(px(12.))
                        .text_color(|| theme().muted_foreground),
                )
                .child(
                    view()
                        .flex_row()
                        .flex_wrap()
                        .items_center()
                        .gap_2()
                        .child(
                            secondary_button(tr("ui_generation.choose_mockup"), choose_mockup)
                                .test_id("ui-generation-mockup"),
                        )
                        .child(when(
                            || state().with(|s| !s.image_name.is_empty()),
                            || {
                                text(|| state().with(|s| SharedString::from(s.image_name.clone())))
                                    .text_size(px(12.))
                                    .text_color(|| theme().foreground)
                            },
                        ))
                        .child(when(
                            || state().with(|s| s.image_base64.is_some()),
                            || {
                                icon_button(
                                    Lucide::X,
                                    tr("ui_generation.remove_mockup"),
                                    || false,
                                    || {
                                        state().update(|s| {
                                            s.image_name.clear();
                                            s.image_base64 = None;
                                            s.image_uri = None;
                                        })
                                    },
                                )
                                .test_id("ui-generation-remove-mockup")
                            },
                        )),
                )
                .child(when(
                    || state().with(|s| s.image_uri.is_some()),
                    || {
                        dynamic(|| {
                            state()
                                .with(|s| s.image_uri.clone().map(SharedString::from))
                                .map_or_else(
                                    || view().into_element(),
                                    |uri| ack(uri).into_element(),
                                )
                        })
                    },
                )),
        )
        .child(
            view()
                .w_full()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap_2()
                .child(
                    primary_button(tr("ui_generation.generate"), generate)
                        .test_id("ui-generation-generate")
                        .disabled(move || pending.get()),
                )
                .child(when(
                    move || pending.get(),
                    || {
                        secondary_button(tr("ui_generation.stop"), stop)
                            .test_id("ui-generation-stop")
                    },
                )),
        )
        .child(
            text(|| {
                let (error, status) = state().with(|s| (s.error.clone(), s.status.clone()));
                if !error.is_empty() {
                    SharedString::from(error)
                } else if !status.is_empty() {
                    SharedString::from(status)
                } else {
                    tr("ui_generation.notice")()
                }
            })
            .test_id("ui-generation-status")
            .w_full()
            .text_size(px(11.5))
            .text_color(|| {
                if state().with(|s| !s.error.is_empty()) {
                    theme().destructive
                } else {
                    theme().muted_foreground
                }
            }),
        )
        .child(
            text(tr("ui_generation.limits"))
                .w_full()
                .text_size(px(11.))
                .text_color(|| theme().muted_foreground),
        );
    content = content.child(when(
        || state().with(|s| s.code.is_some()),
        || {
            let field = element_ref();
            dynamic(move || {
                let Some(generated) = state().with_untracked(|s| s.code.clone()) else {
                    return view().into_element();
                };
                view()
                    .w_full()
                    .min_w(px(0.))
                    .flex_col()
                    .gap_2()
                    .rounded(px(6.))
                    .border_1()
                    .border_color(|| theme().border)
                    .p_2()
                    .child(
                        text(tr("ui_generation.scaffold_preview"))
                            .text_size(px(12.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(|| theme().foreground),
                    )
                    .child(
                        view()
                            .flex_row()
                            .flex_wrap()
                            .items_center()
                            .gap_1()
                            .child(
                                text(tr("ui_generation.file_path"))
                                    .text_size(px(11.5))
                                    .text_color(|| theme().muted_foreground),
                            )
                            .child(
                                text_field()
                                    .element_ref(&field)
                                    .test_id("ui-generation-path")
                                    .flex_1()
                                    .min_w(px(140.))
                                    .value(move || state().with(|s| s.file_path.clone()))
                                    .on_change(|value: &str| {
                                        state().update(|s| {
                                            s.file_path = value.to_owned();
                                            s.error.clear();
                                        })
                                    }),
                            ),
                    )
                    .child(
                        view()
                            .flex_row()
                            .flex_wrap()
                            .items_center()
                            .gap_1()
                            .child(
                                primary_button(tr("ui_generation.create_file"), create_file)
                                    .test_id("ui-generation-create"),
                            )
                            .child(
                                secondary_button(tr("ui_generation.insert_cursor"), insert_cursor)
                                    .test_id("ui-generation-insert")
                                    .disabled(|| EditorTarget::active().api().is_none()),
                            )
                            .child(
                                secondary_button(tr("ui_generation.copy_code"), {
                                    let generated = generated.clone();
                                    move || {
                                        drop(set_clipboard_text(generated.clone()));
                                    }
                                })
                                .test_id("ui-generation-copy"),
                            ),
                    )
                    .child(preview_code(generated))
                    .into_element()
            })
        },
    ));
    content
}

pub(crate) fn panel() -> impl IntoElement {
    view()
        .test_id("ui-generation-panel")
        .size_full()
        .min_w(px(0.))
        .min_h(px(0.))
        .flex_col()
        .bg(|| theme().background)
        .child(
            super::tool_header()
                .border_b_1()
                .border_color(|| theme().border)
                .child(super::panel_title(BottomTab::UiGeneration))
                .child(view().flex_1())
                .child(super::hide_tool()),
        )
        .child(scroll().flex_1().w_full().min_h(px(0.)).child(body()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use nsh_testing::Headless;

    #[component]
    fn PanelHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        reset();
        view()
            .size_full()
            .flex_col()
            .child(panel())
            .child(crate::controls::floating_context_menu_layer())
    }

    #[test]
    fn mockup_validation_rejects_non_png_and_oversized_files() {
        assert!(valid_mockup(b"\x89PNG\r\n\x1a\nrest"));
        assert!(!valid_mockup(b"GIF89a"));
        let mut large = vec![0u8; MAX_PNG + 1];
        large[..8].copy_from_slice(b"\x89PNG\r\n\x1a\n");
        assert!(!valid_mockup(&large));
    }

    #[test]
    fn panel_shows_honest_not_configured_state_without_network() -> Result<(), String> {
        let mut cfg = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<PanelHarness>());
        cfg.viewport = nsh_engine::Size::new(px(720.), px(640.));
        let mut app = Headless::start(cfg).unwrap();
        app.wait_for("UI Generation")?;
        app.wait_for("id:ui-generation-configure")?;
        app.wait_for("id:ui-generation-generate")?;
        app.type_text("id:ui-generation-description", "Login page")?;
        app.press("id:ui-generation-generate")?;
        app.wait_for("AI Assistant is not configured. Enable a provider in Model settings.")?;
        Ok(())
    }
}
