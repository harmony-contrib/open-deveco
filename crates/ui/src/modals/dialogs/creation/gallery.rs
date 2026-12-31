use super::*;
use crate::controls::scope_chip;
use crate::theme::role;
use open_deveco_core::{ProjectDevice, ProjectTemplateKind};

fn bar(width: f32, height: f32, token: &'static str) -> impl IntoElement {
    view()
        .w(px(width))
        .h(px(height))
        .rounded(px(2.))
        .bg(move || role(token))
}

fn block(height: f32, token: &'static str) -> impl IntoElement {
    view()
        .w_full()
        .h(px(height))
        .rounded(px(3.))
        .bg(move || role(token))
}

fn phone_chrome(width: f32, height: f32, body: impl IntoElement) -> View {
    view()
        .w(px(width))
        .h(px(height))
        .flex_col()
        .overflow_hidden()
        .rounded(px(8.))
        .border_1()
        .border_color(|| role("preview-frame"))
        .bg(|| role("preview-surface"))
        .child(
            view()
                .w_full()
                .h(px(14.))
                .px_1p5()
                .flex_row()
                .items_center()
                .justify_between()
                .bg(|| role("preview-placeholder"))
                .child(bar(16., 3., "preview-muted"))
                .child(
                    view()
                        .flex_row()
                        .gap(px(2.))
                        .child(
                            view()
                                .w(px(3.))
                                .h(px(3.))
                                .rounded_full()
                                .bg(|| role("preview-muted")),
                        )
                        .child(
                            view()
                                .w(px(3.))
                                .h(px(3.))
                                .rounded_full()
                                .bg(|| role("preview-muted")),
                        ),
                ),
        )
        .child(
            view()
                .flex_1()
                .w_full()
                .min_h(px(0.))
                .p(px(6.))
                .flex_col()
                .gap(px(4.))
                .child(body),
        )
}

