//! String editor entry point and module-wide table presentation.
use std::collections::BTreeSet;
use std::path::Path;

use super::*;
use crate::controls::{config_menu, icon_menu_radio_action};
use open_deveco_core::ResourceTableRow;

#[cfg(test)]
#[derive(Clone, Default)]
struct Hidden(BTreeSet<PathBuf>);

#[cfg(test)]
pub(in crate::windows::resources) fn clear_hidden() {
    crate::projects::local::<Hidden>().set(Hidden::default());
}

#[cfg(test)]
fn source(path: &Path) -> Option<&Path> {
    if !path.ends_with("element/string.json") && !path.ends_with("element/string.json5") {
        return None;
    }
    let dir = path.ancestors().nth(2)?;
    if matches!(dir.file_name()?.to_str()?, "rawfile" | "resfile") {
        return None;
    }
    let root = dir.parent()?;
    (root.ends_with("resources")
        && (root.ends_with("AppScope/resources") || root.ancestors().nth(2)?.ends_with("src")))
    .then_some(root)
}

#[cfg(test)]
pub(crate) fn notice(path: Option<&Path>, split: bool) -> Option<AnyElement> {
    let path = path?;
    let directory = source(path)?.to_owned();
    let path = path.to_owned();
    let hidden = crate::projects::local::<Hidden>();
    let check = path.clone();
    Some(
        when(
            move || !hidden.with(|s| s.0.contains(&check)),
            move || {
                let directory = directory.clone();
                let path = path.clone();
                view()
                    .w_full()
                    .px_3()
                    .py_1()
                    .flex_row()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .border_b_1()
                    .border_color(|| theme().border)
                    .bg(|| theme().accent.opacity(0.55))
                    .child(text(tr("string_editor.notice")).text_size(px(12.)))
                    .child(
                        button()
                            .test_id("string-editor.open")
                            .disabled(is_open)
                            .disabled_style(|s| s.opacity(0.5))
                            .on_press(move || tabs::open(split, directory.clone()))
                            .child(
                                text(tr("string_editor.open"))
                                    .text_size(px(12.))
                                    .text_color(|| theme().ring),
                            ),
                    )
                    .child(
                        button()
                            .test_id("string-editor.hide")
                            .on_press(move || {
                                hidden.update(|s| {
                                    s.0.insert(path.clone());
                                })
                            })
                            .child(
                                text(tr("string_editor.hide"))
                                    .text_size(px(12.))
                                    .text_color(|| theme().ring),
                            ),
                    )
            },
        )
        .into_element(),
    )
}

pub(super) fn module(directory: &Path) -> &Path {
    if directory.ends_with("AppScope/resources") {
        directory.parent().unwrap_or(directory)
    } else {
        directory.ancestors().nth(3).unwrap_or(directory)
    }
}

pub(super) fn folder(directory: &Path) -> String {
    directory
        .strip_prefix(module(directory))
        .unwrap_or(directory)
        .to_string_lossy()
        .replace('\\', "/")
}

pub(super) fn title() -> String {
    state().with(|s| {
        if let (Some(_), Some(dir)) = (&s.strings, &s.directory) {
            let name = module(dir)
                .file_name()
                .unwrap_or_default()
                .to_string_lossy();
            format!("{}({name})", nsh_core::t!("string_editor.title"))
        } else {
            nsh_core::t!("media.table_title")
        }
    })
}

#[derive(Clone, Default)]
pub(super) struct Options {
    siblings: Vec<ResourceTable>,
    qualifiers: Vec<String>,
    selected: Option<String>,
    // No sort is applied until a header is pressed.
    by_folder: Option<bool>,
    descending: bool,
    name: Option<String>,
}

impl Options {
    pub(super) fn loaded(&mut self, table: &ResourceTable, siblings: Vec<ResourceTable>) {
        self.siblings = siblings;
        self.qualifiers = std::iter::once(table)
            .chain(&self.siblings)
            .flat_map(|t| t.qualifiers.iter().cloned())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        self.qualifiers.sort_by_key(|q| q != "base");
        self.selected = self.selected.take().filter(|q| self.qualifiers.contains(q));
    }

