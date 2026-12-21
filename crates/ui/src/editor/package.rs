//! Read-only package editor. No source buffer or language server document is created.
use crate::{
    controls::{button, lucide_icon, scope_chip},
    i18n::tr,
    icons::Lucide,
    services::app_services,
    store,
};
use nsh_base::{editor, resizable_panel, resizable_panel_group, theme};
use nsh_core::{geometry::Axis, prelude::*};
use open_deveco_core::{PackageAnalysisReport as Report, PackageEntry, PackageSignature};
use std::{collections::HashSet, path::PathBuf, sync::Arc};

fn column() -> View {
    view().w_full().flex_col().min_w(px(0.)).min_h(px(0.))
}
fn row() -> View {
    view()
        .w_full()
        .flex_row()
        .items_center()
        .min_w(px(0.))
        .gap_2()
}

pub(super) fn inspector(path: PathBuf, split: bool) -> impl IntoElement {
    let state = signal(None::<Result<Arc<Report>, String>>);
    let service = app_services().build;
    spawn(async move {
        let result = blocking(move || service.analyze_package(&path))
            .await
            .map_err(|e| e.to_string())
            .and_then(|r| r.map(Arc::new).map_err(|e| e.to_string()));
        state.set(Some(result));
    });
    column()
        .test_id("package-inspector")
        .flex_1()
        .child(dynamic(move || match state.get() {
            None => text(tr("analysis.loading")).into_element(),
            Some(Err(err)) => text(err).text_color(|| theme().destructive).into_element(),
            Some(Ok(report)) => body(report, split).into_element(),
        }))
}

fn bytes(n: u64) -> String {
    if n < 1024 {
        format!("{n} B")
    } else if n < 1024 * 1024 {
        format!("{:.1} KB", n as f64 / 1024.)
    } else {
        format!("{:.1} MB", n as f64 / 1048576.)
    }
}

fn entry<'a>(mut root: &'a PackageEntry, path: &[usize]) -> &'a PackageEntry {
    for &i in path {
        root = &root.children[i];
    }
    root
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Sort {
    Name,
    Size,
    Packed,
    Percent,
}

// The outer APP stores a module as one file. Its expanded contents have a
// different byte total, especially when the embedded HAP uses deflate.
fn share(root: &PackageEntry, path: &[usize]) -> f64 {
    let mut total = root.size as f64;
    let mut item = root;
    for &index in path {
        if !std::ptr::eq(item, root)
            && matches!(item.name.rsplit('.').next(),Some(ext) if ext.eq_ignore_ascii_case("hap") || ext.eq_ignore_ascii_case("hsp"))
        {
            total = item.children.iter().map(|child| child.size as f64).sum();
        }
        item = &item.children[index];
    }
    item.size as f64 / total.max(1.)
}

fn visible(
    root: &PackageEntry,
    open: &HashSet<Vec<usize>>,
    sort: (Sort, bool),
    path: &mut Vec<usize>,
    rows: &mut Vec<Vec<usize>>,
) {
    let mut items = root.children.iter().enumerate().collect::<Vec<_>>();
    items.sort_by(|(_, a), (_, b)| {
        let order = match sort.0 {
            Sort::Name => a.name.cmp(&b.name),
            Sort::Size | Sort::Percent => a.size.cmp(&b.size),
            Sort::Packed => a.compressed.cmp(&b.compressed),
        };
        if sort.1 { order.reverse() } else { order }
    });
    for (i, child) in items {
        path.push(i);
        rows.push(path.clone());
        if open.contains(path) {
            visible(child, open, sort, path, rows);
        }
        path.pop();
    }
}

const PAGE: usize = 300;

fn clamp_page(page: Signal<usize>, count: impl Fn() -> usize + 'static) {
    effect(move || {
        let last = count().saturating_sub(1) / PAGE;
        if page.get_untracked() > last {
            page.set(last);
        }
    });
}

fn preview_language(name: &str) -> &'static str {
    let path = std::path::Path::new(name);
    let services = app_services();
    let language = open_deveco_core::LanguageId::from_path(path, &services.plugins.catalog());
    match crate::highlighter::editor_language_name(path, language) {
        "plaintext"
            if path.extension().is_some_and(|e| {
                e.eq_ignore_ascii_case("xml") || e.eq_ignore_ascii_case("svg")
            }) =>
        {
            "xml"
        }
        other => other,
    }
}

