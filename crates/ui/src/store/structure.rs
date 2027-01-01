//! UI state and projections for the Structure tree. All syntax comes from LSP.
use super::{requests::Query, *};
use crate::plugins::EditorTarget;
use nsh_base::editor::{EditorPosition, EditorSelection};
use open_deveco_core::{StructureSymbol, TextPosition, TextRange};

#[derive(Clone)]
pub(crate) struct Options {
    pub sort: bool,
    pub group: bool,
    pub fields: bool,
    pub from_source: bool,
    pub to_source: bool,
    folded: bool,
    exceptions: HashSet<usize>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            sort: false,
            group: true,
            fields: true,
            from_source: true,
            to_source: true,
            folded: false,
            exceptions: HashSet::new(),
        }
    }
}

impl Options {
    pub fn toggle(&mut self, index: usize) {
        if !self.exceptions.remove(&index) {
            self.exceptions.insert(index);
        }
    }

    pub fn fold_all(&mut self, folded: bool) {
        self.folded = folded;
        self.exceptions.clear();
    }

    fn reveal(&mut self, items: &[StructureSymbol], index: usize) {
        let mut depth = items[index].symbol.depth;
        for i in (0..index).rev() {
            if depth == 0 {
                break;
            }
            if items[i].symbol.depth < depth {
                if self.folded {
                    self.exceptions.insert(i);
                } else {
                    self.exceptions.remove(&i);
                }
                depth = items[i].symbol.depth;
            }
        }
    }
}

pub(crate) fn options() -> Signal<Options> {
    crate::projects::local::<Options>()
}

// Providers that only implement the original outline API still support the
// same view. Use their one-based line, refining the column if the name occurs.
fn fallback(symbols: Vec<OutlineSymbol>, text: &str) -> Vec<StructureSymbol> {
    if symbols.is_empty() {
        return Vec::new();
    }
    let lines = text.lines().collect::<Vec<_>>();
    let mut parents: Vec<usize> = Vec::new();
    let mut entries: Vec<StructureSymbol> = Vec::with_capacity(symbols.len());
    for symbol in symbols {
        let line = symbol.line.saturating_sub(1);
        let column = lines
            .get(line as usize)
            .and_then(|row| {
                row.find(&symbol.name)
                    .map(|at| row[..at].encode_utf16().count() as u32)
            })
            .unwrap_or_default();
        let start = TextPosition { line, column: 0 };
        while let Some(&i) = parents
            .last()
            .filter(|&&i| entries[i].symbol.depth >= symbol.depth)
        {
            entries[i].range.end = start;
            parents.pop();
        }
        parents.push(entries.len());
        entries.push(StructureSymbol {
            symbol,
            detail: String::new(),
            selection: TextPosition { line, column },
            range: TextRange {
                start,
                end: TextPosition {
                    line: u32::MAX,
                    column: 0,
                },
            },
        });
    }
    entries
}

fn build_symbols() -> Memo<Vec<StructureSymbol>> {
    let rich = signal(Vec::new());
    let loaded_path = signal(None);
    let snapshot = computed(active_file_snapshot);
    let prefs = options();
    nsh_core::element::cleanup(move || Query::Structure.cancel());
    effect(move || {
        let document = snapshot.get();
        untracked(|| {
            Query::Structure.cancel();
            let Some((path, content)) = document.filter(|(_, text)| !text.is_empty()) else {
                loaded_path.set(None);
                rich.set(Vec::new());
                return;
            };
            if loaded_path.with_untracked(|p| p.as_ref() != Some(&path)) {
                rich.set(Vec::new());
                loaded_path.set(Some(path.clone()));
                prefs.update(|o| o.fold_all(false));
            }
            let lsp = app_services().lsp;
            Query::Structure.schedule(
                move |_, _| {
                    lsp.structure_symbols(&path, &format::display(content))
                        .map_err(|e| e.to_string())
                },
                move |reply| match reply {
                    Ok(items) => rich.set(items),
                    Err(error) => {
                        rich.set(Vec::new());
                        log::warn!("Structure: {error}");
                    }
                },
            );
        });
    });
    let outline = computed(outline_symbols);
    computed(move || {
        if !rich.with(Vec::is_empty) {
            return rich.get();
        }
        let Some((_, text)) = snapshot.get() else {
            return Vec::new();
        };
        fallback(outline.get(), &format::display(text))
    })
}