    pub(super) fn clear_filters(&mut self) {
        self.selected = None;
        self.name = None;
    }
}

pub(super) struct Grid {
    pub rows: Vec<(PathBuf, ResourceTableRow)>,
    pub qualifiers: Vec<String>,
    pub is_strings: bool,
    pub filtered: bool,
}

pub(super) fn grid(s: &MatrixState) -> Option<Grid> {
    let table = s.table.as_ref()?;
    let query = s.filter.trim().to_lowercase();
    let opt = s.strings.as_ref();
    let name = opt
        .and_then(|o| o.name.as_deref())
        .unwrap_or_default()
        .trim()
        .to_lowercase();
    let qualifiers = if let Some(o) = opt {
        o.qualifiers
            .iter()
            .filter(|q| *q == "base" || o.selected.as_ref().is_none_or(|sel| *q == sel))
            .cloned()
            .collect()
    } else {
        table.qualifiers.clone()
    };
    let mut rows = Vec::new();
    let mut count = 0;
    for t in std::iter::once(table).chain(opt.into_iter().flat_map(|o| &o.siblings)) {
        count += t.rows.len();
        for row in &t.rows {
            if !name.is_empty() && !row.name.to_lowercase().contains(&name) {
                continue;
            }
            if query.is_empty()
                || row.name.to_lowercase().contains(&query)
                || row.cells.iter().any(|cell| {
                    qualifiers.contains(&cell.qualifier)
                        && cell
                            .value
                            .as_ref()
                            .is_some_and(|s| s.to_lowercase().contains(&query))
                })
            {
                rows.push((t.directory.clone(), row.clone()));
            }
        }
    }
    if let Some(o) = opt
        && let Some(by_folder) = o.by_folder
    {
        rows.sort_by(|(a, x), (b, y)| {
            let order = if by_folder {
                a.cmp(b).then_with(|| x.name.cmp(&y.name))
            } else {
                x.name.cmp(&y.name).then_with(|| a.cmp(b))
            };
            if o.descending { order.reverse() } else { order }
        });
    }
    Some(Grid {
        filtered: count > 0 && rows.is_empty(),
        rows,
        qualifiers,
        is_strings: opt.is_some(),
    })
}

fn update(change: impl FnOnce(&mut Options)) {
    state().update(|s| {
        if let Some(o) = &mut s.strings {
            change(o)
        }
    })
}

fn qualifier_menu() -> impl IntoElement {
    let choices = computed(|| {
        state().with(|s| {
            s.strings
                .as_ref()
                .map(|o| o.qualifiers.clone())
                .unwrap_or_default()
        })
    });
    dynamic(move || {
        let items = std::iter::once(None)
            .chain(choices.get().into_iter().filter(|q| q != "base").map(Some))
            .map(|value| {
                let choice = value.clone();
                let label = value
                    .clone()
                    .map_or_else(tr("string_editor.all"), SharedString::from);
                icon_menu_radio_action(
                    move || {
                        state().with(|s| s.strings.as_ref().is_some_and(|o| o.selected == choice))
                    },
                    label,
                    move || {
                        if !locked() {
                            clear_selection();
                            update(|o| o.selected = value.clone())
                        }
                    },
                )
                .disabled(locked)
                .into_element()
            })
            .collect();
        config_menu(
            Lucide::ListFilter,
            || {
                state().with(|s| {
                    s.strings
                        .as_ref()
                        .and_then(|o| o.selected.clone())
                        .map_or_else(tr("string_editor.all"), SharedString::from)
                })
            },
            || px(250.),
            items,
        )
    })
}

#[derive(Clone, Default)]
pub(super) struct Selected(Option<EditCell>);

fn selection() -> Signal<Selected> {
    tabs::session()
        .map(|t| t.selected)
        .unwrap_or_else(crate::projects::local)
}

