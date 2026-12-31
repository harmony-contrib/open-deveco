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

const CARD_PREVIEW_RATIO: f32 = 122. / 172.;

fn is_extension(meta: &ProjectTemplateMeta) -> bool {
    !meta.source.is_empty() && !meta.source.starts_with("builtin:")
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CardLanguage {
    ArkTs,
    Cpp,
    Rust,
    Cangjie,
}

impl CardLanguage {
    fn of(meta: &ProjectTemplateMeta) -> Self {
        match meta.template {
            ProjectTemplateKind::NativeCpp => Self::Cpp,
            ProjectTemplateKind::RustNative => Self::Rust,
            ProjectTemplateKind::CangjieInterop => Self::Cangjie,
            _ => Self::ArkTs,
        }
    }

    fn label_key(self) -> &'static str {
        match self {
            Self::ArkTs => "wizard.card_language_arkts",
            Self::Cpp => "wizard.card_language_cpp",
            Self::Rust => "wizard.card_language_rust",
            Self::Cangjie => "wizard.card_language_cangjie",
        }
    }

    fn text_size(self) -> f32 {
        match self {
            Self::ArkTs => 17.,
            Self::Cpp => 24.,
            Self::Rust => 19.,
            Self::Cangjie => 15.,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CardBadge {
    Application,
    Atomic,
    Ability,
    Widget,
    Cloud,
    Cross,
    Extension,
}

impl CardBadge {
    fn of(meta: &ProjectTemplateMeta) -> Self {
        if is_extension(meta) {
            return Self::Extension;
        }
        match GalleryCategory::of(meta) {
            GalleryCategory::Application => Self::Application,
            GalleryCategory::AtomicService => Self::Atomic,
            GalleryCategory::Ability => Self::Ability,
            GalleryCategory::ServiceWidget => Self::Widget,
            GalleryCategory::CloudDev => Self::Cloud,
            GalleryCategory::ArkUiX => Self::Cross,
        }
    }

    fn label_key(self) -> &'static str {
        match self {
            Self::Application => "wizard.card_badge_app",
            Self::Atomic => "wizard.card_badge_atomic",
            Self::Ability => "wizard.card_badge_ability",
            Self::Widget => "wizard.card_badge_widget",
            Self::Cloud => "wizard.card_badge_cloud",
            Self::Cross => "wizard.card_badge_cross",
            Self::Extension => "wizard.card_badge_extension",
        }
    }

    fn icon(self) -> Lucide {
        match self {
            Self::Application => Lucide::Smartphone,
            Self::Atomic => Lucide::Orbit,
            Self::Ability => Lucide::Globe,
            Self::Widget => Lucide::LayoutGrid,
            Self::Cloud => Lucide::Cloud,
            Self::Cross => Lucide::Layers,
            Self::Extension => Lucide::Puzzle,
        }
    }
}

fn language_label(
    meta: &ProjectTemplateMeta,
    language: CardLanguage,
    size: f32,
) -> impl IntoElement {
    text(tr(language.label_key()))
        .test_id(&format!("wizard-language-{}", meta.id))
        .font_weight(FontWeight::BOLD)
        .text_size(px(size))
        .line_height(LineHeight::Normal)
        .text_color(|| role("preview-focus"))
}

fn badge_pill(meta: &ProjectTemplateMeta, badge: CardBadge) -> View {
    view()
        .test_id(&format!("wizard-badge-{}", meta.id))
        .absolute()
        .bottom(px(5.))
        .right(px(5.))
        .flex_row()
        .items_center()
        .gap(px(3.))
        .rounded(px(4.))
        .px(px(4.))
        .py(px(2.))
        .border_1()
        .border_color(|| role("preview-frame"))
        .bg(|| role("preview-placeholder"))
        .child(lucide_icon(badge.icon(), 8.5, || {
            color(role("preview-content"))
        }))
        .child(
            text(tr(badge.label_key()))
                .test_id(&format!("wizard-category-{}", meta.id))
                .text_size(px(8.5))
                .line_height(LineHeight::Normal)
                .font_weight(FontWeight::MEDIUM)
                .text_color(|| role("preview-content")),
        )
}

fn card_art(meta: &ProjectTemplateMeta, language: CardLanguage, badge: CardBadge) -> View {
    let mut center = view()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(5.));
    if badge == CardBadge::Extension {
        return center
            .child(lucide_icon(Lucide::Puzzle, 22., || {
                color(role("preview-focus"))
            }))
            .child(language_label(meta, language, 13.));
    }
    match meta.template {
        ProjectTemplateKind::NativeCpp
        | ProjectTemplateKind::RustNative
        | ProjectTemplateKind::CangjieInterop => {
            center = center
                .child(language_label(meta, language, language.text_size()))
                .child(
                    view()
                        .flex_col()
                        .items_center()
                        .gap(px(3.))
                        .child(bar(36., 3., "preview-muted"))
                        .child(bar(24., 3., "preview-track")),
                );
        }
        _ if cross::is_cross(meta) => {
            center = center
                .child(language_label(meta, language, language.text_size()))
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap(px(4.))
                        .child(lucide_icon(Lucide::Smartphone, 20., || {
                            color(role("preview-muted"))
                        }))
                        .child(lucide_icon(Lucide::Globe, 20., || {
                            color(role("preview-focus"))
                        })),
                );
        }
        ProjectTemplateKind::AtomicService => {
            let tile = |token: &'static str, icon: bool| {
                let cell = view()
                    .w(px(31.))
                    .h(px(22.))
                    .rounded(px(3.))
                    .bg(move || role(token))
                    .items_center()
                    .justify_center();
                if icon {
                    cell.child(lucide_icon(Lucide::LayoutGrid, 12., || {
                        color(role("preview-focus"))
                    }))
                } else {
                    cell
                }
            };
            center = center
                .child(language_label(meta, language, language.text_size()))
                .child(
                    view()
                        .w(px(66.))
                        .flex_row()
                        .flex_wrap()
                        .gap(px(4.))
                        .child(tile("preview-placeholder", true))
                        .child(tile("preview-placeholder", false))
                        .child(tile("preview-track", false))
                        .child(tile("preview-placeholder", false)),
                );
        }
        ProjectTemplateKind::WebAbility => {
            center = center
                .child(language_label(meta, language, language.text_size()))
                .child(lucide_icon(Lucide::Globe, 24., || {
                    color(role("preview-muted"))
                }));
        }
        ProjectTemplateKind::ServiceWidget => {
            center = center
                .child(language_label(meta, language, language.text_size()))
                .child(
                    view()
                        .w(px(38.))
                        .h(px(38.))
                        .rounded_full()
                        .border_2()
                        .border_color(|| role("preview-focus"))
                        .items_center()
                        .justify_center()
                        .child(lucide_icon(Lucide::Clock, 18., || {
                            color(role("preview-focus"))
                        })),
                );
        }
        ProjectTemplateKind::CloudProgram => {
            center = center
                .child(language_label(meta, language, language.text_size()))
                .child(lucide_icon(Lucide::Database, 24., || {
                    color(role("preview-focus"))
                }));
        }
        _ => {
            center = center
                .child(language_label(meta, language, language.text_size()))
                .child(lucide_icon(Lucide::Smartphone, 22., || {
                    color(role("preview-muted"))
                }));
        }
    }
    center
}

