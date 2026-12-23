use crate::{
    controls::{
        labeled_checkbox, lucide_icon, menu_action, modal_layer, modal_shell, option_checkbox,
        popup_menu, primary_button, secondary_button, select_trigger, text_field,
    },
    i18n::tr,
    icons::Lucide,
    store::cpp::{self, Dialog, read, update},
};
use nsh_base::{button, theme};
use nsh_core::prelude::*;
use open_deveco_core::cpp::{CppClassTemplate, FileKind, Generate};

fn row(key: &'static str, field: impl IntoElement) -> View {
    view()
        .w_full()
        .flex_row()
        .items_center()
        .gap_2()
        .child(text(tr(key)).text_size(px(13.)).w(px(106.)))
        .child(view().flex_1().min_w(px(0.)).child(field))
}

fn template<T: Default>(f: impl FnOnce(&CppClassTemplate) -> T) -> T {
    read(|s| match &s.dialog {
        Some(Dialog::Create { t, .. }) => f(t),
        _ => Default::default(),
    })
}
fn edit(f: impl FnOnce(&mut CppClassTemplate)) {
    update(|d| {
        if let Dialog::Create { t, .. } = d {
            f(t)
        }
    });
}

fn file_type(kind: FileKind) -> View {
    let options = match kind {
        FileKind::Class => vec![
            ("cpp", "h"),
            ("cpp", "hpp"),
            ("cc", "h"),
            ("cc", "hh"),
            ("cxx", "hxx"),
        ],
        FileKind::Source => vec![("cpp", "h"), ("c", "h"), ("cc", "h"), ("cxx", "h")],
        FileKind::Header => vec![("cpp", "h"), ("cpp", "hpp"), ("cpp", "hh"), ("cpp", "hxx")],
    };
    let label = move |src: &str, h: &str| match kind {
        FileKind::Class => format!(".{src} / .{h}"),
        FileKind::Source => format!(".{src}"),
        FileKind::Header => format!(".{h}"),
    };
    row(
        "cpp.type",
        popup_menu()
            .trigger(
                select_trigger()
                    .test_id("cpp.type")
                    .h(px(28.))
                    .w_full()
                    .child(
                        text(move || template(|t| label(&t.source, &t.header)))
                            .flex_1()
                            .text_size(px(13.)),
                    )
                    .child(lucide_icon(Lucide::ChevronDown, 14., || {
                        color(theme().muted_foreground)
                    })),
            )
            .children(options.into_iter().map(move |(src, h)| {
                menu_action(label(src, h), move || {
                    edit(|t| {
                        if !t.header_only {
                            t.source = src.into();
                        }
                        t.header = h.into()
                    })
                })
                .into_element()
            })),
    )
}

fn create(kind: FileKind) -> View {
    let mut form = view()
        .w_full()
        .flex_col()
        .gap_2()
        .child(row(
            "cpp.name",
            text_field()
                .h(px(28.))
                .w_full()
                .auto_focus(true)
                .test_id("cpp.name")
                .value(|| template(|t| t.name.clone()))
                .on_change(|s: &str| edit(|t| t.name = s.into()))
                .on_submit(|_: &str| cpp::submit()),
        ))
        .child(
            when(
                move || kind == FileKind::Class && template(|t| t.header_only),
                || file_type(FileKind::Header),
            )
            .otherwise(move || file_type(kind)),
        );
    if kind != FileKind::Source {
        form = form
            .child(row(
                "cpp.namespace",
                text_field()
                    .h(px(28.))
                    .w_full()
                    .test_id("cpp.namespace")
                    .value(|| template(|t| t.namespace.clone()))
                    .on_change(|s: &str| edit(|t| t.namespace = s.into()))
                    .on_submit(|_: &str| cpp::submit()),
            ))
            .child(option_checkbox(
                "cpp.pragma",
                || template(|t| t.pragma_once),
                |b| edit(|t| t.pragma_once = b),
            ));
    }
    if kind == FileKind::Class {
        form = form.child(option_checkbox(
            "cpp.header_only",
            || template(|t| t.header_only),
            |b| edit(|t| t.header_only = b),
        ));
    }
    if let Some(Dialog::Create {
        root, available, ..
    }) = read(|s| s.dialog.clone())
        && kind != FileKind::Header
        && !available.is_empty()
    {
        let linked = || read(|s| matches!(s.dialog, Some(Dialog::Create { link: true, .. })));
        let mut targets = view().w_full().p_2().gap_1().flex_col();
        for target in available {
            let label = format!(
                "{}   {}:{}",
                target.name,
                target
                    .manifest
                    .strip_prefix(&root)
                    .unwrap_or(&target.manifest)
                    .display(),
                target.line
            );
            let key = target.clone();
            targets = targets.child(labeled_checkbox(
                move || label.clone().into(),
                move || template(|t| t.targets.contains(&key)),
                move |b| {
                    edit(|t| {
                        t.targets.retain(|entry| entry != &target);
                        if b {
                            t.targets.push(target.clone());
                        }
                    })
                },
            ));
        }
        form = form
            .child(when(
                || !template(|t| t.header_only),
                move || {
                    view().w_full().flex_col().gap_2().child(option_checkbox(
                        "cpp.add",
                        linked,
                        |b| {
                            update(|d| {
                                if let Dialog::Create { link, .. } = d {
                                    *link = b;
                                }
                            })
                        },
                    ))
                },
            ))
            .child(
                view()
                    .w_full()
                    .max_h(px(114.))
                    .border_1()
                    .border_color(|| theme().border)
                    .style_when(
                        move || !linked() || template(|t| t.header_only),
                        |s| s.hidden(),
                    )
                    .child(scroll().w_full().max_h(px(112.)).child(targets)),
            );
    }
    form
}