pub(super) fn clear_selection() {
    close_filter();
    selection().set(Selected::default());
}

fn full_value() -> String {
    editing_signal()
        .with(|edit| edit.as_ref().map(|v| v.value.clone()))
        .unwrap_or_else(|| {
            selection().with(|v| v.0.as_ref().map(|e| e.value.clone()).unwrap_or_default())
        })
}

pub(super) fn toolbar() -> View {
    // Keep the popup anchor outside the filtered rows. Typing rebuilds the
    // table and should not dispose or blur the search input.
    let anchor = element_ref();
    view()
        .relative()
        .w_full()
        .flex_col()
        .px_2()
        .py_1()
        .gap_1()
        .child(
            view()
                .w_full()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap_1()
                .child(tools::add(false))
                .child(tools::add(true))
                .child(super::refresh_button())
                .child(qualifier_menu())
                .child(
                    view()
                        .test_id("string-editor.full-value")
                        .focusable(true)
                        .focus(|s| s.border_color(|| theme().ring))
                        .flex_1()
                        .min_w(px(100.))
                        .h(px(30.))
                        .rounded(px(4.))
                        .bg(|| theme().background)
                        .border_1()
                        .border_color(|| theme().input)
                        .hover(|s| s.border_color(|| theme().ring.opacity(0.65)))
                        .child(
                            scroll().horizontal().w_full().h_full().child(
                                view()
                                    .selectable(true)
                                    .h_full()
                                    .justify_center()
                                    .px_2()
                                    .child(text(full_value).text_size(px(13.))),
                            ),
                        ),
                )
                .child(when(busy, || {
                    crate::controls::spinner_icon(15., || color(theme().ring))
                })),
        )
        .child(
            view()
                .absolute()
                .size(px(1.))
                .left(px(115.))
                .bottom(px(-30.))
                .element_ref(&anchor),
        )
        .child(when(name_filter, move || {
            crate::controls::popup(Placement::Bottom)
                .default_open(true)
                .anchor(anchor)
                .on_close(close_filter)
                .trigger(view().absolute().size(px(1.)))
                .child(
                    view()
                        .w(px(230.))
                        .p_1()
                        .flex_row()
                        .items_center()
                        .child(
                            text_field()
                                .test_id("string-editor.name-filter")
                                .auto_focus(true)
                                .flex_1()
                                .min_w(px(0.))
                                .placeholder(tr_string("string_editor.search_name"))
                                .disabled(locked)
                                .value(|| draft().with(|s| s.0.clone().unwrap_or_default()))
                                .on_change(|v: &str| draft().set(NameDraft(Some(v.into()))))
                                .on_submit(|v: &str| {
                                    let value = v.trim().to_owned();
                                    update(|o| o.name = (!value.is_empty()).then_some(value));
                                    close_filter()
                                }),
                        )
                        .child(
                            icon_button(
                                Lucide::X,
                                tr("modals.cancel"),
                                || false,
                                || draft().set(NameDraft(Some(String::new()))),
                            )
                            .test_id("string-editor.clear-name"),
                        ),
                )
        }))
}

#[derive(Clone, Default)]
pub(super) struct NameDraft(Option<String>);
fn draft() -> Signal<NameDraft> {
    tabs::session()
        .map(|t| t.name)
        .unwrap_or_else(crate::projects::local)
}
pub(super) fn name_filter() -> bool {
    draft().with(|d| d.0.is_some())
}
pub(super) fn close_filter() {
    draft().set(NameDraft::default())
}
pub(super) const FOLDER: f32 = 174.;
pub(super) fn folder_cell(directory: &Path) -> View {
    let label = folder(directory);
    view()
        .w(px(FOLDER))
        .flex_shrink_0()
        .border_l_1()
        .border_color(|| theme().border)
        .px_2()
        .py_1()
        .tooltip(hint_tooltip(SharedString::from(label.clone())))
        .child(text(label).truncate().text_size(px(12.)))
}

