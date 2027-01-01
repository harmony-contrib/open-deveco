//! The gutter reads the same project index and immutable buffers as the editor.
//! Decoration requests never change the active document or publish an actions menu.
use super::{requests::Query, *};
use open_deveco_core::{TextPosition, TextRange};

pub(crate) fn document(split: impl Into<GroupId>) -> Option<(PathBuf, SharedString, u64)> {
    let split = split.into();
    state().with(|s| {
        let file = s.files.get(s.pane_index(split)?)?;
        Some((
            file.full_path.clone(),
            file.content.clone()?,
            s.preview_revision,
        ))
    })
}

fn lookup<'a>(entries: &'a [ResourceEntry], module: &str, expr: &str) -> Option<&'a ResourceEntry> {
    let qualified = expr.strip_prefix("$r('[").and_then(|s| s.split_once("]."));
    let canonical;
    let expr = if let Some((_, suffix)) = qualified {
        canonical = format!("$r('app.{suffix}");
        canonical.as_str()
    } else {
        expr
    };
    // ProjectService returns the index ordered by expression and qualifier.
    let first = entries.partition_point(|e| e.resource_expr.as_str() < expr);
    entries[first..]
        .iter()
        .take_while(|e| e.resource_expr == expr)
        .filter(|e| qualified.is_none_or(|(name, _)| name == e.module_name))
        .min_by_key(|e| (e.module_name != module, e.qualifier != "base"))
}

pub(crate) fn resource(path: &std::path::Path, expr: &str) -> Option<ResourceEntry> {
    state().with_untracked(|s| {
        let module = s
            .project
            .modules
            .iter()
            .filter(|m| path.starts_with(&m.root))
            .max_by_key(|m| m.root.components().count())
            .map_or("AppScope", |m| m.name.as_str());
        lookup(&s.resources, module, expr).cloned()
    })
}

pub(crate) fn lightbulb(split: impl Into<GroupId>) -> Signal<Option<TextRange>> {
    let group = split.into();
    let query = if group.is_primary() {
        Query::LightbulbPrimary
    } else {
        Query::LightbulbSplit
    };
    let request = computed(move || {
        if focused_group() != group || showing_actions() {
            return None;
        }
        let (path, text) = active_file_snapshot_in(group)?;
        if text.is_empty() || text.len() > 1024 * 1024 {
            return None;
        }
        let (line, mut column) = cursor_position();
        if line == 0 && text.starts_with('\u{feff}') {
            column += 1;
        }
        let pos = TextPosition { line, column };
        Some((
            path,
            text,
            TextRange {
                start: pos,
                end: pos,
            },
        ))
    });
    let available = signal(None);
    nsh_core::element::cleanup(move || query.cancel());
    effect(move || {
        let snapshot = request.get();
        untracked(|| {
            query.cancel();
            available.set(None);
            let Some((path, text, range)) = snapshot else {
                return;
            };
            let lsp = app_services().lsp;
            query.schedule(
                move |_, _| {
                    lsp.code_actions(&path, &text, range)
                        .map(|actions| !actions.is_empty())
                        .map_err(|e| e.to_string())
                },
                move |answer| match answer {
                    Ok(true) => available.set(Some(range)),
                    Ok(false) => {}
                    Err(e) => log::debug!("Code actions at caret: {e}"),
                },
            );
        });
    });
    available
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        i18n::{LanguageOption, init_i18n},
        services::{app_services, set_app_services},
        store::{self, GroupId},
    };
    use nsh_testing::Headless;
    use open_deveco_core::AppServices;
    use std::sync::Arc;

    const CHINESE_INDEX: &str = r#"@Entry
@Component
struct Index {
  @State message: string = '你好，世界';
  @State count: number = 0;

  build() {
    Column() {
      Text(this.message)
        .onClick(() => {
          this.message = '欢迎使用';
          this.count += 1;
          this.count += 1;
          this.count += 1;
          this.count += 1;
          this.count += 1;
          this.count += 1;
        })
        .fontSize(24)
        .fontWeight(FontWeight.Bold)
        .width('100%')
        .height('100%')
    }
  }
}
// 中文尾部注释：提取构建器方法时，预览范围和实际插入位置都应保持在当前组件内部，不能跨越组件结尾；同时保留非ASCII文本的字节边界与原始注释内容不变。
// 复验中文模板：光标位于 onClick 回调内部时，后台请求应正常完成，不记录字符边界断言失败。
"#;

    const SHORT_INDEX: &str = r#"@Entry