fn card_preview(meta: &ProjectTemplateMeta) -> View {
    let language = CardLanguage::of(meta);
    let badge = CardBadge::of(meta);
    view()
        .test_id(&format!("wizard-preview-{}", meta.id))
        .relative()
        .w_full()
        .aspect_ratio(CARD_PREVIEW_RATIO)
        .flex_col()
        .overflow_hidden()
        .rounded(px(8.))
        .border_1()
        .border_color(|| role("preview-frame"))
        .bg(|| role("preview-surface"))
        .child(
            view()
                .w_full()
                .h(px(20.))
                .flex_shrink_0()
                .px(px(7.))
                .flex_row()
                .items_center()
                .justify_between()
                .bg(|| role("preview-button"))
                .child(
                    view()
                        .w(px(26.))
                        .h(px(4.))
                        .rounded(px(2.))
                        .bg(|| role("preview-on-button")),
                )
                .child(
                    view()
                        .w(px(5.))
                        .h(px(5.))
                        .rounded_full()
                        .bg(|| role("preview-on-button")),
                ),
        )
        .child(
            view()
                .flex_1()
                .w_full()
                .min_h(px(0.))
                .p(px(7.))
                .pb(px(20.))
                .flex_col()
                .items_center()
                .justify_center()
                .child(card_art(meta, language, badge)),
        )
        .child(badge_pill(meta, badge))
}