pub(super) fn editable_value(
    directory: PathBuf,
    name: String,
    cell: ResourceTableCell,
    value: String,
) -> View {
    let anchor = element_ref();
    let id = format!(
        "string-editor.value:{}:{name}:{}",
        folder(&directory),
        cell.qualifier
    );
    let selected = selection();
    let entry = EditCell {
        directory: directory.clone(),
        name: name.clone(),
        qualifier: cell.qualifier.clone(),
        value: value.clone(),
        expected: Some(value.clone()),
        file_path: cell.file_path.clone(),
    };
    let current = entry.clone();
    let is_selected = current.clone();
    let enter_dir = directory.clone();
    let enter_name = name.clone();
    let enter_cell = cell.clone();
    view()
        .min_w(px(0.))
        .flex_1()
        .h(px(26.))
        .rounded(px(3.))
        .px_1()
        .hover(move |s| {
            let is_selected = is_selected.clone();
            s.bg(move || {
                if selected.with(|s| s.0.as_ref() == Some(&is_selected)) {
                    theme().ring.opacity(0.22)
                } else {
                    theme().accent.opacity(0.45)
                }
            })
        })
        .style_when(
            move || selected.with(|s| s.0.as_ref() == Some(&current)),
            |s| s.bg(|| theme().ring.opacity(0.15)),
        )
        .justify_center()
        .element_ref(&anchor)
        .test_id(&id)
        .accessible(true)
        .label(value.clone())
        .tooltip(hint_tooltip(SharedString::from(value.clone())))
        .focusable(true)
        .cursor_pointer()
        .focus(|s| s.bg(|| theme().sidebar_accent))
        .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
        .on_key_down(move |event: &nsh_core::KeyEvent| {
            if !locked() && matches!(event.key.as_ref(), "Enter" | "enter") {
                start_edit(
                    enter_dir.clone(),
                    &enter_name,
                    &enter_cell.qualifier,
                    Some(&enter_cell),
                );
            }
        })
        .on_press(move |event: &PressEvent| {
            if locked() {
                return;
            }
            selected.set(Selected(Some(entry.clone())));
            if event.clicks == 1 {
                anchor.focus();
            } else {
                start_edit(directory.clone(), &name, &cell.qualifier, Some(&cell));
            }
        })
        .child(
            text(value)
                .truncate()
                .text_size(px(12.))
                .text_color(|| theme().foreground),
        )
}

