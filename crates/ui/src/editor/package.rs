//! Read-only package editor. No source buffer or language server document is created.
use crate::{
    controls::{
        button, context_menu_action, lucide_icon, scope_chip, text_field, with_context_menu,
    },
    i18n::{tr, tr_string},
    icons::Lucide,
    services::app_services,
    store,
};
use nsh_base::{editor, resizable_panel, resizable_panel_group, theme};
use nsh_core::{
    element::ImageSrc,
    file_dialog::{FileFilter, OpenDialog, SaveDialog},
    geometry::Axis,
    prelude::*,
};
use open_deveco_core::{
    PackageAnalysisReport as Report, PackageBinary, PackageComparison, PackageDiffEntry,
    PackageDiffKind, PackageEntry, PackageImage, PackageProfile, PackageSectionKind,
    PackageSignature,
};
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    sync::Arc,
};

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
    let archive = path.clone();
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
            Some(Ok(report)) => body(report, split, Some(archive.clone())).into_element(),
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

fn archive_path(root: &PackageEntry, path: &[usize]) -> String {
    let mut current = root;
    let mut parts = Vec::with_capacity(path.len());
    for &index in path {
        current = &current.children[index];
        parts.push(current.name.as_str());
    }
    parts.join("/")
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
            && matches!(item.name.rsplit('.').next(),Some(ext) if ext.eq_ignore_ascii_case("hap") || ext.eq_ignore_ascii_case("hsp") || ext.eq_ignore_ascii_case("hqf"))
        {
            total = item.children.iter().map(|child| child.size as f64).sum();
        }
        item = &item.children[index];
    }
    item.size as f64 / total.max(1.)
}

fn sorted_children(entry: &PackageEntry, sort: (Sort, bool)) -> Vec<(usize, &PackageEntry)> {
    let mut items = entry.children.iter().enumerate().collect::<Vec<_>>();
    items.sort_by(|(_, a), (_, b)| {
        let order = match sort.0 {
            Sort::Name => a.name.cmp(&b.name),
            Sort::Size | Sort::Percent => a.size.cmp(&b.size),
            Sort::Packed => a.compressed.cmp(&b.compressed),
        };
        if sort.1 { order.reverse() } else { order }
    });
    items
}

fn visible(
    root: &PackageEntry,
    open: &HashSet<Vec<usize>>,
    sort: (Sort, bool),
    path: &mut Vec<usize>,
    rows: &mut Vec<Vec<usize>>,
) {
    for (i, child) in sorted_children(root, sort) {
        path.push(i);
        rows.push(path.clone());
        if open.contains(path) {
            visible(child, open, sort, path, rows);
        }
        path.pop();
    }
}

fn filtered_visible(
    root: &PackageEntry,
    prefix: &str,
    sort: (Sort, bool),
    query: &str,
    path: &mut Vec<usize>,
    rows: &mut Vec<Vec<usize>>,
) -> bool {
    let mut matched = false;
    for (i, child) in sorted_children(root, sort) {
        let full = if prefix.is_empty() {
            child.name.to_lowercase()
        } else {
            format!("{prefix}/{}", child.name.to_lowercase())
        };
        path.push(i);
        if child.children.is_empty() {
            if full.contains(query) {
                rows.push(path.clone());
                matched = true;
            }
        } else {
            let mark = rows.len();
            rows.push(path.clone());
            if filtered_visible(child, &full, sort, query, path, rows) {
                matched = true;
            } else {
                rows.truncate(mark);
            }
        }
        path.pop();
    }
    matched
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
    let path = Path::new(name);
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

fn section_label(part: PackageSectionKind) -> &'static str {
    use PackageSectionKind::*;
    match part {
        Header => "analysis.binary_header",
        ClassIndex => "analysis.class_index",
        LineNumberIndex => "analysis.line_index",
        LiteralIndex => "analysis.literal_index",
        RegionHeaders => "analysis.regions",
        SymbolIndexes => "analysis.symbols",
        Foreign => "analysis.foreign",
        BytecodeAndData => "analysis.bytecode_data",
        Qualifiers => "analysis.qualifiers",
        ResourceIds => "analysis.resource_ids",
        ResourceOffsets => "analysis.resource_offsets",
        ResourceValues => "analysis.resource_values",
    }
}

// When both tool windows are open, place the three metrics below each
// name. Keep the same column widths for the sortable header and its rows.
#[derive(Clone, Copy)]
struct Columns(Signal<f32>);

impl Columns {
    fn new() -> Self {
        Self(signal(568.))
    }
    fn narrow(self) -> bool {
        self.0.get() < 512.
    }
    fn width(self, standard: f32) -> Points {
        let available = (self.0.get() - 18.).max(0.);
        px(match (standard == 0., self.narrow()) {
            (true, true) => available,
            (true, false) => available - 308.,
            (false, true) => (available * standard / 308.).floor(),
            (false, false) => standard,
        })
    }
    fn table(self, id: &'static str, content: impl IntoElement) -> impl IntoElement {
        column()
            .test_id(id)
            .flex_1()
            .on_layout(move |b: &Bounds<Points>| self.0.set(b.size.width.0))
            .child(content)
    }
    fn metric(self, s: String, width: f32) -> View {
        number(s, width).w(move || self.width(width))
    }
}

fn binary_view(item: &PackageEntry, binary: &PackageBinary) -> AnyElement {
    let cols = Columns::new();
    let mut list = column()
        .test_id("package-binary")
        .p_2()
        .gap_1()
        .text_size(px(12.5))
        .text_color(|| theme().foreground);
    let title = row()
        .child(
            text(item.name.clone())
                .min_w(px(0.))
                .flex_1()
                .font_weight(FontWeight::MEDIUM)
                .truncate(),
        )
        .child(text(bytes(item.size)));
    match binary {
        PackageBinary::UnsupportedOrMalformed | PackageBinary::InspectionLimit => {
            let key = if matches!(binary, PackageBinary::InspectionLimit) {
                "analysis.binary_limit"
            } else {
                "analysis.binary_invalid"
            };
            list = list
                .child(title)
                .child(text(tr(key)).text_color(|| theme().muted_foreground));
        }
        PackageBinary::Layout { version, sections } => {
            list = list
                .child(title.child(text(version.clone()).text_color(|| theme().muted_foreground)))
                .child(
                    row()
                        .gap_0()
                        .flex_wrap()
                        .text_color(|| theme().muted_foreground)
                        .child(
                            text(tr("analysis.section"))
                                .w(move || cols.width(0.))
                                .truncate(),
                        )
                        .child(cols.metric(nsh_core::t!("analysis.records"), 84.))
                        .child(cols.metric(nsh_core::t!("analysis.size"), 100.))
                        .child(cols.metric(nsh_core::t!("analysis.percent"), 124.)),
                );
            for section in sections {
                let ratio = section.bytes as f64 / item.size.max(1) as f64;
                list = list.child(
                    row()
                        .gap_0()
                        .flex_wrap()
                        .min_h(px(21.))
                        .child(
                            text(tr(section_label(section.kind)))
                                .w(move || cols.width(0.))
                                .truncate(),
                        )
                        .child(
                            cols.metric(
                                section
                                    .records
                                    .map(|n| n.to_string())
                                    .unwrap_or_else(|| "—".into()),
                                84.,
                            ),
                        )
                        .child(cols.metric(format!("{} B", section.bytes), 100.))
                        .child(
                            view()
                                .w(move || cols.width(124.))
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
                        ),
                );
            }
        }
    }
    cols.table(
        "package-sections",
        scroll().flex_1().w_full().min_h(px(0.)).child(list),
    )
    .into_element()
}