// The Structure panel and the transient File Structure popup share one LSP
// query and fallback so both observe the same unsaved document snapshot.
#[derive(Clone, Copy, Default)]
struct SymbolsCache(Option<Memo<Vec<StructureSymbol>>>);

pub(crate) fn symbols() -> Memo<Vec<StructureSymbol>> {
    // Unit tests without a project scope own their reactive graph per window;
    // caching a memo in the global fallback would outlive that owner.
    if crate::projects::scope().is_none() {
        return build_symbols();
    }
    let cache = crate::projects::local::<SymbolsCache>();
    if let Some(memo) = cache.get_untracked().0 {
        return memo;
    }
    let memo = crate::projects::owner()
        .filter(|owner| owner.is_live())
        .map(|owner| owner.run(build_symbols))
        .unwrap_or_else(build_symbols);
    cache.set(SymbolsCache(Some(memo)));
    memo
}

#[derive(Clone, PartialEq)]
pub(crate) struct Row {
    pub index: usize,
    pub matches: bool,
    pub item: StructureSymbol,
    pub expanded: Option<bool>,
}

fn kind(item: &StructureSymbol) -> &str {
    item.symbol
        .kind
        .split_whitespace()
        .next_back()
        .unwrap_or_default()
}

fn is_field(item: &StructureSymbol) -> bool {
    matches!(
        kind(item),
        "field" | "property" | "key" | "variable" | "const" | "let"
    )
}

fn matches_query(item: &StructureSymbol, query: &str) -> bool {
    if query.is_empty() {
        return true;
    }
    let code_label = super::document_symbol_code_label(&item.symbol);
    let label_text = code_label.as_ref().map(|l| l.text()).unwrap_or_default();
    let label_filter = code_label
        .as_ref()
        .and_then(|l| l.filter_text())
        .unwrap_or_default();
    [
        item.symbol.name.as_str(),
        item.symbol.kind.as_str(),
        item.detail.as_str(),
        label_text.as_str(),
        label_filter.as_str(),
    ]
    .iter()
    .any(|s| !s.is_empty() && s.to_lowercase().contains(query))
}

// Build sibling lists from depth order. The last slot holds top-level entries.
fn hierarchy(items: &[StructureSymbol]) -> Vec<Vec<usize>> {
    let root = items.len();
    let mut children = vec![Vec::new(); root + 1];
    let mut path: Vec<usize> = Vec::new();
    for (i, item) in items.iter().enumerate() {
        while path
            .last()
            .is_some_and(|&p| items[p].symbol.depth >= item.symbol.depth)
        {
            path.pop();
        }
        children[path.last().copied().unwrap_or(root)].push(i);
        path.push(i);
    }
    children
}

fn first_popup_match(items: &[StructureSymbol], query: &str) -> usize {
    popup_visible(items, query)
        .iter()
        .position(|row| row.matches)
        .unwrap_or(0)
}

// Source-ordered rows for the transient File Structure popup. Top-level
// declarations start expanded so members remain directly reachable, while
// nested ArkUI containers stay collapsed until disclosed. While filtering, the
// ancestor chain of matching symbols stays visible and expanded; disclosure
// overrides are ignored during search.
pub(crate) fn popup_visible(items: &[StructureSymbol], query: &str) -> Vec<Row> {
    popup_visible_with(items, query, &HashMap::new())
}