pub(super) fn heading(by_folder: bool) -> View {
    let (label, width, id) = if by_folder {
        ("string_editor.folder", FOLDER, "string-editor.folder")
    } else {
        ("string_editor.name", 140., "string-editor.name")
    };
    let icon = state().with_untracked(|s| match &s.strings {
        Some(o) if o.by_folder == Some(by_folder) => {
            if o.descending {
                Lucide::ArrowDown
            } else {
                Lucide::ArrowUp
            }
        }
        _ => Lucide::ChevronsUpDown,
    });
    view()
        .w(px(width))
        .flex_shrink_0()
        .px_1()
        .style_when(
            move || by_folder,
            |s| s.border_l_1().border_color(|| theme().border),
        )
        .flex_row()
        .items_center()
        .child(
            button()
                .test_id(id)
                .flex_1()
                .min_w(px(0.))
                .px_1()
                .h(px(30.))
                .rounded(px(4.))
                .flex_row()
                .items_center()
                .gap_1()
                .cursor_pointer()
                .disabled(locked)
                .disabled_style(|s| s.opacity(0.45))
                .hover(|s| s.bg(|| theme().accent))
                .tooltip(hint_tooltip(tr(label)))
                .on_press(move || {
                    update(|o| {
                        o.descending = o.by_folder == Some(by_folder) && !o.descending;
                        o.by_folder = Some(by_folder);
                    })
                })
                .child(
                    text(tr(label))
                        .min_w(px(0.))
                        .truncate()
                        .text_size(px(12.))
                        .font_weight(FontWeight::SEMIBOLD),
                )
                .child(crate::controls::lucide_icon(icon, 13., || {
                    color(theme().muted_foreground)
                })),
        )
        .when(!by_folder, |v| {
            v.child(
                icon_button(
                    Lucide::Search,
                    tr("string_editor.search_name"),
                    || {
                        name_filter()
                            || state()
                                .with(|s| s.strings.as_ref().is_some_and(|o| o.name.is_some()))
                    },
                    || {
                        if name_filter() {
                            close_filter()
                        } else {
                            let name = state().with_untracked(|s| {
                                s.strings
                                    .as_ref()
                                    .and_then(|o| o.name.clone())
                                    .unwrap_or_default()
                            });
                            draft().set(NameDraft(Some(name)));
                        }
                    },
                )
                .test_id("string-editor.filter-name")
                .disabled(locked),
            )
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn notice_only_targets_string_resources_and_keeps_the_source_set() {
        for file in [
            "entry/src/main/resources/base/element/color.json",
            "entry/src/ohosTest/resources/resfile/element/string.json",
            "entry/src/main/resources/rawfile/element/string.json",
            "entry/src/main/element/string.json",
            "entry/resources/base/element/string.json",
        ] {
            assert!(source(Path::new(file)).is_none(), "{file}");
        }
        let dir = source(Path::new(
            "entry/src/ohosTest/resources/zh_CN/element/string.json5",
        ))
        .unwrap();
        assert_eq!(module(dir), Path::new("entry"));
        assert_eq!(folder(dir), "src/ohosTest/resources");
        assert_eq!(
            module(Path::new("AppScope/resources")),
            Path::new("AppScope")
        );
    }

    fn fixture(set: &str, name: &str, qualifier: &str, value: &str) -> ResourceTable {
        ResourceTable {
            directory: PathBuf::from(format!("/demo/entry/src/{set}/resources")),
            kind: "string".into(),
            qualifiers: vec!["base".into(), qualifier.into()],
            rows: vec![ResourceTableRow {
                name: name.to_owned(),
                cells: vec![ResourceTableCell {
                    qualifier: qualifier.to_owned(),
                    value: Some(value.into()),
                    file_path: None,
                    line: 1,
                }],
            }],
        }
    }

    #[test]
    fn name_search_intersects_visible_translations_and_source_set_order() {
        let main = fixture("main", "title", "zh_CN", "标题");
        let demo = fixture("demo", "welcome", "en_US", "Welcome");
        let mut options = Options::default();
        options.loaded(&main, vec![demo]);
        let mut s = MatrixState {
            table: Some(main),
            strings: Some(options),
            ..Default::default()
        };
        let grid1 = grid(&s).unwrap();
        assert_eq!(grid1.qualifiers, ["base", "en_US", "zh_CN"]);
        assert_eq!(grid1.rows[0].1.name, "title");
        s.strings.as_mut().unwrap().by_folder = Some(true);
        assert_eq!(grid(&s).unwrap().rows[0].1.name, "welcome");
        s.strings.as_mut().unwrap().descending = true;
        assert_eq!(grid(&s).unwrap().rows[0].1.name, "title");
        s.filter = "标题".into();
        s.strings.as_mut().unwrap().selected = Some("en_US".into());
        let empty = grid(&s).unwrap();
        assert_eq!(empty.qualifiers, ["base", "en_US"]);
        assert!(empty.filtered);
        s.strings.as_mut().unwrap().selected = Some("zh_CN".into());
        s.strings.as_mut().unwrap().name = Some("TIT".into());
        let found = grid(&s).unwrap();
        assert_eq!(found.rows.len(), 1);
        assert_eq!(folder(&found.rows[0].0), "src/main/resources");
        s.strings.as_mut().unwrap().name = Some("welcome".into());
        assert!(grid(&s).unwrap().filtered);
    }
}