fn card(meta: ProjectTemplateMeta) -> impl IntoElement {
    let item = meta.clone();
    let key = (meta.source.clone(), meta.id.clone());
    let selected = move || draft().with(|s| s.selected.source == key.0 && s.selected.id == key.1);
    let active = computed(selected);
    let frame_id = format!("wizard-frame-{}", meta.id);
    let title_id = format!("wizard-title-{}", meta.id);
    let card = button();
    let card = card.test_id(&meta.id);
    card.selected(move || active.get())
        .on_press(move || draft().update(|s| s.choose_template(item.clone())))
        .w(relative(0.19))
        .min_w(px(128.))
        .flex_shrink_0()
        .flex_col()
        .items_center()
        .gap_1()
        .p(px(2.))
        .rounded(px(8.))
        .hover(|s| s.bg(|| theme().accent))
        .focus_visible(|s| {
            s.outline(px(2.))
                .outline_offset(px(-2.))
                .outline_color(|| theme().ring)
        })
        .child(
            view()
                .test_id(&frame_id)
                .w_full()
                .p(px(2.))
                .rounded(px(10.))
                .border_2()
                .border_color(move || {
                    if active.get() {
                        role("preview-focus")
                    } else {
                        AdaptiveColor::TRANSPARENT
                    }
                })
                .child(card_preview(&meta)),
        )
        .child(
            text(meta.name)
                .test_id(&title_id)
                .w_full()
                .min_w(px(0.))
                .truncate()
                .text_center()
                .text_size(px(12.))
                .line_height(LineHeight::Normal)
                .text_color(|| theme().foreground),
        )
}

fn set_search_query(query: Signal<String>, matches: Memo<Vec<ProjectTemplateMeta>>, value: String) {
    query.set(value);
    let searching = query.with(|q| !q.trim().is_empty());
    let filtered = matches.get();
    draft().update(|s| s.apply_search(searching, &filtered));
}

