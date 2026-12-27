//! Kit Assistant tree and the editable, multi-file preview. These views
//! consume declarations from the configured SDK through the core services.
mod partners;
#[cfg(test)]
pub(crate) use partners::body as partner_body;
pub(crate) use partners::partners_window;

use crate::{
    controls::{
        button, code, icon_button, lucide_icon, primary_button, scope_chip, secondary_button,
        text_field, tool_title,
    },
    i18n::{tr, tr_string},
    icons::Lucide,
    store::{self, kit},
};
use nsh_base::{h_resizable, resizable_panel, theme};
use nsh_core::prelude::*;
use open_deveco_core::kit::*;
use std::collections::BTreeSet;

fn title(label: impl IntoReactive<SharedString>) -> impl IntoElement {
    text(label)
        .text_size(px(14.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(|| theme().foreground)
}

fn note(label: impl IntoReactive<SharedString>) -> impl IntoElement {
    text(label)
        .text_size(px(12.))
        .text_color(|| theme().muted_foreground)
}

fn row(
    label: String,
    icon: Lucide,
    active: bool,
    press: impl Fn() + 'static,
) -> nsh_base::ButtonElement {
    button()
        .w_full()
        .min_w(px(0.))
        .flex_row()
        .py_1p5()
        .px_1()
        .items_center()
        .gap_1()
        .bg(move || {
            if active {
                theme().sidebar_primary
            } else {
                AdaptiveColor::TRANSPARENT
            }
        })
        .hover(move |s| {
            s.bg(move || {
                if active {
                    crate::theme::action_fill(
                        theme().sidebar_primary,
                        theme().sidebar_primary_foreground,
                        0.06,
                    )
                } else {
                    theme().accent
                }
            })
        })
        .selected(active)
        .on_press(press)
        .child(lucide_icon(icon, 14., move || {
            color(if active {
                theme().sidebar_primary_foreground
            } else {
                theme().sidebar_foreground
            })
        }))
        .child(
            text(SharedString::from(label))
                .text_size(px(12.5))
                .text_color(move || {
                    if active {
                        theme().sidebar_primary_foreground
                    } else {
                        theme().sidebar_foreground
                    }
                })
                .truncate()
                .min_w(px(0.)),
        )
}

fn reason(item: &KitApplicability) -> String {
    use KitApplicability::*;
    match item {
        OpenHarmony => nsh_core::t!("kit.open_harmony"),
        FaModel => nsh_core::t!("kit.fa"),
        Widget => nsh_core::t!("kit.widget"),
        Atomic => nsh_core::t!("kit.atomic"),
        Device(names) => format!("{} · {names}", nsh_core::t!("kit.devices")),
        Api(min, max) => format!(
            "{} · {min}–{}",
            nsh_core::t!("kit.api"),
            max.map(|v| v.to_string()).unwrap_or_else(|| "∞".into())
        ),
        Capability(cap) => format!("{} · {cap}", nsh_core::t!("kit.capability")),
        ArkUi => nsh_core::t!("kit.arkui"),
        AlreadyPresent => nsh_core::t!("kit.duplicate"),
        ImportConflict(name) => format!("{} · {name}", nsh_core::t!("kit.conflict")),
    }
}

fn preview(p: std::sync::Arc<kit::Preview>, unified: Signal<bool>) -> AnyElement {
    let locked = {
        let p = p.clone();
        computed(move || kit::locked_files(&p))
    };
    let has_issues = !p.plan.issues.is_empty();
    let mut panel = view()
        .w_full()
        .flex_col()
        .gap_2()
        .p_2()
        .test_id("kit-preview")
        .child(title(SharedString::from(p.name.clone())))
        .child(note(move || -> SharedString {
            nsh_core::t!(if has_issues || !locked.with(Vec::is_empty) {
                "kit.unavailable"
            } else {
                "kit.review"
            })
            .into()
        }));
    if !has_issues {
        panel = panel.child(
            primary_button(tr("kit.insert"), kit::apply)
                .test_id("kit-insert")
                .disabled(move || !locked.with(Vec::is_empty)),
        );
    }
    panel = panel.child(secondary_button(tr("kit.back"), kit::dismiss));
    for issue in &p.plan.issues {
        panel = panel.child(
            text(SharedString::from(reason(issue)))
                .text_color(|| theme().destructive)
                .text_size(px(12.)),
        );
    }
    panel = panel.child(dynamic(move || {
        locked
            .get()
            .into_iter()
            .map(|file| {
                text(SharedString::from(format!(
                    "{}: {file}",
                    nsh_core::t!("kit.readonly")
                )))
                .text_color(|| theme().destructive)
                .text_size(px(12.))
                .into_element()
            })
            .collect::<Vec<_>>()
    }));
    let files = kit::preview_files(&p);
    if files.is_empty() {
        for (name, next) in &p.files {
            panel = panel
                .child(title(SharedString::from(name.clone())))
                .child(note(SharedString::from(next.clone())));
        }
    } else {
        panel = panel.child(
            view()
                .w_full()
                .flex_row()
                .items_center()
                .gap_1()
                .child(
                    text(tr("kit.diff_layout"))
                        .text_size(px(12.))
                        .text_color(|| theme().muted_foreground)
                        .flex_1()
                        .min_w(px(0.)),
                )
                .child(
                    scope_chip(
                        tr("compare.split"),
                        move || !unified.get(),
                        move || unified.set(false),
                    )
                    .test_id("kit-diff-split"),
                )
                .child(
                    scope_chip(
                        tr("compare.unified"),
                        move || unified.get(),
                        move || unified.set(true),
                    )
                    .test_id("kit-diff-unified"),
                ),
        );
        for (index, file) in files.into_iter().enumerate() {
            let mut heading = view().w_full().flex_row().items_center().gap_1p5().child(
                text(SharedString::from(file.name.clone()))
                    .flex_1()
                    .min_w(px(0.))
                    .truncate()
                    .text_size(px(12.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(|| theme().foreground),
            );
            heading = heading.child(
                text(SharedString::from(format!("+{}", file.added)))
                    .text_size(px(11.5))
                    .text_color(crate::theme::success),
            );
            heading = heading.child(
                text(SharedString::from(format!("-{}", file.removed)))
                    .text_size(px(11.5))
                    .text_color(|| theme().destructive),
            );
            heading = heading.tooltip(crate::controls::hint_tooltip(SharedString::from(
                file.patch.clone(),
            )));
            let height = (file.after.lines().count().clamp(3, 18) as f32 * 19. + 28.).max(120.);
            panel = panel.child(heading).child(
                view()
                    .w_full()
                    .test_id(&format!("kit-preview-file.{index}"))
                    .child(code::diff_preview(
                        "kit-diff",
                        file.before,
                        file.after,
                        unified.get(),
                        height,
                    )),
            );
        }
    }
    panel.into_element()
}

type Purpose = Signal<Option<(KitSnippet, String)>>;

fn permission_reason(item: &KitSnippet, purpose: Purpose) -> String {
    purpose.with(|draft| {
        if let Some((owner, reason)) = draft
            && owner == item
        {
            return reason.clone();
        }
        if item.permissions == ["ohos.permission.APPROXIMATELY_LOCATION"] {
            return nsh_core::t!("kit.location_reason");
        }
        String::new()
    })
}

fn detail(item: &KitSnippet, purpose: Purpose) -> AnyElement {
    let example = item.clone();
    let owner = item.clone();
    let reason_text = computed(move || permission_reason(&owner, purpose));
    let mut body = view()
        .test_id("kit-snippet-detail")
        .w_full()
        .min_w(px(0.))
        .p_2()
        .flex_col()
        .gap_2()
        .child(title(SharedString::from(item.name.clone())))
        .child(note(SharedString::from(format!("@kit.{}", item.kit))))
        .child(note(tr(if item.component {
            "kit.component"
        } else {
            "kit.member"
        })));
    if !item.provider.is_empty() {
        body = body.child(note(SharedString::from(item.provider.clone())));
    }
    body = body.child(note(SharedString::from(reason(&KitApplicability::Api(
        item.since,
        item.max_api,
    )))));
    if !item.devices.is_empty() {
        body = body.child(note(SharedString::from(reason(&KitApplicability::Device(
            item.devices.join(", "),
        )))));
    }
    if !item.syscap.is_empty() {
        body = body.child(note(SharedString::from(item.syscap.clone())));
    }
    for name in &item.documented_permissions {
        if !item.permissions.contains(name) {
            body = body.child(note(SharedString::from(format!("@permission {name}"))));
        }
    }
    if !item.permissions.is_empty() {
        let owner = item.clone();
        body = body.child(title(tr("kit.permissions")));
        for name in &item.permissions {
            body = body.child(note(SharedString::from(name.clone())));
        }
        body = body.child(note(tr("kit.reason"))).child(
            text_field()
                .w_full()
                .test_id("kit-reason")
                .value(move || reason_text.get())
                .on_change(move |s: &str| purpose.set(Some((owner.clone(), s.into())))),
        );
    }
    let required = !item.permissions.is_empty();
    let copied = item.code.clone();
    let drag_snippet = item.clone();
    let draft_reason = item.clone();
    body.child(
        view()
            .w_full()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap_1()
            .child(
                primary_button(tr("kit.preview"), move || {
                    kit::prepare(example.clone(), reason_text.get())
                })
                .test_id("kit-preview")
                .disabled(move || {
                    kit::busy() || required && reason_text.with(|s| s.trim().is_empty())
                }),
            )
            .child(
                secondary_button(tr("kit.insert_now"), move || {
                    kit::prepare_and_insert(draft_reason.clone(), reason_text.get())
                })
                .test_id("kit-insert-now")
                .disabled(move || {
                    kit::busy() || required && reason_text.with(|s| s.trim().is_empty())
                }),
            )
            .child(
                secondary_button(tr("context.copy"), move || {
                    store::copy_text_to_clipboard("Snippet", copied.clone());
                })
                .test_id("kit-copy"),
            ),
    )
    .child(
        view()
            .w_full()
            .flex_row()
            .items_center()
            .gap_1()
            .child(
                text(tr("kit.snippet"))
                    .text_size(px(14.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(|| theme().foreground)
                    .flex_1(),
            )
            .child(note(tr("kit.drag_to_editor"))),
    )
    .child(
        view()
            .w_full()
            .drag_value(move || {
                DragValue::new(store::kit::DraggedSnippet {
                    snippet: drag_snippet.clone(),
                    reason: reason_text.get(),
                })
            })
            .child(code::code_block(
                "kit-snippet-code",
                item.code.clone(),
                "arkts",
                24,
            )),
    )
    .into_element()
}

type Selected = Signal<Option<(usize, Option<usize>)>>;

#[derive(Clone, Debug, PartialEq, Eq)]
struct MatchedGroup<'a> {
    group_index: usize,
    group: &'a KitGroup,
    snippets: Vec<(usize, &'a KitSnippet)>,
}

fn normalized_query(query: &str) -> String {
    query.trim().to_lowercase()
}

fn matches_query(value: &str, search: &str) -> bool {
    value.to_lowercase().contains(search)
}

/// Share one filter pass between the left Kit tree and right detail pane.
fn matched_groups<'a>(data: &'a KitCatalog, query: &str) -> Vec<MatchedGroup<'a>> {
    let search = normalized_query(query);
    data.groups
        .iter()
        .enumerate()
        .filter_map(|(group_index, group)| {
            let whole = search.is_empty() || matches_query(&group.name, &search);
            let snippets = group
                .snippets
                .iter()
                .enumerate()
                .filter(|(_, s)| {
                    whole || matches_query(&s.name, &search) || matches_query(&s.symbol, &search)
                })
                .collect::<Vec<_>>();
            let export_match = !whole && group.exports.iter().any(|e| matches_query(e, &search));
            if !whole && snippets.is_empty() && !export_match {
                return None;
            }
            Some(MatchedGroup {
                group_index,
                group,
                snippets,
            })
        })
        .collect()
}

fn selection_in_matches(matched: &[MatchedGroup<'_>], choice: (usize, Option<usize>)) -> bool {
    matched.iter().any(|entry| {
        entry.group_index == choice.0
            && match choice.1 {
                None => true,
                Some(snippet_index) => entry.snippets.iter().any(|(j, _)| *j == snippet_index),
            }
    })
}

fn default_selection(matched: &[MatchedGroup<'_>]) -> Option<(usize, Option<usize>)> {
    matched
        .iter()
        .find_map(|entry| {
            entry
                .snippets
                .first()
                .map(|(j, _)| (entry.group_index, Some(*j)))
        })
        .or_else(|| matched.first().map(|entry| (entry.group_index, None)))
}

fn resolved_selection(
    matched: &[MatchedGroup<'_>],
    selected: Option<(usize, Option<usize>)>,
) -> Option<(usize, Option<usize>)> {
    selected
        .filter(|&choice| selection_in_matches(matched, choice))
        .or_else(|| default_selection(matched))
}

fn group_exports(group: &KitGroup) -> AnyElement {
    view()
        .test_id("kit-exports")
        .w_full()
        .p_2()
        .flex_col()
        .gap_2()
        .child(title(SharedString::from(group.name.clone())))
        .child(note(tr("kit.exports")))
        .child(if group.exports.is_empty() {
            note(tr("kit.no_data")).into_element()
        } else {
            note(SharedString::from(group.exports.join("\n"))).into_element()
        })
        .into_element()
}

fn empty_details_key(data: &KitCatalog, matched: &[MatchedGroup<'_>]) -> &'static str {
    if matched.is_empty() && !kit::loading() {
        if data.groups.is_empty() {
            "kit.sdk"
        } else {
            "kit.no_match"
        }
    } else {
        "kit.select"
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct FilteredFold {
    matched: BTreeSet<usize>,
    open: BTreeSet<usize>,
}

#[derive(Clone, Default, Debug, PartialEq, Eq)]
struct FoldState {
    browsed: BTreeSet<usize>,
    filtered: Option<FilteredFold>,
}

fn expandable_matched_groups(matched: &[MatchedGroup<'_>]) -> BTreeSet<usize> {
    matched
        .iter()
        .filter(|entry| !entry.snippets.is_empty())
        .map(|entry| entry.group_index)
        .collect()
}

impl FoldState {
    fn open_set(&self, raw_query: &str) -> Option<&BTreeSet<usize>> {
        if normalized_query(raw_query).is_empty() {
            Some(&self.browsed)
        } else {
            self.filtered.as_ref().map(|filtered| &filtered.open)
        }
    }

    fn is_open(&self, raw_query: &str, group_index: usize) -> bool {
        self.open_set(raw_query)
            .is_some_and(|open| open.contains(&group_index))
    }

    fn sync_query(&mut self, data: &KitCatalog, raw_query: &str) {
        if normalized_query(raw_query).is_empty() {
            self.filtered = None;
            return;
        }
        let matched = expandable_matched_groups(&matched_groups(data, raw_query));
        let unchanged = self
            .filtered
            .as_ref()
            .is_some_and(|prev| prev.matched == matched);
        if !unchanged {
            self.filtered = Some(FilteredFold {
                open: matched.clone(),
                matched,
            });
        }
    }

    fn toggle(&mut self, raw_query: &str, group_index: usize) {
        let target = if normalized_query(raw_query).is_empty() {
            &mut self.browsed
        } else if let Some(filtered) = &mut self.filtered {
            &mut filtered.open
        } else {
            return;
        };
        if !target.remove(&group_index) {
            target.insert(group_index);
        }
    }

    fn expand_all(&mut self, data: &KitCatalog, raw_query: &str) {
        let matched = expandable_matched_groups(&matched_groups(data, raw_query));
        if normalized_query(raw_query).is_empty() {
            self.browsed = matched;
        } else if let Some(filtered) = &mut self.filtered {
            filtered.open = matched;
        }
    }

    fn collapse_all(&mut self, raw_query: &str) {
        if normalized_query(raw_query).is_empty() {
            self.browsed.clear();
        } else if let Some(filtered) = &mut self.filtered {
            filtered.open.clear();
        }
    }

    fn can_expand_all(&self, data: &KitCatalog, raw_query: &str) -> bool {
        let matched = expandable_matched_groups(&matched_groups(data, raw_query));
        !matched.is_empty()
            && self
                .open_set(raw_query)
                .is_some_and(|open| !matched.is_subset(open))
    }

    fn can_collapse_all(&self, data: &KitCatalog, raw_query: &str) -> bool {
        let matched = expandable_matched_groups(&matched_groups(data, raw_query));
        self.open_set(raw_query)
            .is_some_and(|open| !matched.is_disjoint(open))
    }

    fn reset(&mut self, data: &KitCatalog, raw_query: &str) {
        self.browsed.clear();
        self.filtered = None;
        self.sync_query(data, raw_query);
    }
}

fn tree(query: Signal<String>, fold: Signal<FoldState>, selected: Selected) -> AnyElement {
    let data = kit::catalog();
    let raw_query = query.get();
    let matched = matched_groups(&data, &raw_query);
    let mut tree = view().w_full().flex_col().gap_1();
    let active = resolved_selection(&matched, selected.get());
    let fold_state = fold.get();
    for entry in &matched {
        let i = entry.group_index;
        let group = entry.group;
        let has_children = !entry.snippets.is_empty();
        let visible = has_children && fold_state.is_open(&raw_query, i);
        let icon = if !has_children {
            Lucide::Folder
        } else if visible {
            Lucide::ChevronDown
        } else {
            Lucide::ChevronRight
        };
        tree = tree.child(
            row(
                group.name.clone(),
                icon,
                active == Some((i, None)),
                move || {
                    kit::dismiss();
                    if has_children {
                        fold.update(|f| f.toggle(&query.get_untracked(), i));
                    }
                    selected.set(Some((i, None)));
                },
            )
            .expanded(has_children.then_some(visible))
            .test_id(&format!("kit-group.{i}")),
        );
        if visible {
            for &(j, s) in &entry.snippets {
                tree = tree.child(
                    view().pl_2().w_full().child(
                        row(
                            s.name.clone(),
                            Lucide::Code,
                            active == Some((i, Some(j))),
                            move || {
                                kit::dismiss();
                                selected.set(Some((i, Some(j))));
                            },
                        )
                        .test_id(&format!("kit-snippet.{i}.{j}")),
                    ),
                );
            }
        }
    }
    if matched.is_empty() && !kit::loading() {
        tree = tree.child(note(tr(if data.groups.is_empty() {
            "kit.sdk"
        } else {
            "kit.no_match"
        })));
    }
    tree.into_element()
}

fn details(
    query: Signal<String>,
    selected: Selected,
    purpose: Purpose,
    unified: Signal<bool>,
) -> AnyElement {
    if let Some(p) = kit::preview() {
        return preview(p, unified);
    }
    let data = kit::catalog();
    let raw_query = query.get();
    let matched = matched_groups(&data, &raw_query);
    if let Some((i, j)) = resolved_selection(&matched, selected.get())
        && let Some(group) = data.groups.get(i)
    {
        if let Some(item) = j.and_then(|j| group.snippets.get(j)) {
            return detail(item, purpose);
        }
        return group_exports(group);
    }
    view()
        .test_id("kit-empty")
        .p_2()
        .child(note(tr(empty_details_key(&data, &matched))))
        .into_element()
}

pub(crate) fn undo_button() -> impl IntoElement {
    when(store::can_undo_kit, || {
        icon_button(
            Lucide::Undo2,
            tr("inspection.undo"),
            || false,
            || {
                if store::can_undo_kit() {
                    crate::plugins::app_owner().run(store::undo_plugin_workspace_edit);
                }
            },
        )
        .test_id("kit-undo")
    })
}

fn split(navigation: impl IntoElement, details: impl IntoElement) -> View {
    let initial_width = signal(None::<Points>);
    view()
        .w_full()
        .flex_1()
        .min_h(px(0.))
        .on_layout(move |bounds: &Bounds<Points>| {
            // Seed the initial ratio once. A later change to the dock width
            // should leave the user's tree width alone.
            if initial_width.get_untracked().is_none() && bounds.size.width > px(0.) {
                initial_width.set(Some(px(bounds.size.width.0 * 0.34)));
            }
        })
        .child(
            h_resizable()
                .handle_class("bg-border group-hover:bg-primary group-active:bg-primary")
                .child(
                    resizable_panel()
                        .size(move || initial_width.get())
                        .min_size(px(106.))
                        .child(navigation),
                )
                .child(resizable_panel().min_size(px(156.)).child(details)),
        )
}

pub(crate) fn panel() -> impl IntoElement {
    let query = signal(String::new());
    let fold = signal(FoldState::default());
    let selected = signal(None::<(usize, Option<usize>)>);
    let purpose = signal(None);
    let unified = signal(false);
    let reset = move || {
        selected.set(None);
        fold.update(|f| f.reset(&kit::catalog(), &query.get_untracked()));
        purpose.set(None);
    };
    kit::watch_catalog(reset);
    effect(move || {
        let data = kit::catalog();
        fold.update(|f| f.sync_query(&data, &query.get_untracked()));
    });
    view()
        .w_full()
        .h_full()
        .min_w(px(0.))
        .min_h(px(0.))
        .flex_col()
        .child(
            super::on_header_double_click(
                view()
                    .h(move || {
                        px(if crate::theme::display::compact_mode() {
                            30.0
                        } else {
                            36.0
                        })
                    })
                    .w_full()
                    .px_2()
                    .flex_row()
                    .items_center(),
            )
            .child(tool_title(Lucide::Puzzle, tr("kit.title")).flex_1())
            .child(undo_button())
            .child(
                icon_button(
                    Lucide::ChevronsUpDown,
                    tr("kit.expand"),
                    || false,
                    move || fold.update(|f| f.expand_all(&kit::catalog(), &query.get_untracked())),
                )
                .test_id("kit-expand-all")
                .disabled(move || !fold.with(|f| f.can_expand_all(&kit::catalog(), &query.get()))),
            )
            .child(
                icon_button(
                    Lucide::ChevronsDownUp,
                    tr("kit.collapse"),
                    || false,
                    move || fold.update(|f| f.collapse_all(&query.get_untracked())),
                )
                .test_id("kit-collapse-all")
                .disabled(move || {
                    !fold.with(|f| f.can_collapse_all(&kit::catalog(), &query.get()))
                }),
            )
            .child(icon_button(
                Lucide::RefreshCw,
                tr("kit.refresh"),
                || false,
                move || {
                    reset();
                    kit::dismiss();
                    kit::load();
                },
            ))
            .child(icon_button(
                Lucide::Minus,
                tr("explorer.hide_right_panel"),
                || false,
                store::toggle_right_panel,
            )),
        )
        .child(dynamic(|| {
            let msg = if kit::busy() {
                Some(nsh_core::t!("kit.loading"))
            } else {
                kit::notice()
            };
            msg.map(|s| note(SharedString::from(s)).into_element())
                .into_iter()
                .collect::<Vec<_>>()
        }))
        .child(split(
            view()
                .test_id("kit-navigation")
                .size_full()
                .flex_col()
                .gap_1()
                .px_1()
                .child(
                    text_field()
                        .w_full()
                        .test_id("kit-search")
                        .placeholder(tr_string("kit.search"))
                        .value(move || query.get())
                        .on_change(move |s: &str| {
                            query.set(s.into());
                            fold.update(|f| f.sync_query(&kit::catalog(), s));
                            selected.set(None);
                            kit::dismiss();
                        }),
                )
                .child(
                    scroll()
                        .w_full()
                        .flex_1()
                        .min_h(px(0.))
                        .child(dynamic(move || vec![tree(query, fold, selected)])),
                ),
            scroll()
                .test_id("kit-details")
                .size_full()
                .child(dynamic(move || {
                    vec![details(query, selected, purpose, unified)]
                })),
        ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use nsh_core::geometry::point;
    use nsh_core::platform::{ColorScheme, Idiom, Os};
    use nsh_engine::{EngineConfig, Size};
    use nsh_testing::Headless;

    fn test_catalog() -> KitCatalog {
        KitCatalog {
            groups: vec![
                KitGroup {
                    name: "PartnerKit".into(),
                    exports: vec!["Network".into(), "NetworkStatus".into()],
                    snippets: vec![],
                    ..Default::default()
                },
                KitGroup {
                    name: "LocationKit".into(),
                    exports: vec!["geoLocationManager".into(), "ExtraLocationApi".into()],
                    snippets: vec![KitSnippet {
                        kit: "LocationKit".into(),
                        name: "getCurrentLocation".into(),
                        symbol: "geoLocationManager".into(),
                        member: "getCurrentLocation".into(),
                        code: "private async readLocation(): Promise<geoLocationManager.Location> {\n  return geoLocationManager.getCurrentLocation()\n}".into(),
                        since: 12,
                        devices: vec!["phone".into()],
                        permissions: vec!["ohos.permission.APPROXIMATELY_LOCATION".into()],
                        syscap: "SystemCapability.Location.Location.Core".into(),
                        ..Default::default()
                    }],
                    ..Default::default()
                },
                KitGroup {
                    name: "ArkUI".into(),
                    exports: vec!["Component".into()],
                    snippets: vec![KitSnippet {
                        kit: "ArkUI".into(),
                        name: "ListItemComponent".into(),
                        code: "List() { ListItem() {} }".into(),
                        component: true,
                        since: 12,
                        ..Default::default()
                    }],
                    ..Default::default()
                },
                KitGroup {
                    name: "EmptyKit".into(),
                    exports: vec![],
                    snippets: vec![],
                    ..Default::default()
                },
            ],
            ..Default::default()
        }
    }

    #[component]
    fn Harness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        panel()
    }

    #[component]
    fn SearchHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        store::seed_plugin_editor();
        kit::seed_catalog(test_catalog());
        panel()
    }

    fn start_search_harness(scheme: ColorScheme) -> Headless {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<SearchHarness>());
        config.environment.os = Os::MacOs;
        config.environment.idiom = Idiom::Desktop;
        config.environment.color_scheme = scheme;
        config.viewport = Size::new(px(900.), px(640.));
        Headless::start(config).expect("kit search harness")
    }

    fn set_query(app: &mut Headless, q: &str) -> Result<(), String> {
        app.clear("id:kit-search")?;
        if !q.is_empty() {
            app.type_text("id:kit-search", q)?;
        }
        Ok(())
    }

    #[test]
    fn matching_and_selection_handle_symbols_snippets_groups_exports_and_whitespace() {
        let catalog = test_catalog();

        assert_eq!(
            normalized_query("  geoLocationManager \t "),
            "geolocationmanager"
        );

        let by_symbol = matched_groups(&catalog, "  geoLocationManager  ");
        assert_eq!(by_symbol.len(), 1);
        assert_eq!(by_symbol[0].group.name, "LocationKit");
        assert_eq!(by_symbol[0].snippets.len(), 1);
        assert_eq!(resolved_selection(&by_symbol, None), Some((1, Some(0))));

        let by_snippet = matched_groups(&catalog, " getCurrentLocation ");
        assert_eq!(by_snippet.len(), 1);
        assert_eq!(resolved_selection(&by_snippet, None), Some((1, Some(0))));

        let by_group = matched_groups(&catalog, " LocationKit ");
        assert_eq!(by_group.len(), 1);
        assert_eq!(resolved_selection(&by_group, None), Some((1, Some(0))));

        let by_export_group = matched_groups(&catalog, " PartnerKit ");
        assert_eq!(by_export_group.len(), 1);
        assert_eq!(by_export_group[0].group.name, "PartnerKit");
        assert_eq!(resolved_selection(&by_export_group, None), Some((0, None)));

        let by_export_symbol = matched_groups(&catalog, " networkstatus ");
        assert_eq!(by_export_symbol.len(), 1);
        assert_eq!(by_export_symbol[0].group.name, "PartnerKit");
        assert_eq!(resolved_selection(&by_export_symbol, None), Some((0, None)));

        let by_untemplated_export = matched_groups(&catalog, " ExtraLocationApi ");
        assert_eq!(by_untemplated_export.len(), 1);
        assert!(by_untemplated_export[0].snippets.is_empty());
        assert_eq!(
            resolved_selection(&by_untemplated_export, None),
            Some((1, None))
        );

        let blank = matched_groups(&catalog, "   ");
        assert_eq!(blank.len(), 4);
        assert_eq!(resolved_selection(&blank, None), Some((1, Some(0))));
        assert_eq!(resolved_selection(&blank, Some((0, None))), Some((0, None)));

        // Stale manual selection falls back to the current matched list.
        assert_eq!(
            resolved_selection(&by_symbol, Some((2, Some(0)))),
            Some((1, Some(0)))
        );

        let missing = matched_groups(&catalog, "does_not_exist");
        assert!(missing.is_empty());
        assert_eq!(resolved_selection(&missing, None), None);
    }

    #[test]
    fn search_by_symbol_snippet_group_and_whitespace_keeps_tree_and_details_aligned()
    -> Result<(), String> {
        for scheme in [ColorScheme::Light, ColorScheme::Dark] {
            let mut app = start_search_harness(scheme);
            app.wait_for("id:kit-search")?;
            app.wait_for("id:kit-snippet-detail")?;

            // Symbol search ("geoLocationManager") differs from snippet name ("getCurrentLocation").
            set_query(&mut app, "geoLocationManager")?;
            app.wait_for("id:kit-snippet.1.0")?;
            app.wait_for("id:kit-snippet-detail")?;
            assert!(app.screen().selected("id:kit-snippet.1.0")?);
            assert!(!app.screen().matches("id:kit-group.0")?);
            assert!(!app.shows("Select a kit or a snippet"));
            assert!(app.shows("@kit.LocationKit"));
            assert!(app.shows("ohos.permission.APPROXIMATELY_LOCATION"));

            // Surrounding whitespace must match identically across tree and details.
            set_query(&mut app, "  geoLocationManager  ")?;
            app.wait_for("id:kit-snippet.1.0")?;
            app.wait_for("id:kit-snippet-detail")?;
            assert!(app.screen().selected("id:kit-snippet.1.0")?);
            assert!(app.shows("@kit.LocationKit"));

            // Snippet name search with spaces.
            set_query(&mut app, " getCurrentLocation ")?;
            app.wait_for("id:kit-snippet.1.0")?;
            app.wait_for("id:kit-snippet-detail")?;
            assert!(app.screen().selected("id:kit-snippet.1.0")?);
            assert!(!app.screen().matches("id:kit-group.2")?);

            // Group name search with spaces.
            set_query(&mut app, " ArkUI ")?;
            app.wait_for("id:kit-snippet.2.0")?;
            app.wait_for("id:kit-snippet-detail")?;
            assert!(app.screen().selected("id:kit-snippet.2.0")?);
            assert!(app.shows("@kit.ArkUI"));

            // Unmatched query clears detail to empty state instead of stale selection/prompt.
            set_query(&mut app, "no_matching_kit_api")?;
            app.wait_for("id:kit-empty")?;
            assert!(!app.screen().matches("id:kit-group.1")?);
            assert!(app.shows("No matching entries"));
            assert!(!app.shows("Select a kit or a snippet"));
        }
        Ok(())
    }

    #[test]
    fn export_only_groups_remain_inspectable_via_search_click_and_keyboard() -> Result<(), String> {
        let mut app = start_search_harness(ColorScheme::Dark);
        app.wait_for("id:kit-search")?;
        app.wait_for("id:kit-group.0")?;

        // Exported symbol search for a snippetless group immediately shows its Exported APIs.
        set_query(&mut app, "  NetworkStatus  ")?;
        app.wait_for("id:kit-exports")?;
        assert!(app.screen().selected("id:kit-group.0")?);
        assert!(!app.screen().matches("id:kit-group.1")?);
        assert!(app.shows("Exported APIs"));
        assert!(app.shows("Network\nNetworkStatus"));
        assert!(!app.shows("Select a kit or a snippet"));

        // Export-only group name search also opens Exported APIs directly.
        set_query(&mut app, " PartnerKit ")?;
        app.wait_for("id:kit-exports")?;
        assert!(app.screen().selected("id:kit-group.0")?);
        assert!(app.shows("Network\nNetworkStatus"));

        // Clearing search returns to full tree; keyboard Tab + Enter activates export-only group.
        set_query(&mut app, "")?;
        app.wait_for("id:kit-snippet-detail")?;
        app.press_key("tab")?;
        app.press_key("enter")?;
        app.wait_for("id:kit-exports")?;
        assert!(app.screen().selected("id:kit-group.0")?);

        // An exportless, snippetless group explicitly displays No data under Exported APIs.
        app.press("id:kit-group.3")?;
        app.wait_for("id:kit-exports")?;
        assert!(app.screen().selected("id:kit-group.3")?);
        assert!(app.shows("Exported APIs"));
        assert!(app.shows("No data"));
        Ok(())
    }

    #[test]
    fn kit_tree_keeps_its_dragged_width_when_the_dock_grows() -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<Harness>());
        config.viewport = Size::new(px(560.), px(410.));
        let mut app = Headless::start(config).unwrap();
        app.wait_for("role:adjustable")?;
        let width = |app: &Headless| -> Result<Points, String> {
            Ok(app
                .screen()
                .layout("id:kit-navigation")?
                .unwrap()
                .bounds
                .size
                .width)
        };
        let before = width(&app)?;
        app.drag(
            "role:adjustable",
            point(px(46.), px(0.)),
            Default::default(),
        )?;
        let after = width(&app)?;
        assert!(after > before);
        app.set_viewport(Size::new(px(780.), px(410.)))?;
        assert_eq!(width(&app)?, after);
        assert!(!app.screen().layout("id:kit-details")?.unwrap().clipped);
        Ok(())
    }

    #[test]
    fn fold_state_isolates_search_toggles_and_restores_pre_search_expansion() {
        let catalog = test_catalog();
        let mut fold = FoldState::default();

        // Pre-search browsing expands only LocationKit (1).
        fold.toggle("", 1);
        assert!(fold.is_open("", 1));
        assert!(!fold.is_open("", 2));
        assert!(fold.can_expand_all(&catalog, ""));
        assert!(fold.can_collapse_all(&catalog, ""));

        // Entering search auto-expands matching ArkUI (2) while keeping pre-search state.
        fold.sync_query(&catalog, "ArkUI");
        assert!(fold.is_open("ArkUI", 2));
        assert!(!fold.can_expand_all(&catalog, "ArkUI"));
        assert!(fold.can_collapse_all(&catalog, "ArkUI"));

        // Single-group toggle and Collapse All / Expand All act immediately during search.
        fold.toggle("ArkUI", 2);
        assert!(!fold.is_open("ArkUI", 2));
        assert!(fold.can_expand_all(&catalog, "ArkUI"));
        assert!(!fold.can_collapse_all(&catalog, "ArkUI"));

        // Whitespace edit keeping the same matched groups preserves the collapsed state.
        fold.sync_query(&catalog, "  ArkUI  ");
        assert!(!fold.is_open("  ArkUI  ", 2));

        fold.expand_all(&catalog, "ArkUI");
        assert!(fold.is_open("ArkUI", 2));
        fold.collapse_all("ArkUI");
        assert!(!fold.is_open("ArkUI", 2));

        // Switching query to another group seeds expansion for the newly matched group.
        fold.sync_query(&catalog, "LocationKit");
        assert!(fold.is_open("LocationKit", 1));

        // Clearing search restores the untouched pre-search state cleanly.
        fold.sync_query(&catalog, "");
        assert!(fold.is_open("", 1));
        assert!(!fold.is_open("", 2));
    }

    #[test]
    fn search_collapse_expand_actions_respond_immediately_and_restore_pre_search_tree()
    -> Result<(), String> {
        let gone = std::time::Duration::from_secs(1);
        let mut active_bgs = Vec::new();
        for scheme in [ColorScheme::Light, ColorScheme::Dark] {
            let mut app = start_search_harness(scheme);
            app.wait_for("id:kit-search")?;
            app.wait_for("id:kit-group.1")?;
            assert!(app.screen().enabled("id:kit-expand-all")?);
            assert!(!app.screen().enabled("id:kit-collapse-all")?);

            // Pre-search: expand LocationKit (1) and leave ArkUI (2) collapsed.
            app.press("id:kit-group.1")?;
            app.wait_for("id:kit-snippet.1.0")?;
            assert!(!app.screen().matches("id:kit-snippet.2.0")?);
            assert!(app.screen().enabled("id:kit-collapse-all")?);
            assert!(app.screen().enabled("id:kit-expand-all")?);

            let active_bg = app
                .screen()
                .view_style("id:kit-group.1")?
                .unwrap()
                .background_color;
            assert!(active_bg.is_some());
            active_bgs.push(active_bg);

            // Searching ArkUI auto-expands ArkUI immediately.
            set_query(&mut app, "ArkUI")?;
            app.wait_for("id:kit-snippet.2.0")?;
            assert!(app.screen().enabled("id:kit-collapse-all")?);
            assert!(!app.screen().enabled("id:kit-expand-all")?);

            // Single-group click collapses ArkUI immediately while search stays active.
            app.press("id:kit-group.2")?;
            app.wait_for_gone("id:kit-snippet.2.0", gone)?;
            assert!(app.screen().matches("id:kit-group.2")?);
            assert!(!app.screen().enabled("id:kit-collapse-all")?);
            assert!(app.screen().enabled("id:kit-expand-all")?);

            // Clicking the single group again expands ArkUI immediately while filtered.
            app.press("id:kit-group.2")?;
            app.wait_for("id:kit-snippet.2.0")?;
            assert!(app.screen().enabled("id:kit-collapse-all")?);
            assert!(!app.screen().enabled("id:kit-expand-all")?);

            // Collapse All and Expand All respond immediately during search.
            app.press("id:kit-collapse-all")?;
            app.wait_for_gone("id:kit-snippet.2.0", gone)?;
            assert!(!app.screen().enabled("id:kit-collapse-all")?);
            assert!(app.screen().enabled("id:kit-expand-all")?);

            app.press("id:kit-expand-all")?;
            app.wait_for("id:kit-snippet.2.0")?;
            assert!(app.screen().enabled("id:kit-collapse-all")?);
            assert!(!app.screen().enabled("id:kit-expand-all")?);

            // Collapse during search, then clear search: pre-search tree restores cleanly.
            app.press("id:kit-collapse-all")?;
            app.wait_for_gone("id:kit-snippet.2.0", gone)?;
            set_query(&mut app, "")?;
            app.wait_for("id:kit-snippet.1.0")?;
            assert!(!app.screen().matches("id:kit-snippet.2.0")?);
            assert!(app.screen().enabled("id:kit-collapse-all")?);
            assert!(app.screen().enabled("id:kit-expand-all")?);
        }
        assert_ne!(active_bgs[0], active_bgs[1]);
        Ok(())
    }
}