pub(crate) fn popup_visible_with(
    items: &[StructureSymbol],
    query: &str,
    disclosure: &HashMap<usize, bool>,
) -> Vec<Row> {
    let query = query.trim().to_lowercase();
    let root = items.len();
    let mut children = hierarchy(items);
    let mut rows = Vec::new();
    if !query.is_empty() {
        let mut matches = vec![false; root];
        let mut keep = vec![false; root];
        for i in (0..root).rev() {
            children[i].retain(|&child| keep[child]);
            let item = &items[i];
            matches[i] = matches_query(item, &query);
            keep[i] = matches[i] || !children[i].is_empty();
        }
        children[root].retain(|&child| keep[child]);
        let mut pending = children[root].clone();
        pending.reverse();
        while let Some(index) = pending.pop() {
            let has_children = !children[index].is_empty();
            pending.extend(children[index].iter().rev().copied());
            rows.push(Row {
                index,
                matches: matches[index],
                item: items[index].clone(),
                expanded: has_children.then_some(true),
            });
        }
        return rows;
    }
    let mut pending = children[root].clone();
    pending.reverse();
    while let Some(index) = pending.pop() {
        let has_children = !children[index].is_empty();
        let expanded = has_children.then(|| {
            disclosure
                .get(&index)
                .copied()
                .unwrap_or(items[index].symbol.depth == 0)
        });
        if expanded == Some(true) {
            pending.extend(children[index].iter().rev().copied());
        }
        rows.push(Row {
            index,
            matches: true,
            item: items[index].clone(),
            expanded,
        });
    }
    rows
}

// Languages that model type inheritance expose the option. The popup still
// reuses document symbols, so providers without inherited data simply omit it.
pub(crate) fn language_supports_inherited(language: open_deveco_core::LanguageId) -> bool {
    matches!(
        language,
        open_deveco_core::LanguageId::ArkTs
            | open_deveco_core::LanguageId::TypeScript
            | open_deveco_core::LanguageId::Cpp
            | open_deveco_core::LanguageId::Cangjie
            | open_deveco_core::LanguageId::Rust
    )
}

pub(crate) fn supports_inherited_members() -> bool {
    pane_path(focused_group())
        .is_some_and(|path| language_supports_inherited(language_for_path(&path)))
}

#[derive(Clone, Copy, Default, PartialEq)]
struct PopupOpen(bool);

#[derive(Clone, Default, PartialEq)]
struct PopupForm {
    query: String,
    selected: usize,
    inherited: bool,
    expanded: HashMap<usize, bool>,
}

fn popup_open_signal() -> Signal<PopupOpen> {
    crate::projects::local::<PopupOpen>()
}

fn popup_form() -> Signal<PopupForm> {
    crate::projects::local::<PopupForm>()
}

pub(crate) fn popup_open() -> bool {
    popup_open_signal().with(|state| state.0)
}

pub(crate) fn open_popup() {
    popup_form().set(PopupForm::default());
    popup_open_signal().set(PopupOpen(true));
}

pub(crate) fn close_popup() {
    popup_open_signal().set(PopupOpen(false));
}

pub(crate) fn cancel_popup() {
    close_popup();
    crate::projects::after_render(|| EditorTarget::active().focus_source());
}

fn popup_restored_selection(
    items: &[StructureSymbol],
    selected: Option<&StructureSymbol>,
) -> usize {
    selected
        .and_then(|symbol| {
            popup_visible(items, "")
                .iter()
                .position(|row| row.item == *symbol)
        })
        .unwrap_or(0)
}

/// Escape clears an active filter first, restoring the unfiltered tree while
/// keeping the selected symbol selected by identity. A second Escape closes
/// the popup and returns focus to the editor.
pub(crate) fn escape_popup(items: Memo<Vec<StructureSymbol>>, selected: Option<StructureSymbol>) {
    if popup_query().trim().is_empty() {
        cancel_popup();
        return;
    }
    let restored = items.with_untracked(|items| popup_restored_selection(items, selected.as_ref()));
    popup_form().update(|form| {
        form.query.clear();
        form.selected = restored;
    });
}