fn members() -> View {
    let mut list = view().w_full().flex_col().gap_2();
    if let Some(Dialog::Generate { record, kind, .. }) = read(|s| s.dialog.clone()) {
        list = list.child(text(record.name).font_weight(FontWeight::MEDIUM));
        if kind == Generate::CopyMove {
            return list.child(
                text(tr("cpp.copy_move_hint"))
                    .text_size(px(12.5))
                    .text_color(|| theme().muted_foreground),
            );
        }
        let mut any = false;
        for f in record
            .fields
            .into_iter()
            .filter(|f| f.writable || kind != Generate::Setter)
        {
            any = true;
            let name = f.name;
            let key = name.clone();
            let title = format!("{}    {}", name, f.ty);
            list=list.child(labeled_checkbox(move||title.clone().into(),move||read(|s|matches!(&s.dialog,Some(Dialog::Generate{checked,..}) if checked.contains(&key))),
                move|b|update(|d|if let Dialog::Generate{checked,..}=d{
                    checked.retain(|old|old!=&name);
                    if b {checked.push(name.clone());}
                })));
        }
        if !any {
            list = list.child(text(tr("cpp.no_fields")).text_color(|| theme().muted_foreground));
        }
    }
    list
}

fn matching_source() -> Option<usize> {
    read(|s| {
        let Dialog::Insert {
            choices,
            cmake,
            search,
            ..
        } = s.dialog.as_ref()?
        else {
            return None;
        };
        let base = cmake.0.parent()?;
        let term = search.to_lowercase();
        choices.iter().position(|path| {
            path.strip_prefix(base)
                .unwrap_or(path)
                .to_string_lossy()
                .to_lowercase()
                .contains(&term)
        })
    })
}

fn insert() -> View {
    let mut list = view().w_full().flex_col();
    if let Some(Dialog::Insert { choices, cmake, .. }) = read(|s| s.dialog.clone())
        && let Some(base) = cmake.0.parent()
    {
        for (index, path) in choices.into_iter().enumerate() {
            let label = path
                .strip_prefix(base)
                .unwrap_or(&path)
                .display()
                .to_string();
            let lower = label.to_lowercase();
            let selected = move || {
                read(|s| matches!(s.dialog,Some(Dialog::Insert{selected:Some(i),..}) if i==index))
            };
            list=list.child(button().w_full().justify_start().px_2().h(px(26.)).rounded(px(4.)).selected(selected)
                .style_when(move||read(|s|matches!(&s.dialog,Some(Dialog::Insert{search,..}) if !lower.contains(&search.to_lowercase()))), |s|s.hidden())
                .bg(move||crate::controls::item_background(selected(),false))
                .hover(move |s| s.bg(move || crate::controls::item_background(selected(), true)))
                .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
                .on_press(move||update(|d|if let Dialog::Insert{selected,..}=d{*selected=Some(index);}))
                .child(text(label).flex_1().min_w(px(0.)).truncate().text_size(px(13.)).text_color(move || if selected() {theme().sidebar_primary_foreground} else {theme().foreground})));
        }
    }
    view()
        .w_full()
        .flex_col()
        .gap_2()
        .child(
            text_field()
                .h(px(28.))
                .auto_focus(true)
                .w_full()
                .placeholder(crate::i18n::tr_string("cpp.insert"))
                .test_id("cpp.search")
                .submit_behavior(SubmitBehavior::Submit)
                .on_submit(|_: &str| {
                    let first = matching_source();
                    update(|d| {
                        if let Dialog::Insert { selected, .. } = d
                            && selected.is_none()
                        {
                            *selected = first;
                        }
                    });
                    cpp::submit();
                })
                .on_change(|value: &str| {
                    update(|d| {
                        if let Dialog::Insert {
                            search, selected, ..
                        } = d
                        {
                            *search = value.into();
                            *selected = None;
                        }
                    })
                }),
        )
        .child(when(
            || matching_source().is_none(),
            || text(tr("cpp.no_matches")).text_color(|| theme().muted_foreground),
        ))
        .child(list)
}