fn image_preview(item: &PackageEntry, preview: &PackageImage) -> AnyElement {
    let scale = (260. / preview.width.max(1) as f32)
        .min(120. / preview.height.max(1) as f32)
        .min(1.);
    let width = (preview.width.max(1) as f32 * scale).max(1.);
    let height = (preview.height.max(1) as f32 * scale).max(1.);
    let media = if let Some(markup) = &preview.svg {
        svg(ImageSrc::svg_markup(markup))
            .w(px(width))
            .h(px(height))
            .into_element()
    } else if let Some(rgba) = &preview.rgba {
        image(ImageSrc::rgba(preview.width, preview.height, rgba.clone()))
            .w(px(width))
            .h(px(height))
            .into_element()
    } else {
        text(tr("media.image_error"))
            .text_size(px(12.))
            .text_color(|| theme().destructive)
            .into_element()
    };
    column()
        .test_id("package-image")
        .w_full()
        .h_full()
        .min_h(px(0.))
        .p_2()
        .gap_1()
        .child(
            row()
                .child(
                    text(item.name.clone())
                        .flex_1()
                        .min_w(px(0.))
                        .font_weight(FontWeight::MEDIUM)
                        .truncate(),
                )
                .child(text(bytes(item.size)).text_size(px(12.))),
        )
        .child(
            text(format!("{} × {} px", preview.width, preview.height))
                .text_size(px(11.5))
                .text_color(|| theme().muted_foreground),
        )
        .child(
            view()
                .flex_1()
                .w_full()
                .min_h(px(0.))
                .items_center()
                .justify_center()
                .child(media),
        )
        .into_element()
}

#[derive(Clone, Copy)]
struct ArchiveNavigation {
    paths: Memo<Vec<Vec<usize>>>,
    expanded: Signal<HashSet<Vec<usize>>>,
    selection: Signal<Vec<usize>>,
    page: Signal<usize>,
    detail: Signal<usize>,
    focus: Signal<Option<Vec<usize>>>,
}

impl ArchiveNavigation {
    fn navigate(self, path: &[usize], folder: bool, key: &str) {
        if folder {
            let opened = self
                .expanded
                .with_untracked(|folders| folders.contains(path));
            if key == "right" && !opened {
                self.expanded.update(|folders| {
                    folders.insert(path.to_vec());
                });
                return;
            }
            if key == "left" && opened {
                self.expanded.update(|folders| {
                    folders.remove(path);
                });
                return;
            }
        }
        let target = self.paths.with_untracked(|rows| {
            let current = rows.iter().position(|row| row == path)?;
            let next = match key {
                "home" => 0,
                "end" => rows.len() - 1,
                "up" => current.checked_sub(1)?,
                "down" => current + 1,
                "right" if folder => current + 1,
                "left" if path.len() > 1 => rows[..current]
                    .iter()
                    .rposition(|row| row.len() < path.len())?,
                _ => return None,
            };
            Some((next, rows.get(next)?.clone()))
        });
        if let Some((index, path)) = target {
            self.page.set(index / PAGE);
            self.selection.set(path.clone());
            self.detail.set(0);
            self.focus.set(Some(path));
        }
    }

    fn bind(self, path: Vec<usize>, folder: bool) -> ElementRef {
        let row = element_ref();
        let focused = signal(false);
        row.on_focus_in(move || focused.set(true));
        row.on_focus_out(move || focused.set(false));
        let path = stored(path);
        effect(move || {
            if self
                .focus
                .with(|next| path.with(|p| next.as_ref() == Some(p)))
            {
                // A page change mounts the destination row on the next frame.
                nsh_core::element::after_render(move || {
                    if path.try_with(|p| self.focus.with_untracked(|next| next.as_ref() == Some(p)))
                        == Some(true)
                    {
                        self.focus.set(None);
                        row.focus();
                        row.reveal(Default::default());
                    }
                });
            }
        });
        effect(move || {
            if focused.get() {
                for key in ["up", "down", "left", "right", "home", "end"] {
                    nsh_core::element::on_key_with(
                        key,
                        nsh_core::element::KeyOptions {
                            for_focus: true,
                            repeat: matches!(key, "up" | "down"),
                            ..Default::default()
                        },
                        move |_| self.navigate(&path.with(|p| p.clone()), folder, key),
                    );
                }
            }
        });
        row
    }
}

const CATEGORIES: [(&str, &str); 5] = [
    ("abc", "analysis.category_abc"),
    ("native", "analysis.category_native"),
    ("resources", "analysis.resources"),
    ("rawfile", "analysis.rawfile"),
    ("other", "analysis.other"),
];

fn category_sizes(report: &Report) -> [u64; 5] {
    let mut sizes = [0u64; 5];
    for (kind, size) in &report.categories {
        let index = match kind.as_str() {
            "ArkTS (.abc)" => 0,
            "Native (.so)" => 1,
            "Resources" | "resources.index" => 2,
            "Rawfile" => 3,
            _ => 4,
        };
        sizes[index] = sizes[index].saturating_add(*size);
    }
    sizes
}

fn category_color(index: usize) -> AdaptiveColor {
    match index {
        0 => theme().ring,
        1 => theme().destructive,
        2 => crate::theme::success(),
        3 => crate::theme::warning(),
        _ => theme().muted_foreground,
    }
}

fn category_bar(report: &Report) -> impl IntoElement {
    let sizes = category_sizes(report);
    let total = sizes.iter().copied().sum::<u64>().max(1);
    let mut track = view()
        .w_full()
        .h(px(8.))
        .flex_row()
        .rounded(px(4.))
        .overflow_hidden()
        .bg(|| theme().muted);
    let mut legend = view().w_full().flex_row().flex_wrap().gap_x_3().gap_y_1();
    for (index, &(name, key)) in CATEGORIES.iter().enumerate() {
        let size = sizes[index];
        if size > 0 {
            track = track.child(
                view()
                    .h_full()
                    .w(relative(size as f32 / total as f32))
                    .bg(move || category_color(index)),
            );
        }
        legend = legend.child(
            view()
                .test_id(&format!("package-category-{name}"))
                .flex_row()
                .items_center()
                .gap_1()
                .child(
                    view()
                        .w(px(8.))
                        .h(px(8.))
                        .rounded(px(2.))
                        .bg(move || category_color(index)),
                )
                .child(
                    text(tr(key))
                        .text_size(px(11.5))
                        .text_color(|| theme().foreground),
                )
                .child(
                    text(format!(
                        "{} {:.1}%",
                        bytes(size),
                        size as f64 * 100. / total as f64
                    ))
                    .text_size(px(11.5))
                    .text_color(|| theme().muted_foreground),
                ),
        );
    }
    view()
        .test_id("package-categories")
        .w_full()
        .flex_col()
        .gap_1()
        .px_2()
        .py_1()
        .border_b_1()
        .border_color(|| theme().border)
        .child(track)
        .child(legend)
}

#[derive(Clone, PartialEq, Eq)]
enum CompareMode {
    Idle,
    Loading,
    Ready(Arc<PackageComparison>),
    Failed(String),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DiffFilter {
    All,
    Added,
    Removed,
    Grown,
    Shrunk,
}

impl DiffFilter {
    const OPTIONS: [(&'static str, &'static str, Self); 5] = [
        ("analysis.filter_all", "package-diff-all", Self::All),
        ("analysis.added", "package-diff-added", Self::Added),
        ("analysis.removed", "package-diff-removed", Self::Removed),
        ("analysis.grown", "package-diff-grown", Self::Grown),
        ("analysis.shrunk", "package-diff-shrunk", Self::Shrunk),
    ];