fn body(report: Arc<Report>, split: bool) -> impl IntoElement {
    let data = signal(report);
    let expanded = signal(HashSet::<Vec<usize>>::new());
    let selection = signal(Vec::<usize>::new());
    let sort = signal((Sort::Size, true));
    let page = signal(0usize);
    let detail = signal(0usize);
    let mut header = row()
        .h(px(25.))
        .px_2()
        .border_b_1()
        .border_color(|| theme().border);
    for (key, order, width) in [
        ("analysis.file", Sort::Name, 0.),
        ("analysis.size", Sort::Size, 90.),
        ("analysis.packed", Sort::Packed, 94.),
        ("analysis.percent", Sort::Percent, 124.),
    ] {
        let mut item = button()
            .flex_row()
            .items_center()
            .gap_1()
            .h(px(22.))
            .px_1()
            .rounded(px(4.))
            .hover(|s| s.bg(|| theme().accent))
            .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
            .on_press(move || {
                sort.update(|v| *v = (order, v.0 == order && !v.1));
                page.set(0);
            })
            .child(
                text(tr(key))
                    .text_size(px(12.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(|| theme().foreground),
            )
            .child(when(
                move || sort.get().0 == order,
                move || {
                    lucide_icon(
                        move || {
                            if sort.get().1 {
                                Lucide::ChevronDown
                            } else {
                                Lucide::ChevronUp
                            }
                        },
                        12.,
                        || color(theme().muted_foreground),
                    )
                },
            ));
        item = if width == 0. {
            item.flex_1().justify_start()
        } else {
            item.w(px(width)).justify_end()
        };
        header = header.child(item);
    }
    let paths = computed(move || {
        let mut paths = vec![];
        visible(
            &data.get().root,
            &expanded.get(),
            sort.get(),
            &mut vec![],
            &mut paths,
        );
        paths
    });
    // A collapsed folder can remove the last page and the pager itself.
    clamp_page(page, move || paths.with(Vec::len));
    let files = column()
        .flex_1()
        .child(header)
        .child(
            scroll()
                .flex_1()
                .min_h(px(0.))
                .w_full()
                .child(column().child(each(
                    move || {
                        paths.with(|rows| {
                            rows.iter()
                                .skip(page.get() * PAGE)
                                .take(PAGE)
                                .cloned()
                                .collect::<Vec<_>>()
                        })
                    },
                    |path| path.clone(),
                    move |p, _| {
                        let path = p.get_untracked();
                        let data = data.get_untracked();
                        let item = entry(&data.root, &path);
                        let folder = !item.children.is_empty();
                        let ratio = share(&data.root, &path);
                        let active =
                            move || selection.with(|selected| p.with(|path| path == selected));
                        let opened =
                            move || expanded.with(|open| p.with(|path| open.contains(path)));
                        button()
                            .w_full()
                            .h(px(21.))
                            .px_2()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .selected(active)
                            .on_press(move || {
                                let path = p.get_untracked();
                                if folder {
                                    expanded.update(|open| {
                                        if !open.remove(&path) {
                                            open.insert(path.clone());
                                        }
                                    });
                                }
                                selection.set(path);
                                detail.set(0);
                            })
                            .bg(move || {
                                if active() {
                                    theme().ring.opacity(0.17)
                                } else {
                                    AdaptiveColor::TRANSPARENT
                                }
                            })
                            .hover(|s| s.bg(|| theme().accent))
                            .child(
                                view()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .pl(px((path.len() - 1) as f32 * 16.))
                                    .flex_row()
                                    .gap_1()
                                    .items_center()
                                    .child(if folder {
                                        lucide_icon(
                                            move || {
                                                if opened() {
                                                    Lucide::ChevronDown
                                                } else {
                                                    Lucide::ChevronRight
                                                }
                                            },
                                            13.,
                                            || color(theme().muted_foreground),
                                        )
                                        .into_element()
                                    } else {
                                        view().w(px(13.)).into_element()
                                    })
                                    .child(lucide_icon(
                                        if folder {
                                            Lucide::Folder
                                        } else {
                                            Lucide::FileText
                                        },
                                        14.,
                                        || color(theme().muted_foreground),
                                    ))
                                    .child(
                                        text(item.name.clone())
                                            .text_size(px(12.5))
                                            .truncate()
                                            .text_color(|| theme().foreground),
                                    ),
                            )
                            .child(number(bytes(item.size), 90.))
                            .child(number(
                                item.compressed.map(bytes).unwrap_or_else(|| "—".into()),
                                94.,
                            ))
                            .child(
                                view()
                                    .w(px(124.))
                                    .flex_row()
                                    .items_center()
                                    .gap_1()
                                    .child(
                                        view().flex_1().h(px(5.)).bg(|| theme().border).child(
                                            view()
                                                .h_full()
                                                .w(relative(ratio.min(1.) as f32))
                                                .bg(|| theme().ring),
                                        ),
                                    )
                                    .child(number(format!("{:.1}%", ratio * 100.), 56.)),
                            )
                    },
                ))),
        )
        .child(when(
            move || paths.with(|p| p.len() > PAGE),
            move || {
                row()
                    .child(
                        button()
                            .w(px(24.))
                            .h(px(24.))
                            .items_center()
                            .justify_center()
                            .rounded(px(4.))
                            .hover(|s| s.bg(|| theme().accent))
                            .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
                            .accessibility_label(tr("panels.ohpm_prev_page"))
                            .test_id("package-previous")
                            .disabled(move || page.get() == 0)
                            .on_press(move || page.update(|n| *n = n.saturating_sub(1)))
                            .child(lucide_icon(Lucide::ChevronLeft, 14., || {
                                color(theme().foreground)
                            })),
                    )
                    .child(text(move || {
                        format!(
                            "{} / {}",
                            page.get() + 1,
                            paths.with(|p| p.len().div_ceil(PAGE))
                        )
                    }))
                    .child(
                        button()
                            .w(px(24.))
                            .h(px(24.))
                            .items_center()
                            .justify_center()
                            .rounded(px(4.))
                            .hover(|s| s.bg(|| theme().accent))
                            .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
                            .accessibility_label(tr("panels.ohpm_next_page"))
                            .test_id("package-next")
                            .disabled(move || (page.get() + 1) * PAGE >= paths.with(Vec::len))
                            .on_press(move || page.update(|n| *n += 1))
                            .child(lucide_icon(Lucide::ChevronRight, 14., || {
                                color(theme().foreground)
                            })),
                    )
            },
        ));
    let mut tabs = row()
        .px_2()
        .h(px(29.))
        .border_b_1()
        .border_color(|| theme().border);
    for (i, key) in [
        "analysis.preview",
        "analysis.overview",
        "analysis.modules",
        "analysis.signatures",
    ]
    .into_iter()
    .enumerate()
    {
        tabs = tabs.child(scope_chip(
            tr(key),
            move || detail.get() == i,
            move || detail.set(i),
        ));
    }
    let info = column().flex_1().child(tabs).child(dynamic(move || {
        let report = data.get();
        let selected = selection.get();
        let item = entry(&report.root, &selected);
        if detail.get() == 0
            && !selected.is_empty()
            && let Some(value) = &item.preview
        {
            let name = item.name.clone();
            let language = preview_language(&name);
            return editor()
                .test_id("package-preview")
                .accessibility_label(move || {
                    SharedString::from(format!("{}: {name}", tr("analysis.preview")()))
                })
                .classes(crate::theme::editor_classes())
                .bg(|| crate::theme::role("editor-background"))
                .text_color(|| crate::theme::role("editor-foreground"))
                .w_full()
                .flex_1()
                .min_h(px(0.))
                .line_numbers(true)
                .read_only(true)
                .value(Some(store::format::display(value.clone().into())))
                .language(Some(SharedString::from(language)))
                .font_family(|| {
                    store::editor_pref(|p| {
                        (!p.editor_font.is_empty())
                            .then(|| SharedString::from(p.editor_font.clone()))
                    })
                })
                .font_size(move || px(store::pane_font_size(split)))
                .line_height(move || {
                    px(store::pane_font_size(split)
                        * store::editor_pref(|p| f32::from(p.line_height_percent))
                        / 100.)
                })
                .into_element();
        }
        let mut lines = Vec::<String>::new();
        match detail.get() {
            0 if selected.is_empty() => lines.push(nsh_core::t!("analysis.select_entry")),
            0 => lines.push(format!("{}    {}", item.name, bytes(item.size))),
            2 => {
                for m in &report.modules {
                    lines.push(format!("{}   {}", m.name, m.bundle));
                    for (k, s) in [
                        ("analysis.devices", m.devices.join(", ")),
                        (
                            "analysis.api",
                            m.min_api.map(|n| n.to_string()).unwrap_or_default(),
                        ),
                        ("analysis.abilities", m.abilities.join(", ")),
                        ("analysis.permissions", m.permissions.join(", ")),
                    ] {
                        lines.push(format!(
                            "{}    {}",
                            nsh_core::t!(k),
                            if s.is_empty() { "—" } else { &s }
                        ));
                    }
                }
            }
            3 => {
                for (name, sig) in &report.signatures {
                    match sig {
                        PackageSignature::Unsigned => {
                            lines.push(format!("{name}    {}", nsh_core::t!("analysis.unsigned")))
                        }
                        PackageSignature::Invalid(e) => lines.push(format!(
                            "{name}    {}    {e}",
                            nsh_core::t!("analysis.invalid")
                        )),
                        PackageSignature::Verified {
                            version,
                            algorithm,
                            certificates,
                        } => {
                            lines.push(format!(
                                "{name}    {}    v{version}    {algorithm}",
                                nsh_core::t!("analysis.verified")
                            ));
                            for cert in certificates {
                                lines.push(format!(
                                    "{}    {}    {}    {}",
                                    nsh_core::t!("analysis.subject"),
                                    cert.subject,
                                    nsh_core::t!("analysis.issuer"),
                                    cert.issuer
                                ));
                                lines.push(format!(
                                    "{} – {}    SHA-256    {}",
                                    cert.valid_from, cert.valid_until, cert.sha256
                                ));
                            }
                        }
                    }
                }
            }
            _ => {
                let packed = report.root.compressed.unwrap_or(report.archive_bytes);
                lines.push(format!(
                    "{}    {}    {}    {}    {}    {:.1}%",
                    report.root.name,
                    bytes(report.archive_bytes),
                    nsh_core::t!("analysis.size"),
                    bytes(report.root.size),
                    nsh_core::t!("analysis.ratio"),
                    packed as f64 * 100. / report.root.size.max(1) as f64
                ));
                let total = report
                    .categories
                    .values()
                    .map(|n| *n as f64)
                    .sum::<f64>()
                    .max(1.);
                for (kind, size) in &report.categories {
                    let label = match kind.as_str() {
                        "Resources" => nsh_core::t!("analysis.resources"),
                        "Other" => nsh_core::t!("analysis.other"),
                        _ => kind.clone(),
                    };
                    lines.push(format!(
                        "{label}    {}    {:.1}%",
                        bytes(*size),
                        *size as f64 * 100. / total
                    ));
                }
            }
        }
        if lines.is_empty() {
            lines.push(nsh_core::t!("analysis.none"));
        }
        lines.extend(report.warnings.iter().cloned());
        let mut list = column().p_2().gap_1();
        for line in lines {
            list = list.child(
                text(line)
                    .text_size(px(12.5))
                    .text_color(|| theme().foreground),
            );
        }
        scroll()
            .w_full()
            .flex_1()
            .min_h(px(0.))
            .child(list)
            .into_element()
    }));
    resizable_panel_group()
        .axis(Axis::Vertical)
        .handle_class("bg-border group-hover:bg-primary group-active:bg-primary")
        .child(resizable_panel().min_size(px(90.)).child(files))
        .child(
            resizable_panel()
                .size(Some(px(190.)))
                .min_size(px(72.))
                .child(info),
        )
}
fn number(s: String, width: f32) -> View {
    view()
        .w(px(width))
        .flex_row()
        .justify_end()
        .child(text(s).text_size(px(12.)).text_color(|| theme().foreground))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn compressed_modules_use_their_own_expanded_size() {
        let root = PackageEntry {
            name: "bundle.app".into(),
            size: 256,
            children: vec![PackageEntry {
                name: "entry.hap".into(),
                size: 128,
                children: vec![
                    PackageEntry {
                        size: 768,
                        ..Default::default()
                    },
                    PackageEntry {
                        size: 256,
                        ..Default::default()
                    },
                ],
                ..Default::default()
            }],
            ..Default::default()
        };
        assert_eq!(share(&root, &[0]), 0.5);
        assert_eq!(share(&root, &[0, 0]), 0.75);
    }
    #[component]
    fn PackageHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        let file = PackageEntry {
            name: "modules.abc".into(),
            size: 1024,
            compressed: Some(900),
            ..Default::default()
        };
        let dir = PackageEntry {
            name: "ets".into(),
            size: 1024,
            compressed: Some(900),
            children: vec![
                file,
                PackageEntry {
                    name: "layout.xml".into(),
                    preview: Some("<Column />".into()),
                    ..Default::default()
                },
            ],
            preview: None,
        };
        let report = Report {
            root: PackageEntry {
                name: "entry.hap".into(),
                size: 1024,
                compressed: Some(900),
                children: vec![dir],
                preview: None,
            },
            signatures: vec![("entry.hap".into(), PackageSignature::Unsigned)],
            ..Default::default()
        };
        body(Arc::new(report), false)
    }

    #[test]
    fn expand_folder_and_inspect_signing_status() -> Result<(), String> {
        let mut cfg = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<PackageHarness>());
        cfg.viewport = nsh_engine::Size::new(px(900.), px(500.));
        let mut ui = nsh_testing::Headless::start(cfg).unwrap();
        ui.wait_for("ets")?;
        ui.wait_for("Select a file to preview")?;
        ui.press("Overview")?;
        ui.wait_for_gone(
            "Select a file to preview",
            std::time::Duration::from_secs(1),
        )?;
        ui.press("Preview")?;
        ui.wait_for("Select a file to preview")?;
        ui.press("ets")?;
        ui.wait_for("modules.abc")?;
        ui.press("layout.xml")?;
        ui.wait_for("id:package-preview")?;
        ui.wait_for("label:Preview: layout.xml")?;
        assert_eq!(preview_language("layout.svg"), "xml");
        assert_eq!(preview_language("readme.txt"), "plaintext");
        ui.press("Signatures")?;
        ui.wait_for("entry.hap    No signing block")?;
        Ok(())
    }

    #[component]
    fn PackagePages() -> impl IntoElement {
        let page = signal(0usize);
        let root = PackageEntry {
            children: vec![PackageEntry {
                children: vec![PackageEntry::default(); PAGE + 1],
                ..Default::default()
            }],
            ..Default::default()
        };
        let expanded = signal(HashSet::from([vec![0usize]]));
        let paths = computed(move || {
            let mut rows = Vec::new();
            visible(
                &root,
                &expanded.get(),
                (Sort::Name, false),
                &mut vec![],
                &mut rows,
            );
            rows
        });
        clamp_page(page, move || paths.with(Vec::len));
        column()
            .child(button().on_press(move || page.set(1)).child(text("Next")))
            .child(
                button()
                    .on_press(move || expanded.set(HashSet::new()))
                    .child(text("Collapse")),
            )
            .child(text(move || {
                let start = page.get() * PAGE;
                format!("First row {:?}", paths.with(|p| p.get(start).cloned()))
            }))
    }

    #[test]
    fn collapsing_large_folders_drops_the_page_before_the_pager_disappears() -> Result<(), String> {
        let config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<PackagePages>());
        let mut app = nsh_testing::Headless::start(config).unwrap();
        app.wait_for("First row Some([0])")?;
        app.press("Next")?;
        app.wait_for("First row Some([0, 299])")?;
        app.press("Collapse")?;
        app.wait_for("First row Some([0])")
    }

    #[test]
    fn percent_sort_is_distinct_from_size_sort() {
        assert!(Sort::Percent != Sort::Size);
    }
}