fn app_preview(kind: ProjectTemplateKind, cross: bool, width: f32, height: f32) -> View {
    if cross {
        return phone_chrome(
            width,
            height,
            view()
                .flex_1()
                .w_full()
                .flex_row()
                .gap(px(4.))
                .child(
                    view()
                        .flex_1()
                        .h_full()
                        .rounded(px(4.))
                        .bg(|| role("preview-placeholder"))
                        .items_center()
                        .justify_center()
                        .child(lucide_icon(Lucide::Smartphone, 16., || {
                            color(role("preview-focus"))
                        })),
                )
                .child(
                    view()
                        .flex_1()
                        .h_full()
                        .rounded(px(4.))
                        .bg(|| role("preview-placeholder"))
                        .items_center()
                        .justify_center()
                        .child(lucide_icon(Lucide::Globe, 16., || {
                            color(role("preview-muted"))
                        })),
                )
                .child(
                    view()
                        .w(px(3.))
                        .h_full()
                        .rounded_full()
                        .bg(|| role("preview-button")),
                ),
        );
    }
    let body = match kind {
        ProjectTemplateKind::AtomicService => view()
            .flex_1()
            .w_full()
            .flex_col()
            .gap(px(4.))
            .child(
                view()
                    .w_full()
                    .h(px(10.))
                    .rounded_full()
                    .bg(|| role("preview-placeholder")),
            )
            .child(
                view()
                    .flex_1()
                    .w_full()
                    .flex_row()
                    .flex_wrap()
                    .gap(px(4.))
                    .child(
                        view()
                            .w(relative(0.46))
                            .h(px(26.))
                            .rounded(px(4.))
                            .bg(|| role("preview-placeholder"))
                            .items_center()
                            .justify_center()
                            .child(lucide_icon(Lucide::LayoutGrid, 14., || {
                                color(role("preview-focus"))
                            })),
                    )
                    .child(
                        view()
                            .w(relative(0.46))
                            .h(px(26.))
                            .rounded(px(4.))
                            .bg(|| role("preview-placeholder")),
                    )
                    .child(
                        view()
                            .w(relative(0.46))
                            .h(px(26.))
                            .rounded(px(4.))
                            .bg(|| role("preview-track")),
                    )
                    .child(
                        view()
                            .w(relative(0.46))
                            .h(px(26.))
                            .rounded(px(4.))
                            .bg(|| role("preview-placeholder")),
                    ),
            )
            .into_element(),
        ProjectTemplateKind::WebAbility => view()
            .flex_1()
            .w_full()
            .flex_col()
            .gap(px(4.))
            .child(
                view()
                    .w_full()
                    .h(px(12.))
                    .px(px(3.))
                    .flex_row()
                    .items_center()
                    .gap(px(2.))
                    .rounded(px(3.))
                    .bg(|| role("preview-placeholder"))
                    .child(
                        view()
                            .w(px(3.))
                            .h(px(3.))
                            .rounded_full()
                            .bg(|| role("preview-muted")),
                    )
                    .child(
                        view()
                            .w(px(3.))
                            .h(px(3.))
                            .rounded_full()
                            .bg(|| role("preview-muted")),
                    )
                    .child(bar(34., 4., "preview-track")),
            )
            .child(block(9., "preview-content"))
            .child(block(6., "preview-placeholder"))
            .child(
                view()
                    .flex_1()
                    .w_full()
                    .flex_row()
                    .gap(px(4.))
                    .child(
                        view()
                            .flex_1()
                            .h_full()
                            .rounded(px(3.))
                            .bg(|| role("preview-placeholder")),
                    )
                    .child(
                        view()
                            .flex_1()
                            .h_full()
                            .rounded(px(3.))
                            .bg(|| role("preview-track")),
                    ),
            )
            .into_element(),
        ProjectTemplateKind::NativeCpp
        | ProjectTemplateKind::RustNative
        | ProjectTemplateKind::CangjieInterop => {
            let icon = match kind {
                ProjectTemplateKind::NativeCpp => Lucide::CodeXml,
                ProjectTemplateKind::RustNative => Lucide::Cog,
                _ => Lucide::Braces,
            };
            view()
                .flex_1()
                .w_full()
                .flex_col()
                .gap(px(3.))
                .child(
                    view()
                        .w_full()
                        .flex_row()
                        .gap(px(3.))
                        .items_center()
                        .child(lucide_icon(icon, 12., || color(role("preview-focus"))))
                        .child(bar(28., 4., "preview-content"))
                        .child(bar(14., 4., "preview-muted")),
                )
                .child(bar(46., 4., "preview-focus"))
                .child(bar(36., 4., "preview-content"))
                .child(bar(52., 4., "preview-muted"))
                .child(bar(30., 4., "preview-content"))
                .child(bar(42., 4., "preview-focus"))
                .child(
                    view()
                        .w_full()
                        .h(px(12.))
                        .flex_row()
                        .items_center()
                        .gap(px(3.))
                        .rounded(px(3.))
                        .bg(|| role("preview-placeholder"))
                        .child(bar(20., 4., "preview-muted"))
                        .child(bar(34., 4., "preview-track")),
                )
                .into_element()
        }
        ProjectTemplateKind::ServiceWidget => view()
            .flex_1()
            .w_full()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(5.))
            .child(
                view()
                    .w(relative(0.8))
                    .h(px(54.))
                    .rounded(px(10.))
                    .bg(|| role("preview-placeholder"))
                    .border_1()
                    .border_color(|| role("preview-divider"))
                    .p(px(5.))
                    .flex_row()
                    .items_center()
                    .gap(px(5.))
                    .child(
                        view()
                            .w(px(24.))
                            .h(px(24.))
                            .rounded_full()
                            .border_2()
                            .border_color(|| role("preview-focus"))
                            .items_center()
                            .justify_center()
                            .child(lucide_icon(Lucide::Clock, 12., || {
                                color(role("preview-focus"))
                            })),
                    )
                    .child(
                        view()
                            .flex_1()
                            .flex_col()
                            .gap(px(3.))
                            .child(bar(30., 4., "preview-content"))
                            .child(bar(22., 4., "preview-muted")),
                    ),
            )
            .child(bar(28., 3., "preview-track"))
            .into_element(),
        ProjectTemplateKind::CloudProgram => view()
            .flex_1()
            .w_full()
            .flex_col()
            .gap(px(4.))
            .child(
                view()
                    .w_full()
                    .flex_row()
                    .items_center()
                    .gap(px(4.))
                    .child(lucide_icon(Lucide::Database, 14., || {
                        color(role("preview-focus"))
                    }))
                    .child(bar(42., 4., "preview-content"))
                    .child(bar(18., 4., "preview-muted")),
            )
            .child(
                view()
                    .w_full()
                    .flex_col()
                    .gap(px(3.))
                    .rounded(px(4.))
                    .border_1()
                    .border_color(|| role("preview-divider"))
                    .p(px(4.))
                    .child(bar(60., 4., "preview-track"))
                    .child(bar(46., 4., "preview-placeholder"))
                    .child(bar(54., 4., "preview-track")),
            )
            .child(
                view()
                    .w_full()
                    .flex_row()
                    .gap(px(4.))
                    .child(
                        view()
                            .flex_1()
                            .h(px(12.))
                            .rounded(px(3.))
                            .bg(|| role("preview-placeholder")),
                    )
                    .child(
                        view()
                            .flex_1()
                            .h(px(12.))
                            .rounded(px(3.))
                            .bg(|| role("preview-button")),
                    ),
            )
            .into_element(),
        _ => view()
            .flex_1()
            .w_full()
            .flex_col()
            .gap(px(4.))
            .child(bar(34., 5., "preview-content"))
            .child(bar(22., 3., "preview-muted"))
            .child(
                view()
                    .flex_1()
                    .w_full()
                    .flex_row()
                    .gap(px(4.))
                    .child(
                        view()
                            .flex_1()
                            .h_full()
                            .rounded(px(4.))
                            .bg(|| role("preview-placeholder"))
                            .p(px(3.))
                            .flex_col()
                            .gap(px(3.))
                            .child(bar(18., 4., "preview-focus"))
                            .child(bar(28., 3., "preview-muted")),
                    )
                    .child(
                        view()
                            .flex_1()
                            .h_full()
                            .rounded(px(4.))
                            .bg(|| role("preview-placeholder"))
                            .p(px(3.))
                            .flex_col()
                            .gap(px(3.))
                            .child(bar(22., 4., "preview-muted"))
                            .child(bar(16., 3., "preview-track")),
                    ),
            )
            .child(
                view()
                    .w_full()
                    .h(px(16.))
                    .rounded(px(4.))
                    .bg(|| role("preview-placeholder"))
                    .px(px(4.))
                    .flex_row()
                    .items_center()
                    .gap(px(3.))
                    .child(
                        view()
                            .w(px(8.))
                            .h(px(8.))
                            .rounded_full()
                            .bg(|| role("preview-track")),
                    )
                    .child(bar(36., 4., "preview-muted")),
            )
            .into_element(),
    };
    phone_chrome(width, height, body)
}