@Component
struct Index {
  build() {
    Column() {
      Text()
    }
  }
}
"#;

    const LONG_INDEX: &str = r#"@Entry
@Component
struct Index {
  @State label: string = '短';

  build() {
    Column() {
      Text(this.label)
        .fontSize(20)
        .onClick(() => {
          this.label = '长组件中文';
        })
        .width('100%')
    }
  }
}
"#;

    struct Restore(AppServices);
    impl Drop for Restore {
        fn drop(&mut self) {
            set_app_services(self.0.clone());
        }
    }

    fn install_lsp() -> Restore {
        let original = app_services();
        let mut services = original.clone();
        services.lsp = Arc::new(open_deveco_lsp::LspManager::in_process());
        set_app_services(services);
        Restore(original)
    }

    fn load(source: &str, line: u32, column: u32) {
        store::close_code_actions();
        store::banners::seed_editor_document("/project/Index.ets", source);
        store::set_editor_cursor_pos(line, column);
    }

    fn preview_end(text: &str) -> String {
        let line = text.bytes().filter(|byte| *byte == b'\n').count() as u32;
        let start = text.rfind('\n').map_or(0, |index| index + 1);
        let column = text[start..].encode_utf16().count() as u32;
        format!("{}:{}", line + 1, column + 1)
    }

    fn expected_preview(text: &str) -> String {
        format!("Preview 1:1 - {}", preview_end(text))
    }

    #[component]
    fn LightbulbGutterScreen() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        init_i18n(LanguageOption::En);
        crate::plugins::initialize();
        load(CHINESE_INDEX, 17, 16);
        let bulb = super::lightbulb(GroupId::PRIMARY);
        view()
            .size_full()
            .flex_col()
            .child(crate::controls::secondary_button("Move 11:5", || {
                store::set_editor_cursor_pos(11, 5);
            }))
            .child(crate::controls::secondary_button("Move 17:16", || {
                store::set_editor_cursor_pos(17, 16);
            }))
            .child(crate::controls::secondary_button("Load short", || {
                load(SHORT_INDEX, 6, 8);
            }))
            .child(crate::controls::secondary_button("Load long", || {
                load(LONG_INDEX, 11, 12);
            }))
            .child(crate::controls::secondary_button("Request actions", || {
                store::request_code_actions_at_cursor();
            }))
            .child(crate::controls::secondary_button("Apply builder", || {
                if let Some(index) = store::code_actions()
                    .iter()
                    .position(|action| action.title == "Wrap With @Builder")
                {
                    store::apply_code_action(index);
                }
            }))
            .child(text(move || match bulb.get() {
                Some(range) => format!(
                    "Bulb {}:{}",
                    range.start.line + 1,
                    range.start.column + 1
                ),
                None => "Bulb none".into(),
            }))
            .child(text(move || {
                let actions = store::code_actions();
                let Some(action) = actions
                    .iter()
                    .find(|action| action.title == "Wrap With @Builder")
                else {
                    return "Preview absent".into();
                };
                let edit = action
                    .edit
                    .as_ref()
                    .and_then(|edit| edit.file_edits.first())
                    .and_then(|file| file.edits.first());
                match edit {
                    Some(edit) => format!(
                        "Preview {}:{} - {}:{}",
                        edit.range.start.line + 1,
                        edit.range.start.column + 1,
                        edit.range.end.line + 1,
                        edit.range.end.column + 1,
                    ),
                    None => "Preview none".into(),
                }
            }))
            .child(text(move || {
                let content = store::active_content();
                let builder = content.contains("@Builder");
                let call = content.contains("this.WrappedContent()");
                let trailing = content.contains("中文尾部注释");
                let builder_pos = content.find("@Builder");
                let close = content.rfind("\n}");
                let inside =
                    builder_pos.is_some_and(|pos| close.is_some_and(|end| pos < end));
                let short = content.contains("Text()");
                let long = content.contains("this.label = '长组件中文'");
                format!(
                    "Extract builder={builder} call={call} inside={inside} trailing={trailing} short={short} long={long}"
                )
            }))
    }

    #[test]
    fn lightbulb_resolves_caret_positions_in_onclick_after_cursor_moves() -> Result<(), String> {
        let _restore = install_lsp();
        let mut config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<LightbulbGutterScreen>());
        config.viewport = nsh_engine::Size::new(px(900.), px(600.));
        let mut ui = Headless::start(config).expect("gutter lightbulb");
        ui.wait_for("Bulb 17:16")?;
        ui.press("Move 11:5")?;
        ui.wait_for("Bulb 11:5")?;
        ui.press("Move 17:16")?;
        ui.wait_for("Bulb 17:16")?;
        Ok(())
    }

    #[test]
    fn lightbulb_actions_preview_and_apply_builder_inside_the_component() -> Result<(), String> {
        let _restore = install_lsp();
        let mut config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<LightbulbGutterScreen>());
        config.viewport = nsh_engine::Size::new(px(900.), px(600.));
        let mut ui = Headless::start(config).expect("gutter lightbulb actions");

        ui.wait_for("Bulb 17:16")?;
        ui.press("Request actions")?;
        ui.wait_for(&expected_preview(CHINESE_INDEX))?;
        ui.press("Apply builder")?;
        ui.wait_for(
            "Extract builder=true call=true inside=true trailing=true short=false long=false",
        )?;

        ui.press("Load short")?;
        ui.wait_for("Bulb 6:8")?;
        ui.press("Request actions")?;
        ui.wait_for(&expected_preview(SHORT_INDEX))?;
        ui.press("Apply builder")?;
        ui.wait_for(
            "Extract builder=true call=true inside=true trailing=false short=true long=false",
        )?;

        ui.press("Load long")?;
        ui.wait_for("Bulb 11:12")?;
        ui.press("Request actions")?;
        ui.wait_for(&expected_preview(LONG_INDEX))?;
        ui.press("Apply builder")?;
        ui.wait_for(
            "Extract builder=true call=true inside=true trailing=false short=false long=true",
        )?;
        Ok(())
    }

    #[test]
    fn resource_uses_current_module_and_prefers_base_qualifier() {
        let expr = "$r('app.color.tint')";
        let entries = [("entry", "base"), ("feature", "base"), ("feature", "dark")].map(
            |(module, qualifier)| ResourceEntry {
                name: "tint".into(),
                kind: "color".into(),
                module_name: module.into(),
                qualifier: qualifier.into(),
                resource_expr: expr.into(),
                value: "#AA33BB".into(),
                file_path: "color.json".into(),
                line: 1,
            },
        );
        assert_eq!(lookup(&entries, "feature", expr), Some(&entries[1]));
        assert_eq!(
            lookup(&entries, "entry", "$r('[feature].color.tint')"),
            Some(&entries[1])
        );
        assert_eq!(
            lookup(&entries, "feature", "$r('[unknown].color.tint')"),
            None
        );
        assert_eq!(lookup(&entries, "feature", "$r('app.color.missing')"), None);
    }
}