pub(crate) fn popup_query() -> String {
    popup_form().with(|form| form.query.clone())
}

pub(crate) fn set_popup_query(query: String) {
    let selected = symbols().with_untracked(|items| first_popup_match(items, &query));
    popup_form().update(|form| {
        form.query = query;
        form.selected = selected;
    });
}

pub(crate) fn popup_selected() -> usize {
    popup_form().with(|form| form.selected)
}

pub(crate) fn set_popup_selected(index: usize) {
    popup_form().update(|form| form.selected = index);
}

pub(crate) fn move_popup_selection(delta: isize, len: usize) {
    if len == 0 {
        return;
    }
    popup_form().update(|form| {
        let current = form.selected.min(len - 1) as isize;
        form.selected = (current + delta).rem_euclid(len as isize) as usize;
    });
}

pub(crate) fn popup_expanded() -> HashMap<usize, bool> {
    popup_form().with(|form| form.expanded.clone())
}

pub(crate) fn set_popup_expanded(index: usize, expanded: bool) {
    popup_form().update(|form| {
        form.expanded.insert(index, expanded);
    });
}

// Left/right follow tree disclosure: right expands a collapsed container or
// enters its first child, left collapses an expanded container or returns to
// the parent row. Neither action previews or jumps, so the source caret stays.
pub(crate) fn move_popup_horizontally(rows: &[Row], forward: bool) {
    let selected = popup_selected();
    let Some(row) = rows.get(selected) else {
        return;
    };
    if forward {
        match row.expanded {
            Some(false) => set_popup_expanded(row.index, true),
            Some(true) => {
                if rows
                    .get(selected + 1)
                    .is_some_and(|child| child.item.symbol.depth > row.item.symbol.depth)
                {
                    set_popup_selected(selected + 1);
                }
            }
            None => {}
        }
    } else if row.expanded == Some(true) {
        set_popup_expanded(row.index, false);
    } else {
        let parent = rows[..selected]
            .iter()
            .rposition(|parent| parent.item.symbol.depth < row.item.symbol.depth);
        if let Some(parent) = parent {
            set_popup_selected(parent);
        }
    }
}

pub(crate) fn popup_inherited() -> bool {
    popup_form().with(|form| form.inherited)
}

pub(crate) fn toggle_popup_inherited() {
    popup_form().update(|form| {
        form.inherited = !form.inherited;
        form.selected = 0;
    });
}

// Build the sibling lists before filtering or sorting. A matching descendant
// keeps its path visible without overwriting the user's disclosure choices.
pub(crate) fn visible(items: &[StructureSymbol], options: &Options, query: &str) -> Vec<Row> {
    let root = items.len();
    let mut children = hierarchy(items);
    let query = query.trim().to_lowercase();
    let mut keep = vec![true; root];
    let mut matches = vec![true; root];
    for i in (0..root).rev().chain(std::iter::once(root)) {
        let siblings = &mut children[i];
        siblings.retain(|&child| keep[child]);
        if options.sort || options.group {
            siblings.sort_by_cached_key(|&child| {
                let item = &items[child];
                (
                    options.group && is_field(item),
                    if options.group {
                        match kind(item) {
                            "class" | "struct" | "interface" | "enum" | "type" => "type",
                            other => other,
                        }
                    } else {
                        ""
                    },
                    options.sort.then(|| item.symbol.name.to_lowercase()),
                )
            });
        }
        if i == root {
            continue;
        }
        let item = &items[i];
        matches[i] = matches_query(item, &query);
        keep[i] = (options.fields || !is_field(item)) && (matches[i] || !siblings.is_empty());
    }
    let mut pending = std::mem::take(&mut children[root]);
    pending.reverse();
    let mut rows = Vec::new();
    while let Some(index) = pending.pop() {
        let expanded = (!children[index].is_empty())
            .then(|| !query.is_empty() || (options.folded == options.exceptions.contains(&index)));
        if expanded == Some(true) {
            pending.extend(children[index].iter().rev().copied());
        }
        rows.push(Row {
            index,
            matches: matches[index],
            item: items[index].clone(),
            expanded,
        });
    }
    rows
}