fn category(
    category: GalleryCategory,
    query: Signal<String>,
    matches: Memo<Vec<ProjectTemplateMeta>>,
) -> impl IntoElement {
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
            set_search_query(query, matches, String::new());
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
                        s.search_origin = None;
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
        categories = categories.child(category(category_item, query, matches));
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
                            set_search_query(query, matches, v.to_owned());
                        }),
                )
                .child(when(
                    move || query.with(|q| !q.is_empty()),
                    move || {
                        icon_button(
                            Lucide::X,
                            tr("wizard.clear"),
                            || false,
                            move || set_search_query(query, matches, String::new()),
                        )
                        .test_id("wizard-clear")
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
            .gap(px(6.))
            .child(each(
                move || matches.get(),
                |item| (item.source.clone(), item.id.clone(), item.name.clone()),
                |item, _| card(item.get_untracked()),
            ))
            .child(when(
                move || matches.with(Vec::is_empty),
                || {
                    view()
                        .test_id("wizard-no-matches")
                        .w_full()
                        .flex_col()
                        .items_center()
                        .gap_1()
                        .p_3()
                        .child(
                            text(tr("wizard.no_matches"))
                                .test_id("wizard-no-matches-title")
                                .text_size(px(13.))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(|| theme().foreground),
                        )
                        .child(
                            text(tr("wizard.no_matches_hint"))
                                .test_id("wizard-no-matches-hint")
                                .text_size(px(12.))
                                .text_color(|| theme().muted_foreground)
                                .text_center()
                                .whitespace_normal(),
                        )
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
    use nsh_core::platform::{Idiom, Os};
    use nsh_engine::{EngineConfig, Size};
    use nsh_testing::Headless;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
    use std::time::Duration;

    const EXTENSION_ID: &str = "plugin-extension-template";
    const EXTENSION_NAME: &str = "Enterprise Long Extension Template Name";

    static GALLERY_TEST_LOCK: Mutex<()> = Mutex::new(());
    static GALLERY_TEST_LOCALE: AtomicU8 = AtomicU8::new(2);
    static GALLERY_SHOW_NEXT: AtomicBool = AtomicBool::new(false);

    fn locale_code(locale: crate::i18n::LanguageOption) -> u8 {
        match locale {
            crate::i18n::LanguageOption::ZhCn => 0,
            crate::i18n::LanguageOption::ZhTw => 1,
            crate::i18n::LanguageOption::En => 2,
            crate::i18n::LanguageOption::Ru => 3,
        }
    }

    fn gallery_locale() -> crate::i18n::LanguageOption {
        match GALLERY_TEST_LOCALE.load(Ordering::SeqCst) {
            0 => crate::i18n::LanguageOption::ZhCn,
            1 => crate::i18n::LanguageOption::ZhTw,
            2 => crate::i18n::LanguageOption::En,
            _ => crate::i18n::LanguageOption::Ru,
        }
    }

    fn init() {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(gallery_locale());
        crate::plugins::initialize();
    }

    fn extension_template() -> ProjectTemplateMeta {
        ProjectTemplateMeta {
            id: EXTENSION_ID.into(),
            name: EXTENSION_NAME.into(),
            description: "Extension template from a plugin catalog.".into(),
            template: ProjectTemplateKind::EmptyAbility,
            devices: vec![ProjectDevice::Phone, ProjectDevice::Wearable],
            source: "plugin:com.example.templates".into(),
            greeting: None,
        }
    }

    #[component]
    fn GalleryHarness() -> impl IntoElement {
        init();
        let state = draft();
        let seeded = signal(false);
        if !seeded.get_untracked() {
            state.set(Draft {
                additional: vec![extension_template()],
                ..Default::default()
            });
            seeded.set(true);
        }
        let query = signal(String::new());
        let matches = computed(move || {
            let term = query.get().trim().to_lowercase();
            state.with(|s| super::super::gallery_templates(s, &term))
        });
        let root = view()
            .w_full()
            .h_full()
            .flex_col()
            .bg(|| theme().background)
            .child(super::gallery(query, matches));
        if GALLERY_SHOW_NEXT.load(Ordering::SeqCst) {
            root.child(
                crate::controls::primary_button(tr("modals.next"), || {})
                    .test_id("wizard-next")
                    .disabled(move || matches.with(Vec::is_empty))
                    .style_when(move || matches.with(Vec::is_empty), |s| s.opacity(0.48)),
            )
        } else {
            root
        }
    }

    fn start(width: f32, height: f32) -> Headless {
        GALLERY_TEST_LOCALE.store(
            locale_code(crate::i18n::LanguageOption::En),
            Ordering::SeqCst,
        );
        GALLERY_SHOW_NEXT.store(false, Ordering::SeqCst);
        start_configured(width, height)
    }

    fn start_with_locale(width: f32, height: f32, locale: crate::i18n::LanguageOption) -> Headless {
        GALLERY_TEST_LOCALE.store(locale_code(locale), Ordering::SeqCst);
        GALLERY_SHOW_NEXT.store(true, Ordering::SeqCst);
        start_configured(width, height)
    }

    fn start_configured(width: f32, height: f32) -> Headless {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<GalleryHarness>());
        config.environment.os = Os::MacOs;
        config.environment.idiom = Idiom::Desktop;
        config.viewport = Size::new(px(width), px(height));
        Headless::start(config).expect("gallery harness")
    }

    fn bounds(app: &Headless, id: &str) -> Result<Bounds<Points>, String> {
        app.screen()
            .layout(&format!("id:{id}"))?
            .map(|layout| layout.bounds)
            .ok_or_else(|| format!("missing layout id:{id}"))
    }

    fn text_of(app: &Headless, id: &str) -> Result<String, String> {
        app.screen()
            .layout_nodes()
            .into_iter()
            .find(|node| node.test_id.as_deref() == Some(id))
            .and_then(|node| node.text)
            .map(|text| text.text.text.clone())
            .ok_or_else(|| format!("missing text id:{id}"))
    }

    #[test]
    fn portrait_cards_stay_readable_at_common_and_narrow_widths() -> Result<(), String> {
        let _lock = GALLERY_TEST_LOCK.lock().unwrap();
        for width in [932., 700., 584.] {
            let mut app = start(width, 640.);
            app.wait_for("id:native_cpp")?;
            app.wait_for(&format!("id:{EXTENSION_ID}"))?;

            let preview = bounds(&app, "wizard-preview-native_cpp")?;
            let frame = bounds(&app, "wizard-frame-native_cpp")?;
            let card = bounds(&app, "native_cpp")?;
            let ratio = preview.size.width.0 / preview.size.height.0;
            assert!(
                preview.size.height.0 > preview.size.width.0,
                "{width}: preview should be portrait: {preview:?}"
            );
            assert!(
                (114. ..=128.).contains(&preview.size.width.0),
                "{width}: preview width {preview:?}"
            );
            assert!(
                (160. ..=182.).contains(&preview.size.height.0),
                "{width}: preview height {preview:?}"
            );
            assert!(
                (ratio - CARD_PREVIEW_RATIO).abs() < 0.02,
                "{width}: preview ratio {ratio} from {preview:?}"
            );
            assert!(preview.left() >= frame.left() + px(3.));
            assert!(preview.right() <= frame.right() - px(3.));
            assert!(frame.left() >= card.left() + px(1.5));
            assert!(frame.right() <= card.right() - px(1.5));
            assert!(
                card.right() <= px(width) + px(0.5),
                "{width}: card overflow {card:?}"
            );

            let title = bounds(&app, &format!("wizard-title-{EXTENSION_ID}"))?;
            let extension_card = bounds(&app, EXTENSION_ID)?;
            assert_eq!(
                text_of(&app, &format!("wizard-title-{EXTENSION_ID}"))?,
                EXTENSION_NAME
            );
            assert!(
                title.size.width.0 <= extension_card.size.width.0 && title.size.height.0 <= 20.,
                "{width}: long title should stay on one truncated line: {title:?}"
            );
            assert!(
                title.right() <= extension_card.right() + px(0.5)
                    && title.left() >= extension_card.left() - px(0.5),
                "{width}: title exceeds card: {title:?} in {extension_card:?}"
            );
        }
        Ok(())
    }

    #[test]
    fn cards_distinguish_native_languages_categories_and_extension_templates() -> Result<(), String>
    {
        let _lock = GALLERY_TEST_LOCK.lock().unwrap();
        let mut app = start(932., 640.);
        for (id, language) in [
            ("native_cpp", "C++"),
            ("rust_native", "Rust"),
            ("cangjie_interop", "Cangjie"),
        ] {
            app.wait_for(&format!("id:{id}"))?;
            assert_eq!(text_of(&app, &format!("wizard-language-{id}"))?, language);
            assert_eq!(text_of(&app, &format!("wizard-category-{id}"))?, "App");
        }
        app.wait_for("id:empty_ability")?;
        assert_eq!(text_of(&app, "wizard-language-empty_ability")?, "ArkTS");
        assert_eq!(text_of(&app, "wizard-category-empty_ability")?, "App");

        app.wait_for(&format!("id:{EXTENSION_ID}"))?;
        assert_eq!(
            text_of(&app, &format!("wizard-language-{EXTENSION_ID}"))?,
            "ArkTS"
        );
        assert_eq!(
            text_of(&app, &format!("wizard-category-{EXTENSION_ID}"))?,
            "Extension"
        );
        assert_eq!(
            text_of(&app, &format!("wizard-title-{EXTENSION_ID}"))?,
            EXTENSION_NAME
        );
        app.press(&format!("id:{EXTENSION_ID}"))?;
        assert!(app.screen().selected(&format!("id:{EXTENSION_ID}"))?);
        assert!(!app.screen().selected("id:native_cpp")?);
        app.wait_for("Extension template from a plugin catalog.")?;
        Ok(())
    }

    #[test]
    fn selected_card_shows_a_separate_highlight_frame() -> Result<(), String> {
        let _lock = GALLERY_TEST_LOCK.lock().unwrap();
        let mut app = start(932., 640.);
        app.wait_for("id:native_cpp")?;
        let idle_frame = app
            .screen()
            .view_style("id:wizard-frame-native_cpp")?
            .ok_or_else(|| "missing native_cpp selection frame".to_owned())?;
        let preview = app
            .screen()
            .view_style("id:wizard-preview-native_cpp")?
            .ok_or_else(|| "missing native_cpp preview".to_owned())?;
        assert_eq!(idle_frame.border_widths, [px(2.); 4]);
        assert_eq!(preview.border_widths, [px(1.); 4]);
        assert_ne!(idle_frame.border_colors, preview.border_colors);

        app.press("id:native_cpp")?;
        assert!(app.screen().selected("id:native_cpp")?);
        assert!(!app.screen().selected("id:empty_ability")?);
        let selected_frame = app
            .screen()
            .view_style("id:wizard-frame-native_cpp")?
            .ok_or_else(|| "missing selected frame".to_owned())?;
        assert_ne!(selected_frame.border_colors, idle_frame.border_colors);
        assert_ne!(selected_frame.border_colors[0], 0);
        assert_ne!(selected_frame.border_colors[0], preview.border_colors[0]);
        Ok(())
    }

    #[test]
    fn keyboard_focus_reaches_and_selects_cards() -> Result<(), String> {
        let _lock = GALLERY_TEST_LOCK.lock().unwrap();
        let mut app = start(932., 640.);
        app.wait_for("id:native_cpp")?;
        assert!(app.screen().selected("id:empty_ability")?);

        // Categories, market, search and device pills precede the cards.
        for _ in 0..17 {
            app.press_key("tab")?;
        }
        app.press_key("space")?;
        assert!(app.screen().selected("id:native_cpp")?);
        assert!(!app.screen().selected("id:empty_ability")?);
        let frame = app
            .screen()
            .view_style("id:wizard-frame-native_cpp")?
            .ok_or_else(|| "missing selected frame".to_owned())?;
        assert_ne!(frame.border_colors[0], 0);

        app.press_key("tab")?;
        app.press_key("enter")?;
        assert!(app.screen().selected("id:rust_native")?);
        assert!(!app.screen().selected("id:native_cpp")?);

        app.press_key("shift+tab")?;
        app.press_key("space")?;
        assert!(app.screen().selected("id:native_cpp")?);
        assert!(!app.screen().selected("id:rust_native")?);
        Ok(())
    }

    #[test]
    fn device_filter_pills_survive_portrait_cards_and_selection() -> Result<(), String> {
        let _lock = GALLERY_TEST_LOCK.lock().unwrap();
        let mut app = start(932., 640.);
        app.wait_for("id:wizard-device-filters")?;
        assert!(app.screen().layout("id:wearable_watch_face")?.is_none());

        app.press("id:wizard-device-wearable")?;
        assert!(app.screen().selected("id:wizard-device-wearable")?);
        app.wait_for("id:wearable_watch_face")?;
        app.wait_for(&format!("id:{EXTENSION_ID}"))?;

        app.press("id:native_cpp")?;
        assert!(app.screen().selected("id:native_cpp")?);
        assert!(app.screen().selected("id:wizard-device-wearable")?);
        app.wait_for("id:wearable_watch_face")?;

        app.press("id:wizard-device-all")?;
        assert!(app.screen().selected("id:wizard-device-all")?);
        app.wait_for_gone("id:wearable_watch_face", Duration::from_secs(1))?;
        app.wait_for("id:native_cpp")?;
        Ok(())
    }

    #[test]
    fn template_search_empty_state_is_localized_and_restores_selection() -> Result<(), String> {
        let _lock = GALLERY_TEST_LOCK.lock().unwrap();
        for locale in crate::i18n::LanguageOption::ALL {
            let tag = locale.tag();
            let mut app = start_with_locale(932., 640., locale);
            app.wait_for("id:native_cpp")?;
            app.wait_for("id:wizard-next")?;
            app.press("id:native_cpp")?;
            assert!(app.screen().selected("id:native_cpp")?, "{tag}: select cpp");
            assert!(
                app.screen().enabled("id:wizard-next")?,
                "{tag}: next enabled"
            );

            app.type_text("id:wizard-search", "zzzz")?;
            app.wait_for("id:wizard-no-matches-title")?;
            let title = text_of(&app, "wizard-no-matches-title")?;
            let hint = text_of(&app, "wizard-no-matches-hint")?;
            assert_eq!(
                title,
                crate::i18n::startup_message(locale, "wizard.no_matches"),
                "{tag}: template search title"
            );
            assert_eq!(
                hint,
                crate::i18n::startup_message(locale, "wizard.no_matches_hint"),
                "{tag}: template search hint"
            );
            assert_ne!(
                title,
                crate::i18n::startup_message(locale, "settings.no_results"),
                "{tag}: settings copy must not be reused"
            );
            assert!(
                !app.screen().enabled("id:wizard-next")?,
                "{tag}: next disabled on no match"
            );

            app.press("id:wizard-clear")?;
            app.wait_for_gone("id:wizard-no-matches-title", Duration::from_secs(1))?;
            assert!(
                app.screen().selected("id:native_cpp")?,
                "{tag}: clearing search restores selection"
            );
            assert!(
                app.screen().enabled("id:wizard-next")?,
                "{tag}: next enabled after clearing search"
            );

            app.press("id:wizard-device-phone")?;
            app.type_text("id:wizard-search", "wearable_watch_face")?;
            app.wait_for("id:wizard-no-matches-title")?;
            assert!(
                !app.screen().enabled("id:wizard-next")?,
                "{tag}: next disabled while device filter hides results"
            );
            app.press("id:wizard-device-all")?;
            app.wait_for("id:wearable_watch_face")?;
            app.wait_for_gone("id:wizard-no-matches-title", Duration::from_secs(1))?;
            assert!(
                app.screen().enabled("id:wizard-next")?,
                "{tag}: next enabled after clearing device filter"
            );
            app.press("id:wizard-clear")?;
            app.wait_for_gone("id:wearable_watch_face", Duration::from_secs(1))?;
            assert!(
                app.screen().selected("id:native_cpp")?,
                "{tag}: clearing filtered search restores selection"
            );
            assert!(
                app.screen().enabled("id:wizard-next")?,
                "{tag}: next enabled after filtered search"
            );
        }
        Ok(())
    }
}