/// Sample text shown inside the large configuration preview. It mirrors the
/// page generated by the corresponding built-in template; a catalog greeting
/// overrides the default for templates that render one. `None` means the
/// template has no sample text, so only the caption shows the template name.
pub(super) fn preview_content(preset: &ProjectTemplateMeta, cross: bool) -> Option<String> {
    if cross {
        return Some("Hello World".into());
    }
    match preset.template {
        ProjectTemplateKind::EmptyAbility | ProjectTemplateKind::CloudProgram => {
            match preset.greeting.as_deref() {
                Some(greeting) if !greeting.trim().is_empty() => Some(greeting.to_owned()),
                Some(_) => None,
                None => Some("Hello World".into()),
            }
        }
        ProjectTemplateKind::NativeCpp => Some("Native C++ NAPI".into()),
        ProjectTemplateKind::RustNative => Some("Rust OHOS Native".into()),
        ProjectTemplateKind::CangjieInterop => Some("Cangjie @Interop Ready".into()),
        ProjectTemplateKind::WebAbility => Some("Hello World".into()),
        ProjectTemplateKind::AtomicService => Some("Atomic Service Ready".into()),
        ProjectTemplateKind::ServiceWidget => Some("Service Widget Ready".into()),
    }
}

pub(super) fn preview(
    kind: ProjectTemplateKind,
    large: bool,
    cross: bool,
    content: Option<String>,
) -> impl IntoElement {
    let width = if large { 212. } else { 104. };
    let height = if large { 118. } else { 104. };
    let screen = app_preview(kind, cross, width, height);
    let mut sheet = view()
        .w(px(width))
        .h(px(height))
        .style_when(move || large, |s| s.h_full().flex_1().min_h(px(0.)))
        .flex_col()
        .items_center()
        .justify_center()
        .overflow_hidden()
        .style_when(
            move || large,
            |s| s.border_1().border_color(|| role("preview-frame")),
        )
        .bg(|| role("preview-surface"))
        .child(screen);
    if let Some(content) = content.filter(|text| large && !text.trim().is_empty()) {
        sheet = sheet.child(
            text(content)
                .test_id("wizard-preview-content")
                .text_center()
                .text_size(px(15.))
                .font_weight(FontWeight::BOLD)
                .text_color(|| role("preview-content")),
        );
    }
    sheet
}