fn current(items: &[StructureSymbol], (line, column): (u32, u32), fields: bool) -> Option<usize> {
    let cursor = (line.saturating_sub(1), column.saturating_sub(1));
    let point = |p: TextPosition| (p.line, p.column);
    items.iter().rposition(|item| {
        (fields || !is_field(item))
            && point(item.range.start) <= cursor
            && cursor < point(item.range.end)
    })
}

pub(crate) fn selection(
    items: Memo<Vec<StructureSymbol>>,
    prefs: Signal<Options>,
) -> Signal<Option<usize>> {
    let selected = signal(None);
    let flags = computed(move || prefs.with(|o| (o.from_source, o.fields)));
    let cursor = computed(editor_cursor_pos);
    let path = computed(|| pane_path(focused_group()));
    effect(move || {
        path.get();
        selected.set(None);
    });
    effect(move || {
        let (follow, fields) = flags.get();
        if follow {
            let pos = cursor.get();
            items.with(|list| {
                let index = current(list, pos, fields);
                if let Some(i) = index
                    && index != selected.get_untracked()
                    && prefs.with_untracked(|o| o.folded || !o.exceptions.is_empty())
                {
                    prefs.update(|o| o.reveal(list, i));
                }
                selected.set(index);
            });
        }
    });
    selected
}