// ---------------------------------------------------------------------------
// Persistent gutter providers. Parse results stay while a same-file buffer is
// edited and are replaced once the new revision finishes on the worker.

use open_deveco_core::{GutterNavigationMarker, GutterPreviewMarker, GutterTestMarker};

#[derive(Clone, Default, PartialEq)]
pub(crate) struct MarkerSet {
    pub path: PathBuf,
    pub tests: Vec<GutterTestMarker>,
    pub previews: Vec<GutterPreviewMarker>,
    pub navigation: Vec<GutterNavigationMarker>,
}

#[derive(Clone, Default)]
struct MarkerState(std::collections::HashMap<GroupId, MarkerSet>);

pub(crate) fn markers(split: impl Into<GroupId>) -> MarkerSet {
    let split = split.into();
    crate::projects::local::<MarkerState>().with(|s| s.0.get(&split).cloned().unwrap_or_default())
}

fn same_document(split: GroupId, path: &std::path::Path, text: &str) -> bool {
    document(split).is_some_and(|(current, raw, _)| {
        current == path && crate::store::format::display(raw).as_str() == text
    })
}

fn merge_tests(mut items: Vec<GutterTestMarker>) -> Vec<GutterTestMarker> {
    items.sort_by_key(|m| (m.line, m.column, m.kind as u8));
    items.dedup_by(|a, b| {
        a.line == b.line && a.kind == b.kind && a.name == b.name && a.suite == b.suite
    });
    items.truncate(512);
    items
}