fn card(meta: ProjectTemplateMeta) -> impl IntoElement {
    let item = meta.clone();
    let key = (meta.source.clone(), meta.id.clone());
    let selected = move || draft().with(|s| s.selected.source == key.0 && s.selected.id == key.1);
    let active = computed(selected);
    let cross = cross::is_cross(&meta);
    let card = button();
    let card = card.test_id(&meta.id);
    card.selected(move || active.get())
        .on_press(move || draft().update(|s| s.select(item.clone())))
        .w(relative(0.32))
        .min_w(px(144.))
        .flex_shrink_0()
        .flex_col()
        .items_center()
        .gap_1p5()
        .py_1()
        .rounded(|| theme().radius)
        .hover(|s| s.bg(|| theme().accent))
        .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
        .child(
            view()
                .p_1p5()
                .rounded(px(5.))
                .border_1()
                .border_color(|| role("preview-frame"))
                .style_when(
                    move || active.get(),
                    |s| {
                        s.border_color(|| role("preview-focus"))
                            .outline(px(1.))
                            .outline_color(|| role("preview-focus"))
                    },
                )
                .child(preview(meta.template, false, cross, None)),
        )
        .child(
            text(meta.name)
                .max_w(relative(1.))
                .truncate()
                .text_center()
                .text_size(px(12.5))
                .text_color(|| theme().foreground),
        )
}

fn category(category: GalleryCategory, query: Signal<String>) -> impl IntoElement {
    let selected = move || draft().with(|s| s.category == category);
    button()
        .test_id(&format!("wizard-category-{}", category.slug()))
        .selected(selected)
        .w_full()
        .h(px(36.))
        .px_2p5()
        .flex_row()
        .items_center()
        .justify_start()
        .rounded(px(4.))
        .on_press(move || {
            query.set(String::new());
            if !selected() {
                draft().update(|s| s.switch_category(category));
            }
        })
        .bg(move || {
            if selected() {
                theme().primary
            } else {
                AdaptiveColor::TRANSPARENT
            }
        })
        .hover(|s| {
            s.bg(move || {
                if selected() {
                    theme().primary
                } else {
                    theme().accent
                }
            })
        })
        .child(
            text(tr(category.label_key()))
                .text_size(px(14.))
                .text_color(move || {
                    if selected() {
                        theme().primary_foreground
                    } else {
                        theme().foreground
                    }
                }),
        )
}

fn device_pills() -> View {
    let mut pills = view()
        .w_full()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap_1()
        .test_id("wizard-device-filters")
        .child(
            scope_chip(
                tr("wizard.all_devices"),
                move || draft().with(|s| s.device_filter.is_empty()),
                move || draft().update(|s| s.device_filter.clear()),
            )
            .test_id("wizard-device-all"),
        );
    for device in ProjectDevice::ALL {
        pills = pills.child(
            scope_chip(
                settings::device_label(device),
                move || draft().with(|s| s.device_filter.contains(&device)),
                move || draft().update(|s| s.toggle_device(device)),
            )
            .test_id(&format!("wizard-device-{}", device.id())),
        );
    }
    pills
}