// The editor jump queue takes focus. Previewing a row via arrow keys must
// instead move the caret in-place so the next arrow still belongs to the tree.
pub(crate) fn preview(at: TextPosition) {
    let editor = EditorTarget::active();
    if let Some((_, api)) = editor.api() {
        api.scroll_to_line(at.line);
        api.set_selections(vec![EditorSelection::caret(EditorPosition::new(
            at.line, at.column,
        ))]);
    }
    state().update(|s| {
        s.pending_jump = None;
        let target = (at.line + 1, at.column + 1);
        if (s.editor_cursor_line, s.editor_cursor_col) != target {
            navigation::remember(s);
        }
        (s.cursor_line, s.cursor_column) = (at.line, at.column);
        (s.editor_cursor_line, s.editor_cursor_col) = target;
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> Vec<StructureSymbol> {
        fallback(
            [
                ("Page", "@Entry @Component struct", 0),
                ("title", "@State private field", 1),
                ("z", "method", 1),
                ("inner", "function", 2),
                ("a", "public method", 1),
                ("Another", "class", 0),
            ]
            .into_iter()
            .enumerate()
            .map(|(i, (name, kind, depth))| OutlineSymbol {
                name: name.to_owned(),
                kind: kind.to_owned(),
                depth,
                line: i as u32 + 1,
                ..Default::default()
            })
            .collect(),
            "struct Page {\n @State private title\n z(){\n  function inner(){} }\n a(){} }\nclass Another {}",
        )
    }

    #[test]
    fn siblings_sort_independently_and_filters_preserve_the_ancestor_chain() {
        let items = fixture();
        let order = |o: &Options, query| {
            visible(&items, o, query)
                .into_iter()
                .map(|r| r.index)
                .collect::<Vec<_>>()
        };
        let mut opts = Options::default();
        assert_eq!(order(&opts, ""), [0, 2, 3, 4, 1, 5]);
        opts.sort = true;
        assert_eq!(order(&opts, ""), [5, 0, 4, 2, 3, 1]);
        opts.group = false;
        assert_eq!(order(&opts, ""), [5, 0, 4, 1, 2, 3]);
        opts.toggle(2);
        assert_eq!(order(&opts, " INNER "), [0, 2, 3]);
        assert_eq!(order(&opts, "@state"), [0, 1]);
        opts.fields = false;
        assert!(order(&opts, "@state").is_empty());
        assert_eq!(order(&opts, ""), [5, 0, 4, 2]);
    }

    #[test]
    fn inherited_members_option_follows_language_capability() {
        use open_deveco_core::LanguageId;
        assert!(language_supports_inherited(LanguageId::ArkTs));
        assert!(language_supports_inherited(LanguageId::TypeScript));
        assert!(language_supports_inherited(LanguageId::Cpp));
        assert!(!language_supports_inherited(LanguageId::Json5));
        assert!(!language_supports_inherited(LanguageId::PlainText));
    }

    #[test]
    fn popup_rows_expand_containers_filter_and_preserve_source_order() {
        let items = fixture();
        let all = popup_visible(&items, "");
        assert_eq!(
            all.iter().map(|row| row.index).collect::<Vec<_>>(),
            [0, 1, 2, 4, 5]
        );
        assert!(all.iter().all(|row| row.matches));
        assert_eq!(all[0].expanded, Some(true));
        assert_eq!(all[2].expanded, Some(false));
        assert_eq!(all[1].expanded, None);

        let mut disclosure = HashMap::new();
        disclosure.insert(2, true);
        let expanded = popup_visible_with(&items, "", &disclosure);
        assert_eq!(
            expanded.iter().map(|row| row.index).collect::<Vec<_>>(),
            [0, 1, 2, 3, 4, 5]
        );
        assert_eq!(expanded[2].expanded, Some(true));

        disclosure.insert(0, false);
        let collapsed = popup_visible_with(&items, "", &disclosure);
        assert_eq!(
            collapsed.iter().map(|row| row.index).collect::<Vec<_>>(),
            [0, 5]
        );
        assert_eq!(collapsed[0].expanded, Some(false));

        let filtered = popup_visible(&items, " INNER ");
        assert_eq!(
            filtered.iter().map(|row| row.index).collect::<Vec<_>>(),
            [0, 2, 3]
        );
        assert_eq!(
            filtered.iter().map(|row| row.matches).collect::<Vec<_>>(),
            [false, false, true]
        );
        assert_eq!(
            filtered.iter().map(|row| row.expanded).collect::<Vec<_>>(),
            [Some(true), Some(true), None]
        );
        let state = popup_visible(&items, "@state");
        assert_eq!(
            state.iter().map(|row| row.index).collect::<Vec<_>>(),
            [0, 1]
        );
        assert_eq!(
            state.iter().map(|row| row.matches).collect::<Vec<_>>(),
            [false, true]
        );
        assert!(popup_visible(&items, "missing").is_empty());
    }

    #[test]
    fn popup_escape_maps_filtered_selection_back_to_unfiltered_ordinal() {
        let items = fixture();
        let filtered = popup_visible(&items, " INNER ");
        assert_eq!(filtered.len(), 3);
        let inner = filtered
            .iter()
            .find(|row| row.matches && row.item.symbol.name == "inner")
            .expect("matching inner row");
        assert_eq!(popup_restored_selection(&items, Some(&inner.item)), 3);
        assert_eq!(popup_restored_selection(&items, Some(&items[2])), 2);
        assert_eq!(popup_restored_selection(&items, None), 0);
    }

    #[test]
    fn caret_follows_the_innermost_visible_symbol_and_reveals_its_ancestors() {
        let items = fixture();
        let mut opts = Options::default();
        opts.fold_all(true);
        assert_eq!(current(&items, (2, 18), true), Some(1));
        assert_eq!(current(&items, (2, 18), false), Some(0));
        let selected = current(&items, (4, 14), true).unwrap();
        assert_eq!(selected, 3);
        opts.reveal(&items, selected);
        assert!(
            visible(&items, &opts, "")
                .iter()
                .any(|r| r.index == selected)
        );
        assert_eq!(current(&items, (5, 1), true), Some(4));
        assert_eq!(current(&items, (6, 1), true), Some(5));
    }
}