fn merge_previews(mut items: Vec<GutterPreviewMarker>) -> Vec<GutterPreviewMarker> {
    items.sort_by_key(|m| (m.line, m.column, m.kind as u8));
    items.dedup_by(|a, b| {
        a.line == b.line && a.kind == b.kind && a.component == b.component && a.title == b.title
    });
    items.truncate(256);
    items
}

fn merge_navigation(mut items: Vec<GutterNavigationMarker>) -> Vec<GutterNavigationMarker> {
    items.sort_by_key(|m| (m.line, m.column, m.kind as u8));
    let mut out: Vec<GutterNavigationMarker> = Vec::new();
    for item in items.drain(..) {
        if let Some(existing) = out
            .iter_mut()
            .find(|m| m.line == item.line && m.kind == item.kind)
        {
            for target in item.targets {
                if !existing
                    .targets
                    .iter()
                    .any(|t| t.file == target.file && t.range.start == target.range.start)
                {
                    existing.targets.push(target);
                }
            }
        } else {
            out.push(item);
        }
    }
    out.truncate(512);
    out
}

pub(crate) fn watch_markers(split: impl Into<GroupId>) {
    let split = split.into();
    let lane = if split.is_primary() {
        Query::GutterPrimary
    } else {
        Query::GutterSplit
    };
    let doc = computed(move || {
        let (path, text, _) = document(split)?;
        Some((path, crate::store::format::display(text)))
    });
    effect(move || {
        let snapshot = doc.get();
        untracked(|| {
            lane.cancel();
            let Some((path, text)) = snapshot else {
                crate::projects::local::<MarkerState>().update(|s| {
                    s.0.insert(split, MarkerSet::default());
                });
                return;
            };
            let previous = crate::projects::local::<MarkerState>()
                .with_untracked(|s| s.0.get(&split).cloned().unwrap_or_default());
            if previous.path != path {
                // A file switch must never show markers from the previous file.
                crate::projects::local::<MarkerState>().update(|s| {
                    s.0.insert(
                        split,
                        MarkerSet {
                            path: path.clone(),
                            ..Default::default()
                        },
                    );
                });
            }
            let services = app_services();
            let syntax = services.syntax.clone();
            let lsp = services.lsp.clone();
            let worker_path = path.clone();
            let worker_text = text.clone();
            let guard_path = path.clone();
            let guard_text = text.clone();
            lane.schedule(
                move |_, ticket| {
                    let mut tests = syntax
                        .gutter_tests(&worker_path, &worker_text)
                        .unwrap_or_else(|e| {
                            log::debug!("Gutter tests: {e}");
                            Vec::new()
                        });
                    if let Ok(extra) = lsp.gutter_tests(&worker_path, &worker_text) {
                        tests.extend(extra);
                    }
                    let mut previews = syntax
                        .gutter_previews(&worker_path, &worker_text)
                        .unwrap_or_else(|e| {
                            log::debug!("Gutter previews: {e}");
                            Vec::new()
                        });
                    if let Ok(extra) = lsp.gutter_previews(&worker_path, &worker_text) {
                        previews.extend(extra);
                    }
                    let navigation = lsp
                        .gutter_navigation(&worker_path, &worker_text)
                        .unwrap_or_else(|e| {
                            log::debug!("Gutter navigation: {e}");
                            Vec::new()
                        });
                    if ticket.cancelled() {
                        return Err("superseded gutter query".into());
                    }
                    Ok(MarkerSet {
                        path: worker_path,
                        tests: merge_tests(tests),
                        previews: merge_previews(previews),
                        navigation: merge_navigation(navigation),
                    })
                },
                move |result| {
                    if let Ok(set) = result
                        && same_document(split, &guard_path, &guard_text)
                    {
                        crate::projects::local::<MarkerState>().update(|s| {
                            s.0.insert(split, set);
                        });
                    }
                },
            );
        });
    });
}