    fn matches(self, entry: &PackageDiffEntry) -> bool {
        match self {
            Self::All => true,
            Self::Added => entry.kind() == PackageDiffKind::Added,
            Self::Removed => entry.kind() == PackageDiffKind::Removed,
            Self::Grown => entry.kind() == PackageDiffKind::Grown,
            Self::Shrunk => entry.kind() == PackageDiffKind::Shrunk,
        }
    }
}

fn filtered_diff(comparison: &PackageComparison, filter: DiffFilter) -> Vec<&PackageDiffEntry> {
    comparison
        .entries
        .iter()
        .filter(|entry| filter.matches(entry))
        .collect()
}

fn signed_bytes(delta: i64) -> String {
    if delta > 0 {
        format!("+{}", bytes(delta as u64))
    } else if delta < 0 {
        format!("-{}", bytes(delta.unsigned_abs()))
    } else {
        "0 B".into()
    }
}

fn signed_percent(entry: &PackageDiffEntry) -> String {
    if entry.delta() == 0 {
        return "0.0%".into();
    }
    entry
        .percent_change()
        .map(|value| format!("{value:+.1}%"))
        .unwrap_or_else(|| "—".into())
}

fn diff_color(delta: i64) -> AdaptiveColor {
    if delta > 0 {
        theme().destructive
    } else if delta < 0 {
        crate::theme::success()
    } else {
        theme().muted_foreground
    }
}

fn diff_cell(value: String, width: f32, delta: i64) -> View {
    view()
        .w(px(width))
        .flex_row()
        .justify_end()
        .min_w(px(0.))
        .child(
            text(value)
                .min_w(px(0.))
                .truncate()
                .text_size(px(12.))
                .text_color(move || diff_color(delta)),
        )
}

fn diff_header(label: impl Fn() -> SharedString + Copy + 'static, width: Option<f32>) -> View {
    let mut cell = view().flex_row().items_center();
    cell = match width {
        Some(width) => cell.w(px(width)).justify_end(),
        None => cell.flex_1().min_w(px(0.)).justify_start(),
    };
    cell.child(
        text(label)
            .min_w(px(0.))
            .truncate()
            .text_size(px(12.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(|| theme().foreground),
    )
}

fn comparison_view(
    comparison: Arc<PackageComparison>,
    filter: Signal<DiffFilter>,
    page: Signal<usize>,
) -> AnyElement {
    dynamic(move || {
        let filter_value = filter.get();
        let rows = filtered_diff(&comparison, filter_value);
        let total = rows.len();
        let pages = total.div_ceil(PAGE).max(1);
        let current_page = page.get().min(pages.saturating_sub(1));
        let start = current_page * PAGE;
        let page_rows = rows
            .iter()
            .skip(start)
            .take(PAGE)
            .map(|entry| (*entry).clone())
            .collect::<Vec<_>>();
        let largest = comparison.largest_growth().map(|entry| entry.path.clone());
        let total_delta = comparison.new_archive_bytes as i64 - comparison.old_archive_bytes as i64;
        let mut filters = view()
            .px_2()
            .py_1()
            .flex_row()
            .items_center()
            .gap_1()
            .flex_wrap();
        for (key, id, value) in DiffFilter::OPTIONS {
            filters = filters.child(
                scope_chip(
                    tr(key),
                    move || filter.get() == value,
                    move || {
                        filter.set(value);
                        page.set(0);
                    },
                )
                .test_id(id),
            );
        }
        let header = row()
            .px_2()
            .h(px(25.))
            .gap_0()
            .border_b_1()
            .border_color(|| theme().border)
            .child(diff_header(tr("analysis.file"), None))
            .child(diff_header(tr("analysis.old_size"), Some(86.)))
            .child(diff_header(tr("analysis.new_size"), Some(86.)))
            .child(diff_header(tr("analysis.diff_bytes"), Some(96.)))
            .child(diff_header(tr("analysis.diff_percent"), Some(84.)));
        let mut list = column().w_full();
        for diff in page_rows {
            let delta = diff.delta();
            let is_largest = largest.as_deref() == Some(diff.path.as_str());
            let row_id = format!(
                "package-diff-entry-{}",
                diff.path
                    .chars()
                    .map(|c| if c.is_ascii_alphanumeric() {
                        c.to_ascii_lowercase()
                    } else {
                        '-'
                    })
                    .collect::<String>()
            );
            let old_size = diff.old_size.map(bytes).unwrap_or_else(|| "—".into());
            let new_size = diff.new_size.map(bytes).unwrap_or_else(|| "—".into());
            let row_view = row()
                .test_id(&row_id)
                .px_2()
                .h(px(22.))
                .gap_0()
                .hover(|style| style.bg(|| theme().accent))
                .bg(move || {
                    if is_largest {
                        crate::theme::warning().opacity(0.16)
                    } else {
                        AdaptiveColor::TRANSPARENT
                    }
                })
                .child(
                    view()
                        .flex_1()
                        .min_w(px(0.))
                        .flex_row()
                        .items_center()
                        .gap_1()
                        .child(
                            text(diff.path.clone())
                                .min_w(px(0.))
                                .truncate()
                                .text_size(px(12.))
                                .text_color(|| theme().foreground),
                        )
                        .when(is_largest, |cell| {
                            cell.child(
                                view().test_id("package-diff-largest").child(
                                    text(tr("analysis.largest_growth"))
                                        .text_size(px(10.5))
                                        .text_color(crate::theme::warning),
                                ),
                            )
                        }),
                )
                .child(diff_cell(old_size, 86., 0))
                .child(diff_cell(new_size, 86., 0))
                .child(diff_cell(signed_bytes(delta), 96., delta))
                .child(diff_cell(signed_percent(&diff), 84., delta));
            list = list.child(row_view);
        }
        if total == 0 {
            list = list.child(
                view()
                    .w_full()
                    .h(px(80.))
                    .items_center()
                    .justify_center()
                    .child(
                        text(tr("analysis.none"))
                            .text_size(px(13.))
                            .text_color(|| theme().muted_foreground),
                    ),
            );
        }
        let mut pager = view()
            .w_full()
            .h(px(28.))
            .flex_row()
            .items_center()
            .justify_center()
            .gap_2();
        if total > PAGE {
            pager = pager
                .child(
                    button()
                        .w(px(24.))
                        .h(px(24.))
                        .items_center()
                        .justify_center()
                        .rounded(px(4.))
                        .hover(|style| style.bg(|| theme().accent))
                        .focus_visible(|style| style.outline(px(2.)).outline_color(|| theme().ring))
                        .accessibility_label(tr("panels.ohpm_prev_page"))
                        .test_id("package-diff-previous")
                        .disabled(current_page == 0)
                        .on_press(move || page.set(current_page.saturating_sub(1)))
                        .child(lucide_icon(Lucide::ChevronLeft, 14., || {
                            color(theme().foreground)
                        })),
                )
                .child(
                    text(format!("{} / {}", current_page + 1, pages))
                        .text_size(px(12.))
                        .text_color(|| theme().muted_foreground),
                )
                .child(
                    button()
                        .w(px(24.))
                        .h(px(24.))
                        .items_center()
                        .justify_center()
                        .rounded(px(4.))
                        .hover(|style| style.bg(|| theme().accent))
                        .focus_visible(|style| style.outline(px(2.)).outline_color(|| theme().ring))
                        .accessibility_label(tr("panels.ohpm_next_page"))
                        .test_id("package-diff-next")
                        .disabled(current_page + 1 >= pages)
                        .on_press(move || page.set(current_page + 1))
                        .child(lucide_icon(Lucide::ChevronRight, 14., || {
                            color(theme().foreground)
                        })),
                );
        }
        column()
            .test_id("package-compare-view")
            .flex_1()
            .w_full()
            .min_h(px(0.))
            .min_w(px(0.))
            .child(
                row()
                    .px_2()
                    .h(px(34.))
                    .border_b_1()
                    .border_color(|| theme().border)
                    .child(lucide_icon(Lucide::PackageSearch, 14., || {
                        color(theme().muted_foreground)
                    }))
                    .child(
                        text(format!("{} → {}", comparison.old_name, comparison.new_name))
                            .flex_1()
                            .min_w(px(0.))
                            .truncate()
                            .font_weight(FontWeight::MEDIUM)
                            .text_size(px(12.5)),
                    )
                    .child(
                        text(format!(
                            "{} {} → {}",
                            nsh_core::t!("analysis.size"),
                            bytes(comparison.old_archive_bytes),
                            bytes(comparison.new_archive_bytes)
                        ))
                        .text_size(px(11.5))
                        .text_color(|| theme().muted_foreground),
                    )
                    .child(
                        text(signed_bytes(total_delta))
                            .text_size(px(12.))
                            .text_color(move || diff_color(total_delta)),
                    ),
            )
            .child(filters)
            .child(header)
            .child(scroll().flex_1().w_full().min_h(px(0.)).child(list))
            .child(pager)
            .into_element()
    })
}

fn status_message(message: SharedString, error: bool) -> View {
    view()
        .w_full()
        .h_full()
        .flex_1()
        .items_center()
        .justify_center()
        .child(text(message).text_size(px(13.)).text_color(move || {
            if error {
                theme().destructive
            } else {
                theme().muted_foreground
            }
        }))
}

fn begin_compare(
    base: PathBuf,
    compare: Signal<CompareMode>,
    filter: Signal<DiffFilter>,
    page: Signal<usize>,
) {
    let service = app_services().build;
    crate::plugins::app_owner().run(move || {
        spawn(async move {
            let mut dialog = OpenDialog::files()
                .title(nsh_core::t!("analysis.compare_with_package"))
                .filter(FileFilter::new(
                    "HAP / HSP / HAR / APP / HQF",
                    ["hap", "hsp", "har", "app", "hqf"],
                ));
            if let Some(directory) = base.parent() {
                dialog = dialog.directory(directory.to_path_buf());
            }
            match pick_paths(dialog).await {
                Ok(Some(paths)) => {
                    let Some(target) = paths.into_iter().next() else {
                        return;
                    };
                    compare.set(CompareMode::Loading);
                    filter.set(DiffFilter::All);
                    page.set(0);
                    let result = blocking(move || service.compare_packages(&base, &target))
                        .await
                        .map_err(|error| error.to_string())
                        .and_then(|result| result.map_err(|error| error.to_string()));
                    match result {
                        Ok(comparison) => compare.set(CompareMode::Ready(Arc::new(comparison))),
                        Err(error) => compare.set(CompareMode::Failed(error)),
                    }
                }
                Ok(None) => {}
                Err(error) => compare.set(CompareMode::Failed(error)),
            }
        });
    });
}

fn extract_entry(archive: PathBuf, entry_path: String, file_name: String) {
    let service = app_services().build;
    crate::plugins::app_owner().run(move || {
        spawn(async move {
            let dialog = SaveDialog::new()
                .title(nsh_core::t!("analysis.extract_entry"))
                .file_name(file_name);
            match pick_save_path(dialog).await {
                Ok(Some(destination)) => {
                    let archive_path = archive.clone();
                    let entry = entry_path.clone();
                    let target = destination.clone();
                    let result = blocking(move || {
                        service.extract_package_entry(&archive_path, &entry, &target)
                    })
                    .await
                    .map_err(|error| error.to_string())
                    .and_then(|result| result.map_err(|error| error.to_string()));
                    match result {
                        Ok(_) => store::set_status_custom(format!(
                            "{}: {}",
                            nsh_core::t!("analysis.extracted"),
                            destination.display()
                        )),
                        Err(error) => store::set_status_custom(format!(
                            "{}: {error}",
                            nsh_core::t!("analysis.extract_failed")
                        )),
                    }
                }
                Ok(None) => {}
                Err(error) => store::set_status_custom(format!(
                    "{}: {error}",
                    nsh_core::t!("analysis.extract_failed")
                )),
            }
        });
    });
}

fn is_nested_package(segment: &str) -> bool {
    let lower = segment.to_ascii_lowercase();
    [".hap", ".hsp", ".hqf", ".har", ".app"]
        .iter()
        .any(|ext| lower.ends_with(ext))
}

fn entry_rest(entry_path: &str, module_hint: &str) -> (String, String) {
    let mut parts = entry_path
        .split('/')
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>();
    let mut module = module_hint.to_string();
    while parts.len() > 1 && is_nested_package(parts[0]) {
        let head = parts.remove(0);
        if let Some((stem, _)) = head.rsplit_once('.')
            && !stem.is_empty()
        {
            module = stem.to_string();
        }
    }
    (module, parts.join("/"))
}

fn source_candidates(entry_path: &str, module_hint: &str) -> Vec<String> {
    let (module, rest) = entry_rest(entry_path, module_hint);
    let normalized = rest.strip_prefix("package/").unwrap_or(&rest).to_string();
    let mut out: Vec<String> = Vec::new();
    let mut push = |value: String| {
        if !value.is_empty() && !out.contains(&value) {
            out.push(value);
        }
    };
    if rest == "module.json" || rest == "module.json5" {
        push(format!("{module}/src/main/module.json5"));
        push(format!("{module}/src/main/module.json"));
    }
    if let Some(stem) = rest.strip_suffix(".abc") {
        for ext in ["ets", "ts", "js"] {
            push(format!("{module}/src/main/{stem}.{ext}"));
            push(format!("{stem}.{ext}"));
        }
        push(format!("{module}/src/main/{rest}"));
    }
    if rest.starts_with("resources/") {
        push(format!("{module}/src/main/{rest}"));
        push(format!("AppScope/{rest}"));
        push(rest.clone());
    }
    if rest.starts_with("rawfile/") {
        push(format!("{module}/src/main/resources/{rest}"));
    }
    if normalized != rest {
        push(format!("{module}/{normalized}"));
        push(normalized.clone());
        push(format!("AppScope/{normalized}"));
    }
    push(format!("{module}/src/main/{rest}"));
    push(rest);
    out
}

fn normalize_relative(path: &str) -> String {
    path.replace('\\', "/")
}

fn resolve_package_source_from(
    files: &[(String, PathBuf)],
    entry_path: &str,
    module_hint: &str,
) -> Option<PathBuf> {
    let candidates = source_candidates(entry_path, module_hint);
    for candidate in &candidates {
        if let Some((_, path)) = files
            .iter()
            .find(|(relative, _)| normalize_relative(relative) == *candidate)
        {
            return Some(path.clone());
        }
    }
    for candidate in &candidates {
        if let Some((_, path)) = files
            .iter()
            .find(|(relative, _)| normalize_relative(relative).eq_ignore_ascii_case(candidate))
        {
            return Some(path.clone());
        }
    }
    let (_, rest) = entry_rest(entry_path, module_hint);
    let normalized = rest.strip_prefix("package/").unwrap_or(&rest);
    let rest_lower = rest.to_ascii_lowercase();
    let normalized_lower = normalized.to_ascii_lowercase();
    let abc_targets = rest.strip_suffix(".abc").map(|stem| {
        ["ets", "ts", "js"]
            .iter()
            .map(|ext| format!("{stem}.{ext}").to_ascii_lowercase())
            .collect::<Vec<_>>()
    });
    for (relative, full) in files {
        let relative = normalize_relative(relative).to_ascii_lowercase();
        let matched = if rest == "module.json" || rest == "module.json5" {
            relative.ends_with("/src/main/module.json5")
                || relative.ends_with("/src/main/module.json")
        } else if let Some(targets) = &abc_targets {
            targets
                .iter()
                .any(|target| relative == *target || relative.ends_with(&format!("/{target}")))
        } else {
            relative == rest_lower
                || relative.ends_with(&format!("/{rest_lower}"))
                || relative == normalized_lower
                || relative.ends_with(&format!("/{normalized_lower}"))
        };
        if matched {
            return Some(full.clone());
        }
    }
    None
}

fn resolve_package_source(entry_path: &str, module_hint: &str) -> Option<PathBuf> {
    resolve_package_source_from(&store::search_files(), entry_path, module_hint)
}

fn entry_menu(
    archive: Option<PathBuf>,
    entry_path: String,
    is_dir: bool,
    name: String,
    module_hint: String,
) -> Vec<AnyElement> {
    let mut items: Vec<AnyElement> = Vec::new();
    let extract_disabled = archive.is_none() || is_dir;
    let archive_for_extract = archive.clone();
    let entry_for_extract = entry_path.clone();
    items.push(
        context_menu_action(
            Some(Lucide::Download),
            tr("analysis.extract_entry"),
            None,
            move || extract_disabled,
            move || {
                if let Some(archive) = archive_for_extract.clone() {
                    extract_entry(archive, entry_for_extract.clone(), name.clone());
                }
            },
        )
        .into_element(),
    );
    let entry_for_copy = entry_path.clone();
    items.push(
        context_menu_action(
            Some(Lucide::Copy),
            tr("analysis.copy_path"),
            None,
            || false,
            move || {
                let label = nsh_core::t!("analysis.archive_path").to_string();
                store::copy_text_to_clipboard(&label, entry_for_copy.clone());
            },
        )
        .into_element(),
    );
    let source = resolve_package_source(&entry_path, &module_hint);
    let source_disabled = source.is_none();
    items.push(
        context_menu_action(
            Some(Lucide::ExternalLink),
            tr("analysis.jump_to_source"),
            None,
            move || source_disabled,
            move || {
                if let Some(path) = &source {
                    store::open_tab_by_path(path);
                } else {
                    store::set_status_custom(nsh_core::t!("analysis.source_not_found").to_string());
                }
            },
        )
        .into_element(),
    );
    items
}

fn format_timestamp(seconds: u64) -> String {
    chrono::DateTime::from_timestamp(seconds as i64, 0)
        .map(|time| {
            time.with_timezone(&chrono::Local)
                .format("%Y-%m-%d %H:%M")
                .to_string()
        })
        .unwrap_or_else(|| seconds.to_string())
}

fn profile_lines(profile: &PackageProfile, lines: &mut Vec<String>) {
    let dash = |value: &str| {
        if value.is_empty() {
            "—".to_owned()
        } else {
            value.to_owned()
        }
    };
    lines.push(format!(
        "{}    {}",
        nsh_core::t!("analysis.profile"),
        if profile.signed {
            nsh_core::t!("analysis.profile_signed")
        } else {
            nsh_core::t!("analysis.profile_unsigned")
        }
    ));
    if !profile.profile_type.is_empty() {
        lines.push(format!(
            "{}    {}",
            nsh_core::t!("analysis.profile_type"),
            profile.profile_type
        ));
    }
    lines.push(format!(
        "{}    {}",
        nsh_core::t!("analysis.bundle_name"),
        dash(&profile.bundle_name)
    ));
    if !profile.distribution_type.is_empty() {
        lines.push(format!(
            "{}    {}",
            nsh_core::t!("analysis.distribution_type"),
            profile.distribution_type
        ));
    }
    if !profile.version_name.is_empty() || profile.version_code.is_some() {
        let version = match (profile.version_name.as_str(), profile.version_code) {
            (name, Some(code)) if !name.is_empty() => format!("{name} ({code})"),
            (name, _) if !name.is_empty() => name.to_owned(),
            (_, Some(code)) => code.to_string(),
            _ => "—".to_owned(),
        };
        lines.push(format!(
            "{}    {version}",
            nsh_core::t!("analysis.profile_version")
        ));
    }
    if !profile.developer_id.is_empty() {
        lines.push(format!(
            "{}    {}",
            nsh_core::t!("analysis.developer_id"),
            profile.developer_id
        ));
    }
    if !profile.issuer.is_empty() {
        lines.push(format!(
            "{}    {}",
            nsh_core::t!("analysis.profile_issuer"),
            profile.issuer
        ));
    }
    if !profile.uuid.is_empty() {
        lines.push(format!(
            "{}    {}",
            nsh_core::t!("analysis.profile_uuid"),
            profile.uuid
        ));
    }
    if let (Some(before), Some(after)) = (profile.not_before, profile.not_after) {
        lines.push(format!(
            "{}    {} – {}",
            nsh_core::t!("analysis.validity"),
            format_timestamp(before),
            format_timestamp(after)
        ));
    }
    if !profile.apl.is_empty() {
        lines.push(format!(
            "{}    {}",
            nsh_core::t!("analysis.apl"),
            profile.apl
        ));
    }
    if !profile.app_feature.is_empty() {
        lines.push(format!(
            "{}    {}",
            nsh_core::t!("analysis.app_feature"),
            profile.app_feature
        ));
    }
    if let Some(cert) = &profile.certificate {
        lines.push(format!(
            "{}    {}    {}    {}    {}",
            nsh_core::t!("analysis.certificate"),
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
    for (key, values) in [
        ("analysis.allowed_acls", &profile.allowed_acls),
        (
            "analysis.restricted_permissions",
            &profile.restricted_permissions,
        ),
        ("analysis.capabilities", &profile.capabilities),
        ("analysis.debug_devices", &profile.device_ids),
    ] {
        if !values.is_empty() {
            lines.push(format!("{}    {}", nsh_core::t!(key), values.join(", ")));
        }
    }
    if !profile.device_id_type.is_empty() && !profile.device_ids.is_empty() {
        lines.push(format!(
            "{}    {}",
            nsh_core::t!("analysis.device_id_type"),
            profile.device_id_type
        ));
    }
}

#[allow(clippy::too_many_arguments)]
fn browse_panel(
    data: Signal<Arc<Report>>,
    expanded: Signal<HashSet<Vec<usize>>>,
    selection: Signal<Vec<usize>>,
    sort: Signal<(Sort, bool)>,
    page: Signal<usize>,
    detail: Signal<usize>,
    cols: Columns,
    query: Signal<String>,
    archive: Option<PathBuf>,
    module_hint: String,
    split: bool,
) -> impl IntoElement {
    let mut header = row()
        .gap_0()
        .flex_wrap()
        .h(move || px(if cols.narrow() { 47. } else { 25. }))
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
                    .min_w(px(0.))
                    .truncate()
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
            item.w(move || cols.width(0.))
                .justify_start()
                .test_id("package-file-name")
        } else {
            item.w(move || cols.width(width))
                .justify_end()
                .test_id(&format!("package-metric-{}", width as u32))
        };
        header = header.child(item);
    }
    let paths = computed(move || {
        let mut paths = vec![];
        let report = data.get();
        let query = query.get().trim().to_lowercase();
        if query.is_empty() {
            visible(
                &report.root,
                &expanded.get(),
                sort.get(),
                &mut vec![],
                &mut paths,
            );
        } else {
            filtered_visible(
                &report.root,
                "",
                sort.get(),
                &query,
                &mut vec![],
                &mut paths,
            );
        }
        paths
    });
    clamp_page(page, move || paths.with(Vec::len));
    let navigation = ArchiveNavigation {
        paths,
        expanded,
        selection,
        page,
        detail,
        focus: signal(None),
    };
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
                        let snapshot = data.get_untracked();
                        let item = entry(&snapshot.root, &path);
                        let folder = !item.children.is_empty();
                        let ratio = share(&snapshot.root, &path);
                        let entry_path = archive_path(&snapshot.root, &path);
                        let active =
                            move || selection.with(|selected| p.with(|path| path == selected));
                        let opened =
                            move || expanded.with(|open| p.with(|path| open.contains(path)));
                        let anchor = navigation.bind(path.clone(), folder);
                        let row_anchor_id = format!(
                            "package-entry-{}",
                            path.iter()
                                .map(|index| index.to_string())
                                .collect::<Vec<_>>()
                                .join("-")
                        );
                        let row_button = button()
                            .element_ref(&anchor)
                            .test_id(&row_anchor_id)
                            .w_full()
                            .h(move || px(if cols.narrow() { 42. } else { 21. }))
                            .px_2()
                            .flex_row()
                            .flex_wrap()
                            .items_center()
                            .gap_0()
                            .selected(active)
                            .on_press(move || {
                                anchor.focus();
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
                                    .w(move || cols.width(0.))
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
                            .child(cols.metric(bytes(item.size), 90.))
                            .child(cols.metric(
                                item.compressed.map(bytes).unwrap_or_else(|| "—".into()),
                                94.,
                            ))
                            .child(
                                view()
                                    .w(move || cols.width(124.))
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
                            );
                        let menu_archive = archive.clone();
                        let menu_entry = entry_path;
                        let menu_name = item.name.clone();
                        let menu_module = module_hint.clone();
                        with_context_menu(
                            view().w_full().min_w(px(0.)).child(row_button),
                            [dynamic(move || {
                                untracked(|| {
                                    entry_menu(
                                        menu_archive.clone(),
                                        menu_entry.clone(),
                                        folder,
                                        menu_name.clone(),
                                        menu_module.clone(),
                                    )
                                })
                            })],
                        )
                        .into_element()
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
    let tabs = scroll()
        .horizontal()
        .h(px(29.))
        .w_full()
        .child(tabs.min_w(px(440.)));
    let info = column().flex_1().child(tabs).child(dynamic(move || {
        let report = data.get();
        let selected = selection.get();
        let item = entry(&report.root, &selected);
        if detail.get() == 0
            && let Some(binary) = item.binary.as_deref()
        {
            return binary_view(item, binary);
        }
        if detail.get() == 0
            && let Some(image) = item.image.as_deref()
        {
            return image_preview(item, image);
        }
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
                    if let Some(version) = m.patch_version {
                        lines.push(format!(
                            "{}    {version}",
                            nsh_core::t!("analysis.patch_version")
                        ));
                    }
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
                            profile,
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
                            if let Some(profile) = profile {
                                profile_lines(profile, &mut lines);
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
                        "Rawfile" => nsh_core::t!("analysis.rawfile"),
                        "Other" => nsh_core::t!("analysis.other"),
                        "ArkTS (.abc)" => nsh_core::t!("analysis.category_abc"),
                        "Native (.so)" => nsh_core::t!("analysis.category_native"),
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
    view().w_full().flex_1().min_h(px(0.)).child(
        resizable_panel_group()
            .axis(Axis::Vertical)
            .handle_class("bg-border group-hover:bg-primary group-active:bg-primary")
            .child(
                resizable_panel().min_size(px(90.)).child(
                    view()
                        .size_full()
                        .flex_col()
                        .child(cols.table("package-files", files)),
                ),
            )
            .child(
                resizable_panel()
                    .size(Some(px(190.)))
                    .min_size(px(72.))
                    .child(info),
            ),
    )
}

fn body(report: Arc<Report>, split: bool, archive: Option<PathBuf>) -> impl IntoElement {
    let data = signal(report);
    let expanded = signal(HashSet::<Vec<usize>>::new());
    let selection = signal(Vec::<usize>::new());
    let sort = signal((Sort::Size, true));
    let page = signal(0usize);
    let detail = signal(0usize);
    let cols = Columns::new();
    let query = signal(String::new());
    let compare = signal(CompareMode::Idle);
    let diff_filter = signal(DiffFilter::All);
    let diff_page = signal(0usize);
    let module_hint = data.with_untracked(|report| {
        report
            .modules
            .first()
            .map(|module| module.name.clone())
            .unwrap_or_else(|| "entry".into())
    });
    let compare_base = archive.clone();
    let compare_available = archive.is_some();
    let toolbar = row()
        .test_id("package-toolbar")
        .h(px(34.))
        .px_2()
        .gap_2()
        .border_b_1()
        .border_color(|| theme().border)
        .child(
            text_field()
                .test_id("package-search")
                .flex_1()
                .min_w(px(60.))
                .h(px(24.))
                .placeholder(tr_string("analysis.filter_package"))
                .value(move || query.get())
                .on_change(move |value: &str| {
                    query.set(value.to_owned());
                    page.set(0);
                }),
        )
        .child(
            button()
                .test_id("package-compare")
                .h(px(24.))
                .px_2()
                .flex_row()
                .items_center()
                .gap_1()
                .rounded(px(4.))
                .hover(|style| style.bg(|| theme().accent))
                .focus_visible(|style| style.outline(px(2.)).outline_color(|| theme().ring))
                .disabled(move || {
                    !compare_available || matches!(compare.get(), CompareMode::Loading)
                })
                .on_press(move || {
                    if let Some(base) = compare_base.clone() {
                        begin_compare(base, compare, diff_filter, diff_page);
                    }
                })
                .child(lucide_icon(Lucide::PackageSearch, 13., || {
                    color(theme().muted_foreground)
                }))
                .child(
                    text(tr("analysis.compare_with_package"))
                        .text_size(px(12.))
                        .text_color(|| theme().foreground),
                ),
        )
        .child(when(
            move || !matches!(compare.get(), CompareMode::Idle),
            move || {
                button()
                    .test_id("package-compare-close")
                    .h(px(24.))
                    .px_2()
                    .rounded(px(4.))
                    .hover(|style| style.bg(|| theme().accent))
                    .focus_visible(|style| style.outline(px(2.)).outline_color(|| theme().ring))
                    .on_press(move || {
                        compare.set(CompareMode::Idle);
                        diff_filter.set(DiffFilter::All);
                        diff_page.set(0);
                    })
                    .child(
                        text(tr("analysis.close_comparison"))
                            .text_size(px(12.))
                            .text_color(|| theme().foreground),
                    )
            },
        ));
    let archive_for_content = archive;
    let module_for_content = module_hint;
    let content = dynamic(move || match compare.get() {
        CompareMode::Idle => {
            let report = data.get();
            let archive = archive_for_content.clone();
            column()
                .flex_1()
                .min_h(px(0.))
                .w_full()
                .child(category_bar(&report))
                .child(browse_panel(
                    data,
                    expanded,
                    selection,
                    sort,
                    page,
                    detail,
                    cols,
                    query,
                    archive,
                    module_for_content.clone(),
                    split,
                ))
                .into_element()
        }
        CompareMode::Loading => status_message(tr("analysis.loading")(), false).into_element(),
        CompareMode::Failed(message) => {
            status_message(SharedString::from(message), true).into_element()
        }
        CompareMode::Ready(comparison) => comparison_view(comparison, diff_filter, diff_page),
    });
    column()
        .size_full()
        .flex_col()
        .child(toolbar)
        .child(content)
}

fn number(s: String, width: f32) -> View {
    view()
        .w(px(width))
        .flex_row()
        .justify_end()
        .min_w(px(0.))
        .child(
            text(s)
                .min_w(px(0.))
                .truncate()
                .text_size(px(12.))
                .text_color(|| theme().foreground),
        )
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
            binary: Some(Box::new(PackageBinary::Layout {
                version: "24.0.0.0".into(),
                sections: vec![
                    open_deveco_core::PackageSection {
                        kind: PackageSectionKind::ClassIndex,
                        bytes: 20,
                        records: Some(5),
                    },
                    open_deveco_core::PackageSection {
                        kind: PackageSectionKind::BytecodeAndData,
                        bytes: 1004,
                        records: None,
                    },
                ],
            })),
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
            image: None,
            binary: None,
        };
        let report = Report {
            root: PackageEntry {
                name: "entry.hap".into(),
                size: 1024,
                compressed: Some(900),
                children: vec![dir],
                preview: None,
                image: None,
                binary: None,
            },
            signatures: vec![("entry.hap".into(), PackageSignature::Unsigned)],
            ..Default::default()
        };
        body(Arc::new(report), false, None)
    }

    #[test]
    fn narrow_archive_stacks_metrics_under_the_name() -> Result<(), String> {
        let mut cfg = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<PackageHarness>());
        cfg.viewport = nsh_engine::Size::new(px(322.), px(510.));
        let mut ui = nsh_testing::Headless::start(cfg).unwrap();
        ui.wait_for("ets")?;
        ui.press("ets")?;
        ui.wait_for("modules.abc")?;
        ui.press("modules.abc")?;
        ui.wait_for("Class index")?;
        for id in ["id:package-files", "id:package-sections"] {
            assert!(ui.screen().layout(id)?.unwrap().bounds.size.width.0 <= 322.);
        }
        let name = ui.screen().layout("id:package-file-name")?.unwrap().bounds;
        let percent = ui.screen().layout("id:package-metric-124")?.unwrap().bounds;
        assert!(percent.top() >= name.bottom());
        assert!(percent.right().0 <= 322.);
        Ok(())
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
        ui.press_key("down")?;
        ui.wait_for("id:package-binary")?;
        ui.press_key("down")?;
        ui.wait_for("id:package-preview")?;
        ui.press_key("up")?;
        ui.wait_for("id:package-binary")?;
        ui.press_key("left")?;
        ui.wait_for_gone("id:package-binary", std::time::Duration::from_secs(1))?;
        ui.press_key("left")?;
        ui.wait_for_gone("modules.abc", std::time::Duration::from_secs(1))?;
        ui.press_key("right")?;
        ui.wait_for("modules.abc")?;
        ui.press_key("right")?;
        ui.wait_for("id:package-binary")?;
        ui.wait_for("Class index")?;
        ui.wait_for("20 B")?;
        ui.press("Overview")?;
        ui.wait_for_gone("id:package-binary", std::time::Duration::from_secs(1))?;
        ui.press("Preview")?;
        ui.wait_for("24.0.0.0")?;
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

    fn rich_report() -> Report {
        let certificate = open_deveco_core::CertificateInfo {
            subject: "CN=Demo App".into(),
            issuer: "CN=Demo Root".into(),
            valid_from: "2026-01-01T00:00:00Z".into(),
            valid_until: "2027-01-01T00:00:00Z".into(),
            valid_now: true,
            sha256: "AA:BB:CC".into(),
        };
        let profile = PackageProfile {
            signed: true,
            profile_type: "debug".into(),
            distribution_type: "os_integration".into(),
            bundle_name: "org.demo".into(),
            developer_id: "OpenHarmony".into(),
            app_identifier: "app-1".into(),
            apl: "normal".into(),
            app_feature: "hos_normal_app".into(),
            issuer: "OpenHarmony".into(),
            uuid: "u-1".into(),
            version_name: "1.0.0".into(),
            version_code: Some(1),
            not_before: Some(0),
            not_after: Some(4_100_000_000),
            certificate: Some(certificate.clone()),
            allowed_acls: vec!["ohos.permission.SECURE".into()],
            restricted_permissions: vec!["ohos.permission.CAMERA".into()],
            capabilities: vec!["ohos.permission.kernel.SUPPORT_PLUGIN".into()],
            device_id_type: "udid".into(),
            device_ids: vec!["UDID-123".into()],
        };
        Report {
            root: PackageEntry {
                name: "entry.hap".into(),
                size: 208,
                compressed: Some(170),
                children: vec![
                    PackageEntry {
                        name: "modules.abc".into(),
                        size: 128,
                        compressed: Some(100),
                        ..Default::default()
                    },
                    PackageEntry {
                        name: "libdemo.so".into(),
                        size: 64,
                        compressed: Some(50),
                        ..Default::default()
                    },
                    PackageEntry {
                        name: "icon.png".into(),
                        size: 16,
                        compressed: Some(12),
                        image: Some(Box::new(PackageImage {
                            width: 2,
                            height: 2,
                            rgba: Some(vec![255; 16]),
                            svg: None,
                        })),
                        ..Default::default()
                    },
                ],
                ..Default::default()
            },
            categories: [
                ("ArkTS (.abc)".into(), 128),
                ("Native (.so)".into(), 64),
                ("Resources".into(), 16),
            ]
            .into_iter()
            .collect(),
            modules: vec![open_deveco_core::ModuleSummary {
                name: "entry".into(),
                bundle: "org.demo".into(),
                ..Default::default()
            }],
            signatures: vec![(
                "entry.hap".into(),
                PackageSignature::Verified {
                    version: 3,
                    algorithm: "ECDSA_SHA256".into(),
                    certificates: vec![certificate],
                    profile: Some(Box::new(profile)),
                },
            )],
            ..Default::default()
        }
    }

    #[component]
    fn RichPackageHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        view()
            .size_full()
            .flex_col()
            .child(view().flex_1().min_h(px(0.)).child(body(
                Arc::new(rich_report()),
                false,
                Some(PathBuf::from("/tmp/entry.hap")),
            )))
            .child(
                text(store::status_message)
                    .test_id("package-status")
                    .text_size(px(11.)),
            )
    }

    struct RestoreServices(open_deveco_core::AppServices);

    impl Drop for RestoreServices {
        fn drop(&mut self) {
            crate::services::set_app_services(self.0.clone());
        }
    }

    struct MockPackageBuild {
        comparison: PackageComparison,
        calls: Arc<std::sync::Mutex<Vec<String>>>,
    }

    impl open_deveco_core::BuildService for MockPackageBuild {
        fn name(&self) -> &'static str {
            "mock-package-build"
        }
        fn sync_project(&self, _: &Path) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }
        fn build(
            &self,
            _: &Path,
            _: open_deveco_core::BuildTarget,
            _: bool,
        ) -> open_deveco_core::CoreResult<open_deveco_core::BuildArtifact> {
            Err(open_deveco_core::CoreError::NotImplemented("build"))
        }
        fn compare_packages(
            &self,
            base: &Path,
            target: &Path,
        ) -> open_deveco_core::CoreResult<PackageComparison> {
            self.calls.lock().unwrap().push(format!(
                "compare:{}:{}",
                base.display(),
                target.display()
            ));
            Ok(self.comparison.clone())
        }
        fn extract_package_entry(
            &self,
            _: &Path,
            entry: &str,
            destination: &Path,
        ) -> open_deveco_core::CoreResult<u64> {
            std::fs::write(destination, entry.as_bytes())
                .map_err(|error| open_deveco_core::CoreError::InvalidInput(error.to_string()))?;
            self.calls.lock().unwrap().push(format!("extract:{entry}"));
            Ok(entry.len() as u64)
        }
    }

    fn install_build(build: Arc<MockPackageBuild>) -> RestoreServices {
        let previous = crate::services::app_services();
        let mut services = crate::services::test_services();
        let build: Arc<dyn open_deveco_core::BuildService> = build;
        services.build = build;
        crate::services::set_app_services(services);
        RestoreServices(previous)
    }

    #[test]
    fn filters_package_tree_and_previews_images_inline() -> Result<(), String> {
        let mut cfg =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<RichPackageHarness>());
        cfg.viewport = nsh_engine::Size::new(px(900.), px(560.));
        let mut ui = nsh_testing::Headless::start(cfg).unwrap();
        ui.wait_for("id:package-categories")?;
        ui.wait_for("Rawfile")?;
        ui.wait_for("ArkTS (.abc)")?;
        ui.wait_for("modules.abc")?;
        ui.type_text("id:package-search", "icon")?;
        ui.wait_for("icon.png")?;
        ui.wait_for_gone("modules.abc", std::time::Duration::from_secs(1))?;
        ui.wait_for_gone("libdemo.so", std::time::Duration::from_secs(1))?;
        ui.press("icon.png")?;
        ui.wait_for("id:package-image")?;
        ui.wait_for("2 × 2 px")?;
        Ok(())
    }

    #[test]
    fn signatures_tab_lists_profile_bundle_acl_and_debug_udids() -> Result<(), String> {
        let mut cfg =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<RichPackageHarness>());
        cfg.viewport = nsh_engine::Size::new(px(900.), px(560.));
        let mut ui = nsh_testing::Headless::start(cfg).unwrap();
        ui.wait_for("Signatures")?;
        ui.press("Signatures")?;
        ui.wait_for("Provisioning Profile    Profile signature verified")?;
        ui.wait_for("Bundle name    org.demo")?;
        ui.wait_for("App distribution type    os_integration")?;
        ui.wait_for("Allowed ACLs    ohos.permission.SECURE")?;
        ui.wait_for("Restricted permissions    ohos.permission.CAMERA")?;
        ui.wait_for("Debug device UDIDs    UDID-123")?;
        ui.wait_for("Certificate    Subject    CN=Demo App    Issuer    CN=Demo Root")?;
        Ok(())
    }

    #[test]
    fn context_menu_extracts_copies_paths_and_compares_packages() -> Result<(), String> {
        let calls = Arc::new(std::sync::Mutex::new(Vec::new()));
        let comparison = PackageComparison {
            old_name: "entry.hap".into(),
            new_name: "target.hap".into(),
            old_archive_bytes: 208,
            new_archive_bytes: 500,
            entries: vec![
                PackageDiffEntry {
                    path: "modules.abc".into(),
                    old_size: Some(100),
                    new_size: Some(400),
                    ..Default::default()
                },
                PackageDiffEntry {
                    path: "libdemo.so".into(),
                    old_size: Some(200),
                    new_size: Some(200),
                    ..Default::default()
                },
                PackageDiffEntry {
                    path: "icon.png".into(),
                    old_size: Some(30),
                    new_size: None,
                    ..Default::default()
                },
                PackageDiffEntry {
                    path: "added.bin".into(),
                    old_size: None,
                    new_size: Some(10),
                    ..Default::default()
                },
            ],
        };
        let mock = Arc::new(MockPackageBuild {
            comparison,
            calls: calls.clone(),
        });
        let _restore = install_build(mock);
        let mut cfg =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<RichPackageHarness>());
        cfg.environment.os = nsh_core::platform::Os::MacOs;
        cfg.environment.idiom = nsh_core::platform::Idiom::Desktop;
        cfg.viewport = nsh_engine::Size::new(px(900.), px(560.));
        let mut ui = nsh_testing::Headless::start(cfg).unwrap();
        ui.wait_for("id:package-entry-0")?;
        ui.right_click("id:package-entry-0")?;
        ui.wait_for("Extract Entry...")?;
        ui.wait_for("Copy Path")?;
        ui.wait_for("Jump to Project Source")?;
        ui.press("Copy Path")?;
        ui.wait_until(
            "copy archive path",
            std::time::Duration::from_secs(2),
            |screen| screen.clipboard() == Some("modules.abc"),
        )?;

        let destination = std::env::temp_dir().join("open-deveco-package-extract-test.bin");
        let _ = std::fs::remove_file(&destination);
        ui.on_pick_save_path(Some(destination.clone()))?;
        ui.right_click("id:package-entry-0")?;
        ui.wait_for("Extract Entry...")?;
        ui.press("Extract Entry...")?;
        ui.wait_until(
            "extract package entry",
            std::time::Duration::from_secs(2),
            |_| {
                calls
                    .lock()
                    .unwrap()
                    .iter()
                    .any(|call| call == "extract:modules.abc")
            },
        )?;
        assert_eq!(std::fs::read(&destination).unwrap(), b"modules.abc");
        let _ = std::fs::remove_file(&destination);

        ui.on_pick_paths(vec![PathBuf::from("/tmp/target.hap")])?;
        ui.press("id:package-compare")?;
        ui.wait_for("id:package-compare-view")?;
        ui.wait_for("Old Size")?;
        ui.wait_for("Diff Bytes")?;
        ui.wait_for("id:package-diff-largest")?;
        assert_eq!(
            calls.lock().unwrap().as_slice(),
            &[
                "extract:modules.abc".to_owned(),
                "compare:/tmp/entry.hap:/tmp/target.hap".to_owned()
            ]
        );
        ui.press("id:package-diff-added")?;
        ui.wait_for("added.bin")?;
        ui.wait_for_gone("modules.abc", std::time::Duration::from_secs(1))?;
        ui.press("id:package-diff-grown")?;
        ui.wait_for("modules.abc")?;
        ui.wait_for_gone("added.bin", std::time::Duration::from_secs(1))?;
        ui.press("id:package-compare-close")?;
        ui.wait_for_gone("id:package-compare-view", std::time::Duration::from_secs(1))?;
        Ok(())
    }

    #[test]
    fn project_source_lookup_maps_archive_entries_and_falls_back_by_suffix() {
        let files = vec![
            (
                "entry/src/main/ets/pages/Index.ets".to_owned(),
                PathBuf::from("/work/entry/src/main/ets/pages/Index.ets"),
            ),
            (
                "entry/src/main/module.json5".to_owned(),
                PathBuf::from("/work/entry/src/main/module.json5"),
            ),
            (
                "entry/src/main/resources/base/media/icon.png".to_owned(),
                PathBuf::from("/work/entry/src/main/resources/base/media/icon.png"),
            ),
        ];
        assert_eq!(
            resolve_package_source_from(&files, "ets/pages/Index.abc", "entry"),
            Some(PathBuf::from("/work/entry/src/main/ets/pages/Index.ets"))
        );
        assert_eq!(
            resolve_package_source_from(&files, "entry.hap/module.json", "entry"),
            Some(PathBuf::from("/work/entry/src/main/module.json5"))
        );
        assert_eq!(
            resolve_package_source_from(&files, "resources/base/media/icon.png", "feature"),
            Some(PathBuf::from(
                "/work/entry/src/main/resources/base/media/icon.png"
            ))
        );
        assert!(resolve_package_source_from(&files, "libs/libother.so", "entry").is_none());
    }

    #[test]
    fn percent_sort_is_distinct_from_size_sort() {
        assert!(Sort::Percent != Sort::Size);
    }
}