fn refactor() -> View {
    let name = || {
        read(|s| match &s.dialog {
            Some(Dialog::Refactor { name, .. }) => name.clone(),
            _ => String::new(),
        })
    };
    let mut form = view().w_full().flex_col().gap_2().child(row(
        "cpp.refactor_name",
        text_field()
            .h(px(28.))
            .w_full()
            .auto_focus(true)
            .test_id("cpp.refactor.name")
            .value(name)
            .on_change(|s: &str| {
                update(|d| {
                    if let Dialog::Refactor { name, .. } = d {
                        *name = s.to_owned();
                    }
                })
            })
            .on_submit(|_: &str| cpp::submit()),
    ));
    if let Some(Dialog::Refactor { kind, .. }) = read(|s| s.dialog.clone()) {
        let hint = match kind {
            open_deveco_core::cpp::RefactorKind::ExtractVariable => "cpp.refactor_hint_variable",
            open_deveco_core::cpp::RefactorKind::ExtractDefine => "cpp.refactor_hint_define",
            open_deveco_core::cpp::RefactorKind::AddUsing => "cpp.refactor_hint_using",
            _ => "",
        };
        if !hint.is_empty() {
            form = form.child(
                text(tr(hint))
                    .text_size(px(12.))
                    .text_color(|| theme().muted_foreground),
            );
        }
    }
    form
}

pub(crate) fn dialog() -> impl IntoElement {
    super::dismiss_on_escape(cpp::close);
    let (title, form) = match read(|s| s.dialog.clone()) {
        Some(Dialog::Create { t, .. }) => (
            match t.kind {
                FileKind::Class => "cpp.new_class",
                FileKind::Source => "cpp.new_source",
                FileKind::Header => "cpp.new_header",
            },
            create(t.kind),
        ),
        Some(Dialog::Generate { kind, .. }) => (cpp::generate_key(kind), members()),
        Some(Dialog::Insert { .. }) => ("cpp.insert", insert()),
        Some(Dialog::Refactor { kind, .. }) => (cpp::refactor_key(kind), refactor()),
        None => return view(),
    };
    modal_layer(
        tr(title),
        126,
        modal_shell(456.)
            .test_id("cpp.dialog")
            .gap_2()
            .child(
                view().w_full().items_center().justify_center().child(
                    text(tr(title))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_size(px(14.)),
                ),
            )
            .child(scroll().max_h(px(404.)).w_full().child(form))
            .child(when(
                || read(|s| s.busy),
                || text(tr("cpp.loading")).text_color(|| theme().muted_foreground),
            ))
            .child(when(
                || read(|s| !s.error.is_empty()),
                || {
                    text(|| read(|s| s.error.clone()))
                        .text_size(px(12.))
                        .text_color(|| theme().destructive)
                },
            ))
            .child(
                view()
                    .w_full()
                    .flex_row()
                    .items_center()
                    .justify_end()
                    .gap_2()
                    .child(when(
                        || !cpp::can_submit() && !read(|s| s.busy),
                        || {
                            text(move || {
                                read(|s| match &s.dialog {
                                    Some(Dialog::Create { t, .. }) if t.name.is_empty() => {
                                        tr("cpp.hint_name_required")()
                                    }
                                    Some(Dialog::Create { t, link, .. })
                                        if *link
                                            && t.targets.is_empty()
                                            && !t.header_only
                                            && t.kind != FileKind::Header =>
                                    {
                                        tr("cpp.hint_target_required")()
                                    }
                                    Some(Dialog::Generate { checked, kind, .. })
                                        if *kind != Generate::CopyMove && checked.is_empty() =>
                                    {
                                        tr("cpp.hint_member_required")()
                                    }
                                    Some(Dialog::Refactor { name, .. })
                                        if name.trim().is_empty() =>
                                    {
                                        tr("cpp.hint_name_required")()
                                    }
                                    Some(Dialog::Insert { selected, .. }) if selected.is_none() => {
                                        tr("cpp.hint_source_required")()
                                    }
                                    _ => SharedString::default(),
                                })
                            })
                            .test_id("cpp-disabled-reason")
                            .flex_1()
                            .min_w(px(0.))
                            .truncate()
                            .text_size(px(11.5))
                            .text_color(|| theme().muted_foreground)
                        },
                    ))
                    .child(
                        secondary_button(tr("modals.cancel"), cpp::close)
                            .disabled(|| read(|s| s.busy)),
                    )
                    .child(
                        primary_button(tr("modals.ok"), cpp::submit)
                            .disabled(|| !cpp::can_submit())
                            .test_id("cpp.ok"),
                    ),
            ),
    )
}