fn market(query: Signal<String>) -> impl IntoElement {
    let source = signal(String::new());
    let loading = signal(false);
    let message = signal(String::new());
    let failed = signal(false);
    let task = open_deveco_core::TaskContext::default();
    let stop = task.clone();
    cleanup(move || stop.cancel());
    let load = move || {
        let path = source.get_untracked();
        if loading.get_untracked() || path.trim().is_empty() {
            return;
        }
        loading.set(true);
        failed.set(false);
        message.set(String::new());
        let project = app_services().project;
        let active = task.clone();
        let worker = task.clone();
        spawn(async move {
            let results =
                blocking(move || project.project_templates_with_progress(&path, &worker)).await;
            if active.cancelled() {
                return;
            }
            match results {
                Ok(Ok(items)) if !items.is_empty() => {
                    query.set(String::new());
                    draft().update(|s| {
                        s.category = GalleryCategory::of(&items[0]);
                        s.select(items[0].clone());
                        s.additional = items;
                    });
                    message.set(nsh_core::t!("wizard.loaded"));
                }
                _ => {
                    failed.set(true);
                    message.set(nsh_core::t!("wizard.catalog_error"))
                }
            }
            loading.set(false);
        });
    };
    let submit = load.clone();
    view()
        .w_full()
        .flex_col()
        .gap_1()
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_2()
                .w_full()
                .child(
                    styled_modal_input(
                        move || source.get(),
                        move |v| source.set(v.to_owned()),
                        move |_| submit(),
                        "wizard.source",
                    )
                    .test_id("wizard-market-source")
                    .disabled(move || loading.get())
                    .flex_1(),
                )
                .child(
                    secondary_button(tr("wizard.load"), load)
                        .test_id("wizard-market-load")
                        .disabled(move || loading.get() || source.with(|v| v.trim().is_empty())),
                ),
        )
        .child(
            text(move || message.get())
                .text_size(px(12.))
                .text_color(move || {
                    if failed.get() {
                        theme().destructive
                    } else {
                        theme().muted_foreground
                    }
                }),
        )
}

