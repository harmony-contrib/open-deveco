//! A read-only source view. The async read belongs to the selected row's
//! lifetime, so a stale reply cannot replace a newer selection or open a tab.
use super::model::{self, Results};
use super::*;
use crate::editor::CodeViewTypography;
use crate::services::app_services;
use nsh_base::editor::{Editor, EditorApi, EditorPosition, EditorSelection};

fn source(item: &TodoMatch, text: SharedString) -> AnyElement {
    let line = item.line.saturating_sub(1);
    let column = todo::column(&text, item);
    let language = app_services()
        .syntax
        .language_for_path(&item.path)
        .map(|s| SharedString::from(s.to_owned()));
    let anchor = component_ref::<Editor>();
    crate::projects::after_render(move || {
        if let Some(api) = anchor.api::<EditorApi>() {
            api.scroll_to_line(line);
            api.set_selections(vec![EditorSelection::caret(EditorPosition::new(
                line, column,
            ))]);
        }
    });
    nsh_base::editor()
        .test_id("todo.preview-source")
        .classes(crate::theme::editor_classes())
        .component_ref(&anchor)
        .w_full()
        .flex_1()
        .min_h(px(0.))
        .min_w(px(0.))
        .read_only(true)
        .active_line(true)
        .line_numbers(true)
        .language(language)
        .value(Some(text))
        .fixed_code_typography(12.5, 20.)
        .into_element()
}

fn document(item: TodoMatch) -> impl IntoElement {
    let path = item.path.clone();
    let buffer = computed(move || todo::buffer(&path));
    dynamic(move || {
        if let Some(text) = buffer.get() {
            return source(&item, text);
        }
        let path = item.path.clone();
        let item = item.clone();
        let service = app_services().project;
        let loaded = signal(None::<Result<SharedString, String>>);
        spawn(async move {
            let result = blocking(move || service.read_project_file(&path))
                .await
                .map_err(|e| e.to_string())
                .and_then(|s| s.map(SharedString::from).map_err(|e| e.to_string()));
            loaded.set(Some(result));
        });
        dynamic(move || match loaded.get() {
            Some(Ok(text)) => source(&item, text),
            Some(Err(reason)) => text(reason)
                .p_2()
                .text_color(|| theme().destructive)
                .into_element(),
            None => text(tr("panels.profiler_busy"))
                .p_2()
                .text_color(|| theme().muted_foreground)
                .into_element(),
        })
        .into_element()
    })
}

pub(super) fn panel(tree: Results) -> impl IntoElement {
    let item = computed(move || tree.get().at(&model::selected()).cloned());
    dynamic(move || {
        let Some(hit) = item.get() else {
            return view()
                .test_id("todo.no-preview")
                .size_full()
                .items_center()
                .justify_center()
                .child(
                    text(tr("todo_tools.no_preview"))
                        .text_size(px(12.))
                        .text_color(|| theme().muted_foreground),
                )
                .into_element();
        };
        let root = untracked(store::current_project_root);
        let path = hit.path.strip_prefix(&root).unwrap_or(&hit.path).display();
        let name = format!("{path}:{}:{}", hit.line, hit.column);
        let target = hit.clone();
        view()
            .test_id("todo.preview")
            .size_full()
            .flex_col()
            .min_h(px(0.))
            .min_w(px(0.))
            .child(
                button()
                    .test_id("todo.preview-open")
                    .w_full()
                    .h(px(24.))
                    .px_2()
                    .items_center()
                    .justify_start()
                    .on_press(move || todo::navigate(&target))
                    .child(
                        text(name)
                            .text_size(px(12.))
                            .truncate()
                            .text_color(|| theme().sidebar_foreground),
                    ),
            )
            .child(document(hit))
            .into_element()
    })
}