pub(super) fn gallery(
    query: Signal<String>,
    matches: Memo<Vec<ProjectTemplateMeta>>,
) -> impl IntoElement {
    let show_market = signal(false);
    let mut categories = view()
        .w(relative(0.24))
        .min_w(px(150.))
        .pr_3()
        .h_full()
        .flex_col()
        .border_r_1()
        .border_color(|| theme().border);
    for category_item in GalleryCategory::ALL {
        categories = categories.child(category(category_item, query));
    }
    let categories = categories.child(view().flex_1()).child(
        text(move || tr(draft().with(|s| s.category.hint_key()))())
            .text_size(px(12.))
            .text_color(|| theme().muted_foreground)
            .whitespace_normal(),
    );
    let header = view()
        .w_full()
        .flex_row()
        .items_center()
        .justify_between()
        .child(
            button()
                .test_id("wizard-market-toggle")
                .h(px(28.))
                .px_2()
                .rounded(px(4.))
                .flex_row()
                .items_center()
                .gap_2()
                .hover(|s| s.bg(|| theme().accent))
                .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
                .child(lucide_icon(Lucide::Store, 16., || {
                    color(crate::theme::link())
                }))
                .on_press(move || show_market.update(|v| *v = !*v))
                .child(
                    text(tr("wizard.market"))
                        .text_color(crate::theme::link)
                        .text_size(px(13.)),
                ),
        )
        .child(
            crate::controls::field_frame()
                .w(px(210.))
                .child(lucide_icon(Lucide::Search, 15., || {
                    color(theme().muted_foreground)
                }))
                .child(
                    crate::controls::inline_input()
                        .test_id("wizard-search")
                        .flex_1()
                        .value(move || query.get())
                        .placeholder(tr_string("modals.template_search"))
                        .on_change(move |v: &str| {
                            query.set(v.to_owned());
                            let filtered = matches.get();
                            if let Some(first) = filtered.first()
                                && !draft().with_untracked(|s| filtered.contains(&s.selected))
                            {
                                draft().update(|s| s.select(first.clone()));
                            }
                        }),
                )
                .child(when(
                    move || query.with(|q| !q.is_empty()),
                    move || {
                        icon_button(
                            Lucide::X,
                            tr("wizard.clear"),
                            || false,
                            move || query.set(String::new()),
                        )
                    },
                )),
        );
    let cards = scroll().flex_1().min_h(px(0.)).w_full().child(
        view()
            .w_full()
            .pb_2()
            .flex_row()
            .flex_wrap()
            .items_start()
            .gap_2()
            .child(each(
                move || matches.get(),
                |item| (item.source.clone(), item.id.clone(), item.name.clone()),
                |item, _| card(item.get_untracked()),
            ))
            .child(when(
                move || matches.with(Vec::is_empty),
                || {
                    text(tr("settings.no_results"))
                        .p_3()
                        .text_color(|| theme().muted_foreground)
                },
            )),
    );
    let detail = move || {
        view()
            .w_full()
            .flex_col()
            .gap_1()
            .pt_2()
            .border_t_1()
            .border_color(|| theme().border)
            .child(
                text(move || draft().with(|s| s.selected.name.clone()))
                    .text_size(px(14.))
                    .font_weight(FontWeight::MEDIUM),
            )
            .child(
                text(move || draft().with(|s| s.selected.description.clone()))
                    .text_size(px(13.))
                    .max_h(px(42.))
                    .overflow_hidden(),
            )
            .child(
                text(move || {
                    draft().with(|s| {
                        s.selected
                            .devices
                            .iter()
                            .map(|d| settings::device_label(*d))
                            .collect::<Vec<_>>()
                            .join("  ·  ")
                    })
                })
                .text_size(px(11.5))
                .text_color(|| theme().muted_foreground),
            )
    };
    view()
        .w_full()
        .flex_1()
        .min_h(px(0.))
        .flex_row()
        .gap_5()
        .child(categories)
        .child(
            view()
                .flex_1()
                .min_w(px(0.))
                .h_full()
                .flex_col()
                .gap_2()
                .child(header)
                .child(device_pills())
                .child(when(move || show_market.get(), move || market(query)))
                .child(cards)
                .child(when(move || !matches.with(Vec::is_empty), detail)),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn preset(
        kind: ProjectTemplateKind,
        name: &str,
        greeting: Option<&str>,
    ) -> ProjectTemplateMeta {
        ProjectTemplateMeta {
            id: kind.id().into(),
            name: name.into(),
            description: String::new(),
            template: kind,
            devices: vec![ProjectDevice::Phone],
            source: String::new(),
            greeting: greeting.map(str::to_owned),
        }
    }

    #[test]
    fn preview_samples_follow_generated_content_without_repeating_the_name() {
        let cpp = preset(ProjectTemplateKind::NativeCpp, "Native C++ (NDK)", None);
        assert_eq!(
            preview_content(&cpp, false).as_deref(),
            Some("Native C++ NAPI")
        );
        assert_ne!(preview_content(&cpp, false), Some(cpp.name.clone()));
        assert_eq!(preview_content(&cpp, true).as_deref(), Some("Hello World"));

        let empty = preset(
            ProjectTemplateKind::EmptyAbility,
            "Empty Ability (ArkTS)",
            None,
        );
        assert_eq!(
            preview_content(&empty, false).as_deref(),
            Some("Hello World")
        );

        let mut custom = preset(
            ProjectTemplateKind::EmptyAbility,
            "Watch",
            Some("Hello Watch"),
        );
        assert_eq!(
            preview_content(&custom, false).as_deref(),
            Some("Hello Watch")
        );
        custom.greeting = Some("   ".into());
        assert_eq!(preview_content(&custom, false), None);

        for kind in ProjectTemplateKind::ALL {
            let meta = preset(kind, kind.id(), None);
            let content = preview_content(&meta, false).expect("built-in sample content");
            assert!(!content.trim().is_empty());
            assert_ne!(content, meta.name);
        }
    }
}
