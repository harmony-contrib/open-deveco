//! Confirmation before reloading an edited buffer from disk with an encoding.
use crate::{
    controls::{
        destructive_button, modal_layer, modal_shell, popup_tabs, primary_button, secondary_button,
    },
    i18n::tr,
    plugins::EditorTarget,
    store::format,
};
use nsh_base::theme;
use nsh_core::prelude::*;
use open_deveco_core::FileEncoding;

pub(crate) fn is_open() -> bool {
    format::encoding_reload_open()
}

fn restore_editor_focus() {
    crate::projects::after_render(|| EditorTarget::active().focus_source());
}

fn cancel() {
    format::cancel_encoding_reload();
    restore_editor_focus();
}

fn finish(save: bool) {
    format::resolve_encoding_reload(save);
    if !is_open() {
        restore_editor_focus();
    }
}

fn accept_lossy() {
    format::accept_lossy_encoding_reload();
    if !is_open() {
        restore_editor_focus();
    }
}

fn retry_encoding(encoding: FileEncoding) {
    format::retry_encoding_reload(encoding);
    if !is_open() {
        restore_editor_focus();
    }
}

fn retry_auto_encoding() {
    format::retry_auto_encoding_reload();
    if !is_open() {
        restore_editor_focus();
    }
}

fn choice_test_id(encoding: FileEncoding) -> &'static str {
    match encoding {
        FileEncoding::Utf8 => "reload-encoding-choice-utf8",
        FileEncoding::Utf8Bom => "reload-encoding-choice-utf8-bom",
        FileEncoding::Gbk => "reload-encoding-choice-gbk",
        FileEncoding::Gb18030 => "reload-encoding-choice-gb18030",
        FileEncoding::Utf16Le => "reload-encoding-choice-utf16le",
        FileEncoding::Utf16Be => "reload-encoding-choice-utf16be",
        FileEncoding::Iso88591 => "reload-encoding-choice-iso88591",
    }
}

pub(crate) fn dialog() -> AnyElement {
    when(
        || format::encoding_reload_prompt().is_some_and(|prompt| prompt.mismatch.is_some()),
        mismatch_dialog,
    )
    .otherwise(|| {
        let Some(prompt) = format::encoding_reload_prompt() else {
            return view().hidden().into_element();
        };
        confirm_dialog(prompt).into_element()
    })
    .into_element()
}

fn confirm_dialog(prompt: format::EncodingReloadPrompt) -> impl IntoElement {
    let save = element_ref();
    let discard = element_ref();
    let cancel_button = element_ref();
    popup_tabs(vec![save, discard, cancel_button]);
    crate::modals::dismiss_on_escape(cancel);
    crate::projects::after_render(move || save.focus());

    let file = prompt.file.as_str();
    let message = match prompt.target {
        format::EncodingReloadTarget::Auto => {
            nsh_core::t!("editor.reload_encoding_message_auto", file = file)
        }
        format::EncodingReloadTarget::Encoding(_) => nsh_core::t!(
            "editor.reload_encoding_message",
            file = file,
            encoding = prompt.target.label()
        ),
    };
    modal_layer(
        tr("editor.reload_encoding_title"),
        150,
        modal_shell(500.)
            .test_id("reload-encoding-dialog")
            .child(
                text(tr("editor.reload_encoding_title"))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(14.))
                    .text_color(|| theme().foreground),
            )
            .child(
                text(SharedString::from(message))
                    .test_id("reload-encoding-message")
                    .text_size(px(13.))
                    .text_color(|| theme().muted_foreground),
            )
            .child(when(
                || format::encoding_reload_prompt().is_some_and(|prompt| prompt.error.is_some()),
                || {
                    text(|| {
                        format::encoding_reload_prompt()
                            .and_then(|prompt| prompt.error)
                            .unwrap_or_default()
                    })
                    .test_id("reload-encoding-error")
                    .text_size(px(12.5))
                    .text_color(|| theme().destructive)
                },
            ))
            .child(
                view()
                    .w_full()
                    .items_center()
                    .flex_row()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        secondary_button(tr("editor.reload_encoding_discard"), || finish(false))
                            .element_ref(&discard)
                            .test_id("reload-encoding-discard"),
                    )
                    .child(view().flex_1())
                    .child(
                        secondary_button(tr("modals.cancel"), cancel)
                            .element_ref(&cancel_button)
                            .test_id("reload-encoding-cancel"),
                    )
                    .child(
                        primary_button(tr("editor.reload_encoding_save"), || finish(true))
                            .element_ref(&save)
                            .test_id("reload-encoding-save"),
                    ),
            ),
    )
}

fn mismatch_dialog() -> impl IntoElement {
    let cancel_button = element_ref();
    let auto_button = element_ref();
    let choices: Vec<(FileEncoding, ElementRef)> = FileEncoding::ALL
        .into_iter()
        .map(|encoding| (encoding, element_ref()))
        .collect();
    let lossy_button = element_ref();
    let mut tabs = vec![cancel_button, auto_button];
    tabs.extend(choices.iter().map(|(_, slot)| *slot));
    tabs.push(lossy_button);
    popup_tabs(tabs);
    crate::modals::dismiss_on_escape(cancel);
    // Focus Cancel by default so Return never accepts replacement characters.
    crate::projects::after_render(move || cancel_button.focus());

    let message = move || {
        format::encoding_reload_prompt()
            .and_then(|prompt| {
                let mismatch = prompt.mismatch?;
                Some(SharedString::from(
                    nsh_core::t!(
                        "editor.reload_encoding_mismatch_message",
                        file = prompt.file,
                        encoding = mismatch.encoding.label(),
                        count = mismatch.loss.replacements
                    )
                    .to_string(),
                ))
            })
            .unwrap_or_default()
    };
    let detail = move || {
        format::encoding_reload_prompt()
            .and_then(|prompt| prompt.mismatch)
            .map(|mismatch| SharedString::from(mismatch.loss.display_detail(8)))
            .unwrap_or_default()
    };

    modal_layer(
        tr("editor.reload_encoding_mismatch_title"),
        150,
        modal_shell(560.)
            .test_id("reload-encoding-dialog")
            .child(
                text(tr("editor.reload_encoding_mismatch_title"))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(14.))
                    .text_color(|| theme().foreground),
            )
            .child(
                text(message)
                    .test_id("reload-encoding-message")
                    .text_size(px(13.))
                    .text_color(|| theme().muted_foreground),
            )
            .child(
                text(tr("editor.reload_encoding_mismatch_detail"))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(12.5))
                    .text_color(|| theme().foreground),
            )
            .child(
                scroll().w_full().max_h(px(96.)).child(
                    view().test_id("reload-encoding-loss").child(
                        text(detail)
                            .text_size(px(12.5))
                            .text_color(|| theme().foreground),
                    ),
                ),
            )
            .child(
                text(tr("editor.reload_encoding_mismatch_hint"))
                    .text_size(px(12.5))
                    .text_color(|| theme().muted_foreground),
            )
            .child(when(
                || format::encoding_reload_prompt().is_some_and(|prompt| prompt.error.is_some()),
                || {
                    text(|| {
                        format::encoding_reload_prompt()
                            .and_then(|prompt| prompt.error)
                            .unwrap_or_default()
                    })
                    .test_id("reload-encoding-error")
                    .text_size(px(12.5))
                    .text_color(|| theme().destructive)
                },
            ))
            .child(
                text(tr("editor.reload_encoding_mismatch_choose"))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(12.5))
                    .text_color(|| theme().foreground),
            )
            .child(
                view()
                    .w_full()
                    .items_center()
                    .flex_row()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        secondary_button(tr("inline.auto"), retry_auto_encoding)
                            .element_ref(&auto_button)
                            .test_id("reload-encoding-choice-auto"),
                    )
                    .children(choices.into_iter().map(|(encoding, slot)| {
                        secondary_button(encoding.label(), move || retry_encoding(encoding))
                            .element_ref(&slot)
                            .test_id(choice_test_id(encoding))
                    })),
            )
            .child(
                view()
                    .w_full()
                    .items_center()
                    .flex_row()
                    .flex_wrap()
                    .gap_2()
                    .child(view().flex_1())
                    .child(
                        secondary_button(tr("modals.cancel"), cancel)
                            .element_ref(&cancel_button)
                            .test_id("reload-encoding-cancel"),
                    )
                    .child(
                        destructive_button(
                            tr("editor.reload_encoding_mismatch_lossy"),
                            accept_lossy,
                        )
                        .element_ref(&lossy_button)
                        .test_id("reload-encoding-lossy"),
                    ),
            ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store;
    use nsh_base::editor::EditorCommand;
    use std::sync::Mutex;
    use std::time::Duration;

    #[derive(Clone)]
    struct ReloadUiCtx {
        root: std::path::PathBuf,
        a: std::path::PathBuf,
        b: std::path::PathBuf,
    }

    static UI_CTX: Mutex<Option<ReloadUiCtx>> = Mutex::new(None);

    struct ClearCtx;
    impl Drop for ClearCtx {
        fn drop(&mut self) {
            *UI_CTX.lock().unwrap() = None;
        }
    }

    fn flags() -> String {
        let mut flags = format!(
            "D0={} D1={} E={} Open={}",
            store::is_tab_dirty(0),
            store::is_tab_dirty(1),
            store::format::encoding().label(),
            format::encoding_reload_open()
        );
        if let Some(prompt) = format::encoding_reload_prompt() {
            flags.push_str(&format!(" Err={}", prompt.error.is_some()));
            if let Some(mismatch) = prompt.mismatch {
                flags.push_str(&format!(
                    " Loss={} Enc={}",
                    mismatch.loss.replacements,
                    mismatch.encoding.label()
                ));
            }
        }
        flags
    }

    fn pane_text(split: store::GroupId) -> String {
        store::pane_content(split).replace('\n', "|")
    }

    #[component]
    fn ReloadHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        crate::highlighter::register_ide_languages();
        crate::workbench::apply_keymap(open_deveco_core::KeymapSettings::default());
        crate::workbench::bind(false);
        let ctx = UI_CTX.lock().unwrap().clone().expect("reload ui ctx");
        store::seed_project_root(ctx.root);
        let a = ctx.a.to_string_lossy().into_owned();
        let b = ctx.b.to_string_lossy().into_owned();
        store::test_seed_language_files(&[
            (a.as_str(), open_deveco_core::LanguageId::ArkTs, "disk\n"),
            (b.as_str(), open_deveco_core::LanguageId::ArkTs, "staleB\n"),
        ]);
        let reset_a = a.clone();
        let reset_b = b.clone();
        view()
            .size_full()
            .flex_col()
            .child(
                view()
                    .flex_row()
                    .flex_wrap()
                    .gap_2()
                    .child(crate::controls::secondary_button("Edit A", || {
                        if let Some((_, api)) = EditorTarget::Primary.api() {
                            api.set_value("EDIT\n".into());
                        }
                    }))
                    .child(crate::controls::secondary_button("Undo A", || {
                        if let Some((_, api)) = EditorTarget::Primary.api() {
                            api.run(EditorCommand::Undo);
                        }
                    }))
                    .child(crate::controls::secondary_button("Split A", || {
                        store::split_tab(0, store::SplitDirection::Right);
                        store::focus_group(store::GroupId::PRIMARY);
                    }))
                    .child(crate::controls::secondary_button("Set UTF16LE", || {
                        store::format::convert_to_encoding(open_deveco_core::FileEncoding::Utf16Le);
                    }))
                    .child(crate::controls::secondary_button("Delete Disk", || {
                        if let Some(path) = store::active_file_path() {
                            let _ = std::fs::remove_file(path);
                        }
                    }))
                    .child(crate::controls::secondary_button("Make Unreadable", || {
                        if let Some(path) = store::active_file_path() {
                            let _ = std::fs::remove_file(&path);
                            let _ = std::fs::create_dir(&path);
                        }
                    }))
                    .child(crate::controls::secondary_button(
                        "Remove Unreadable Dir",
                        || {
                            if let Some(path) = store::active_file_path() {
                                let _ = std::fs::remove_dir(&path);
                            }
                        },
                    ))
                    .child(crate::controls::secondary_button("Write Disk GBK", || {
                        if let Some(path) = store::active_file_path() {
                            let _ = std::fs::write(
                                path,
                                store::format::encode_bytes(
                                    "DISK\n",
                                    open_deveco_core::FileEncoding::Gbk,
                                )
                                .unwrap(),
                            );
                        }
                    }))
                    .child(crate::controls::secondary_button(
                        "Write Disk Invalid",
                        || {
                            if let Some(path) = store::active_file_path() {
                                let _ =
                                    std::fs::write(path, [0xFFu8, 0xCC, 0xFF, 0x41, 0x42, 0x43]);
                            }
                        },
                    ))
                    .child(crate::controls::secondary_button("Reload GBK", || {
                        store::format::reload_with_encoding(open_deveco_core::FileEncoding::Gbk);
                    }))
                    .child(crate::controls::secondary_button("Reload UTF8", || {
                        store::format::reload_with_encoding(open_deveco_core::FileEncoding::Utf8);
                    }))
                    .child(crate::controls::secondary_button("Open A", || {
                        store::focus_group(store::GroupId::PRIMARY);
                        store::select_file(0);
                    }))
                    .child(crate::controls::secondary_button("Open B", || {
                        store::focus_group(store::GroupId::PRIMARY);
                        store::select_file(1);
                    }))
                    .child(crate::controls::secondary_button(
                        "Reset Files",
                        move || {
                            store::test_seed_language_files(&[
                                (
                                    reset_a.as_str(),
                                    open_deveco_core::LanguageId::ArkTs,
                                    "disk\n",
                                ),
                                (
                                    reset_b.as_str(),
                                    open_deveco_core::LanguageId::ArkTs,
                                    "staleB\n",
                                ),
                            ]);
                        },
                    ))
                    .child(crate::controls::secondary_button("Lang En", || {
                        store::set_ui_language(crate::i18n::LanguageOption::En);
                    }))
                    .child(crate::controls::secondary_button("Lang ZhCn", || {
                        store::set_ui_language(crate::i18n::LanguageOption::ZhCn);
                    }))
                    .child(crate::controls::secondary_button("Lang ZhTw", || {
                        store::set_ui_language(crate::i18n::LanguageOption::ZhTw);
                    }))
                    .child(crate::controls::secondary_button("Lang Ru", || {
                        store::set_ui_language(crate::i18n::LanguageOption::Ru);
                    })),
            )
            .child(view().test_id("reload-p").child(text(move || {
                format!("P=[{}]", pane_text(store::GroupId::PRIMARY))
            })))
            .child(view().test_id("reload-s").child(text(move || {
                format!("S=[{}]", pane_text(store::GroupId::SPLIT))
            })))
            .child(
                view()
                    .test_id("reload-flags")
                    .child(text(move || format!("Flags {}", flags()))),
            )
            .child(view().test_id("reload-status").child(text(move || {
                format!("Status=[{}]", store::status_message())
            })))
            .child(
                view()
                    .test_id("reload-status")
                    .child(text(store::status_message)),
            )
            .child(
                view()
                    .flex_1()
                    .w_full()
                    .min_h(px(0.))
                    .child(crate::editor::editor_pane()),
            )
            .child(crate::editor::status::controls())
            .child(when(is_open, dialog))
    }

    struct ReloadUiTest {
        app: nsh_testing::Headless,
        ctx: ReloadUiCtx,
        _dir: tempfile::TempDir,
        _clear: ClearCtx,
    }

    fn start() -> ReloadUiTest {
        let dir = tempfile::tempdir().unwrap();
        let root = open_deveco_core::path::normalize_workspace_path(dir.path());
        let a = root.join("A.ets");
        let b = root.join("B.utf16");
        std::fs::write(&a, "disk\n").unwrap();
        std::fs::write(
            &b,
            store::format::encode_bytes("磁盘B\n", open_deveco_core::FileEncoding::Gbk).unwrap(),
        )
        .unwrap();
        let ctx = ReloadUiCtx { root, a, b };
        *UI_CTX.lock().unwrap() = Some(ctx.clone());
        let mut config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<ReloadHarness>());
        config.environment.os = nsh_core::platform::Os::Linux;
        config.viewport = nsh_engine::Size::new(px(1200.), px(820.));
        let app = nsh_testing::Headless::start(config).unwrap();
        ReloadUiTest {
            app,
            ctx,
            _dir: dir,
            _clear: ClearCtx,
        }
    }

    #[test]
    fn dirty_auto_reload_prompts_and_cancel_preserves_undo_and_dirty() -> Result<(), String> {
        let ReloadUiTest {
            mut app,
            ctx,
            _dir,
            _clear,
        } = start();
        let gone = Duration::from_secs(1);
        app.wait_for("id:workspace-editor")?;
        app.wait_for("id:reload-flags >> Flags D0=false D1=false E=UTF-8 Open=false")?;
        app.press("Edit A")?;
        app.wait_for("id:reload-p >> P=[EDIT|]")?;
        app.wait_for("id:reload-flags >> Flags D0=true D1=false E=UTF-8 Open=false")?;

        app.press("id:status-encoding")?;
        app.wait_for("File Encoding")?;
        app.press("Detect Encoding from File Content and Reload")?;
        app.wait_for("id:reload-encoding-dialog")?;
        app.wait_for("id:reload-encoding-message")?;
        let expected_prompt = format!(
            "Save changes to {} before reloading with the encoding detected from file content?",
            ctx.a.to_string_lossy()
        );
        assert!(
            app.screen()
                .texts()
                .iter()
                .any(|text| text.trim() == expected_prompt)
        );
        app.wait_for("id:reload-encoding-save")?;
        app.wait_for("id:reload-encoding-discard")?;
        app.wait_for("id:reload-flags >> Flags D0=true D1=false E=UTF-8 Open=true Err=false")?;
        app.wait_for("id:reload-p >> P=[EDIT|]")?;

        app.press_key("escape")?;
        app.wait_for_gone("id:reload-encoding-dialog", gone)?;
        app.wait_for("id:reload-flags >> Flags D0=true D1=false E=UTF-8 Open=false")?;
        app.wait_for("id:reload-p >> P=[EDIT|]")?;

        app.press("Undo A")?;
        app.wait_for("id:reload-p >> P=[disk|]")?;
        app.wait_for("id:reload-flags >> Flags D0=true D1=false E=UTF-8 Open=false")
    }

    #[test]
    fn discard_reload_failure_preserves_split_buffers_then_reloads_both_panes() -> Result<(), String>
    {
        let ReloadUiTest {
            mut app,
            _dir,
            _clear,
            ..
        } = start();
        let gone = Duration::from_secs(1);
        app.wait_for("id:workspace-editor")?;
        app.press("Split A")?;
        app.wait_for("id:split-editor")?;
        app.wait_for("id:reload-p >> P=[disk|]")?;
        app.wait_for("id:reload-s >> S=[disk|]")?;

        app.press("Edit A")?;
        app.wait_for("id:reload-p >> P=[EDIT|]")?;
        app.wait_for("id:reload-s >> S=[EDIT|]")?;
        app.wait_for("id:reload-flags >> Flags D0=true D1=false E=UTF-8 Open=false")?;

        app.press("Delete Disk")?;
        app.press("Reload GBK")?;
        app.wait_for("id:reload-encoding-dialog")?;
        app.wait_for("id:reload-flags >> Flags D0=true D1=false E=UTF-8 Open=true Err=false")?;
        app.press("id:reload-encoding-discard")?;
        app.wait_for("id:reload-encoding-error")?;
        app.wait_for("text:/Could not reload .*A\\.ets: File not found/")?;
        app.wait_for("id:reload-status >> text:/Could not reload .*A\\.ets: File not found/")?;
        app.wait_for("id:reload-flags >> Flags D0=true D1=false E=UTF-8 Open=true Err=true")?;
        app.wait_for("id:reload-p >> P=[EDIT|]")?;
        app.wait_for("id:reload-s >> S=[EDIT|]")?;

        app.press("id:reload-encoding-cancel")?;
        app.wait_for_gone("id:reload-encoding-dialog", gone)?;
        app.wait_for("id:reload-flags >> Flags D0=true D1=false E=UTF-8 Open=false")?;
        app.wait_for("id:reload-p >> P=[EDIT|]")?;
        app.wait_for("id:reload-s >> S=[EDIT|]")?;

        app.press("Write Disk GBK")?;
        app.press("Reload GBK")?;
        app.wait_for("id:reload-encoding-dialog")?;
        app.wait_for("id:reload-flags >> Flags D0=true D1=false E=UTF-8 Open=true Err=false")?;
        app.press("id:reload-encoding-discard")?;
        app.wait_for_gone("id:reload-encoding-dialog", gone)?;
        app.wait_for("id:reload-flags >> Flags D0=false D1=false E=GBK Open=false")?;
        app.wait_for("id:reload-status >> text:/Reload with Encoding → GBK/")?;
        app.wait_for("id:reload-p >> P=[DISK|]")?;
        app.wait_for("id:reload-s >> S=[DISK|]")
    }

    #[test]
    fn clean_reload_reports_missing_and_unreadable_files_then_recovers() -> Result<(), String> {
        let ReloadUiTest {
            mut app,
            _dir,
            _clear,
            ..
        } = start();
        app.wait_for("id:workspace-editor")?;
        app.wait_for("id:reload-flags >> Flags D0=false D1=false E=UTF-8 Open=false")?;
        app.wait_for("id:reload-p >> P=[disk|]")?;

        // Manual clean reload on a missing file keeps the buffer, encoding and
        // clean state while reporting both the file and the read failure.
        app.press("Delete Disk")?;
        app.press("Reload GBK")?;
        app.wait_for("id:reload-status >> text:/Could not reload .*A\\.ets: File not found/")?;
        app.wait_for("id:reload-flags >> Flags D0=false D1=false E=UTF-8 Open=false")?;
        app.wait_for("id:reload-p >> P=[disk|]")?;

        // Restoring the file lets a clean manual reload succeed and clears the
        // failure message in favor of the reload notice.
        app.press("Write Disk GBK")?;
        app.press("Reload GBK")?;
        app.wait_for("id:reload-status >> text:/Reload with Encoding → GBK/")?;
        app.wait_for("id:reload-flags >> Flags D0=false D1=false E=GBK Open=false")?;
        app.wait_for("id:reload-p >> P=[DISK|]")?;

        // Auto detection reports the same read failure for a missing file.
        app.press("Delete Disk")?;
        app.press("id:status-encoding")?;
        app.wait_for("File Encoding")?;
        app.press("Detect Encoding from File Content and Reload")?;
        app.wait_for("id:reload-status >> text:/Could not reload .*A\\.ets: File not found/")?;
        app.wait_for("id:reload-flags >> Flags D0=false D1=false E=GBK Open=false")?;
        app.wait_for("id:reload-p >> P=[DISK|]")?;

        // Restore the file to clear the error before testing an unreadable path.
        app.press("Write Disk GBK")?;
        app.press("Reload GBK")?;
        app.wait_for("id:reload-status >> text:/Reload with Encoding → GBK/")?;
        app.wait_for("id:reload-p >> P=[DISK|]")?;

        // An unreadable path also reports the file and a reason, preserves the
        // buffer and encoding, and reloads once a readable file is restored.
        app.press("Make Unreadable")?;
        app.press("Reload GBK")?;
        app.wait_for("id:reload-status >> text:/Could not reload .*A\\.ets: /")?;
        let texts = app.screen().texts();
        let status = texts
            .iter()
            .find(|text| text.starts_with("Status=[Could not reload ") && text.contains("A.ets:"))
            .ok_or_else(|| format!("missing reload status error in {texts:?}"))?;
        assert!(
            !status.contains("File not found"),
            "unreadable path should not be reported as missing: {status}"
        );
        app.wait_for("id:reload-flags >> Flags D0=false D1=false E=GBK Open=false")?;
        app.wait_for("id:reload-p >> P=[DISK|]")?;

        app.press("Remove Unreadable Dir")?;
        app.press("Write Disk GBK")?;
        app.press("Reload GBK")?;
        app.wait_for("id:reload-status >> text:/Reload with Encoding → GBK/")?;
        app.wait_for("id:reload-flags >> Flags D0=false D1=false E=GBK Open=false")?;
        app.wait_for("id:reload-p >> P=[DISK|]")
    }

    #[test]
    fn save_and_reload_uses_current_encoding_and_clean_detect_still_reloads() -> Result<(), String>
    {
        let ReloadUiTest {
            mut app,
            ctx,
            _dir,
            _clear,
            ..
        } = start();
        let gone = Duration::from_secs(1);
        app.wait_for("id:workspace-editor")?;
        app.wait_for("id:reload-flags >> Flags D0=false D1=false E=UTF-8 Open=false")?;

        app.press("Set UTF16LE")?;
        app.wait_for("id:reload-flags >> Flags D0=true D1=false E=UTF-16 LE Open=false")?;
        app.press("Edit A")?;
        app.wait_for("id:reload-p >> P=[EDIT|]")?;
        app.wait_for("id:reload-flags >> Flags D0=true D1=false E=UTF-16 LE Open=false")?;

        app.press("Reload UTF8")?;
        app.wait_for("id:reload-encoding-dialog")?;
        app.wait_for("id:reload-encoding-message")?;
        let expected_prompt = format!(
            "Save changes to {} before reloading with UTF-8?",
            ctx.a.to_string_lossy()
        );
        assert!(
            app.screen()
                .texts()
                .iter()
                .any(|text| text.trim() == expected_prompt)
        );
        app.wait_for("id:reload-encoding-save")?;
        app.press("id:reload-encoding-save")?;
        // Saving wrote UTF-16 bytes, so reloading as UTF-8 must warn; choosing
        // UTF-16 again reloads the saved content losslessly.
        app.wait_for("id:reload-encoding-loss")?;
        assert_eq!(
            std::fs::read(&ctx.a).unwrap(),
            store::format::encode_bytes("EDIT\n", open_deveco_core::FileEncoding::Utf16Le).unwrap()
        );
        app.press("id:reload-encoding-choice-utf16le")?;
        app.wait_for_gone("id:reload-encoding-dialog", gone)?;
        app.wait_for("id:reload-flags >> Flags D0=false D1=false E=UTF-16 LE Open=false")?;
        app.wait_for("id:reload-p >> P=[EDIT|]")?;

        // The other tab stays clean; clean auto detection reloads without a prompt.
        app.press("Open B")?;
        app.wait_for("id:reload-flags >> Flags D0=false D1=false E=UTF-8 Open=false")?;
        app.wait_for("id:reload-p >> P=[staleB|]")?;
        app.press("id:status-encoding")?;
        app.wait_for("File Encoding")?;
        app.press("Detect Encoding from File Content and Reload")?;
        app.wait_for("id:reload-flags >> Flags D0=false D1=false E=GB18030 Open=false")?;
        app.wait_for("id:reload-p >> P=[磁盘B|]")?;

        app.press("Open A")?;
        app.wait_for("id:reload-flags >> Flags D0=false D1=false E=UTF-16 LE Open=false")
    }

    fn menu_top(app: &nsh_testing::Headless, selector: &str) -> Result<f32, String> {
        let layout = app
            .screen()
            .layout(selector)?
            .ok_or_else(|| format!("missing layout for {selector}"))?;
        if layout.hidden {
            return Err(format!("{selector} is hidden"));
        }
        Ok(layout.bounds.origin.y.0)
    }

    #[test]
    fn encoding_menu_labels_order_and_detection_prompts_match_across_locales() -> Result<(), String>
    {
        let cases = [
            (
                "Lang En",
                "File Encoding",
                "Detect Encoding from File Content and Reload",
                "Reload with Encoding",
                "Convert to Encoding",
                "Detect from file name",
                "Save changes to {file} before reloading with the encoding detected from file content?",
            ),
            (
                "Lang ZhCn",
                "文件编码",
                "按文件内容识别编码并重新加载",
                "按编码重新加载",
                "转换为编码",
                "按文件名识别",
                "是否先保存 {file} 的更改，再按根据文件内容识别的编码重新加载？",
            ),
            (
                "Lang ZhTw",
                "檔案編碼",
                "依檔案內容識別編碼並重新載入",
                "依編碼重新載入",
                "轉換為編碼",
                "依檔名識別",
                "是否先儲存 {file} 的變更，再依檔案內容識別的編碼重新載入？",
            ),
            (
                "Lang Ru",
                "Кодировка файла",
                "Определить кодировку по содержимому файла и перезагрузить",
                "Перезагрузить в кодировке",
                "Преобразовать в кодировку",
                "Определить по имени файла",
                "Сохранить изменения в {file} перед перезагрузкой с кодировкой, определённой по содержимому файла?",
            ),
        ];

        for (lang, heading, detect, reload, convert, legacy_auto, prompt) in cases {
            let ReloadUiTest {
                mut app,
                ctx,
                _dir,
                _clear,
            } = start();
            let file = ctx.a.to_string_lossy().into_owned();
            let gone = Duration::from_secs(1);
            app.wait_for("id:workspace-editor")?;
            app.press(lang)?;
            app.wait_for("id:reload-p >> P=[disk|]")?;
            app.wait_for("id:reload-flags >> Flags D0=false D1=false E=UTF-8 Open=false")?;
            app.press("Edit A")?;
            app.wait_for("id:reload-p >> P=[EDIT|]")?;
            app.wait_for("id:reload-flags >> Flags D0=true D1=false E=UTF-8 Open=false")?;

            app.press("id:status-encoding")?;
            app.wait_for(heading)?;
            app.wait_for(detect)?;
            app.wait_for(reload)?;
            app.wait_for(convert)?;
            assert!(
                !app.screen().matches(&format!("text:{legacy_auto}"))?,
                "{lang}: encoding menu must not reuse language auto wording"
            );
            let detect_y = menu_top(&app, "id:status-encoding-detect")?;
            let reload_y = menu_top(&app, "id:status-encoding-reload")?;
            let convert_y = menu_top(&app, "id:status-encoding-convert")?;
            let bom_y = menu_top(&app, "id:status-bom-add")?;
            assert!(
                detect_y < reload_y && reload_y < convert_y && convert_y < bom_y,
                "{lang}: unexpected encoding menu order: {detect_y}, {reload_y}, {convert_y}, {bom_y}"
            );

            // Dirty auto detection prompts with the auto-specific localized
            // message, then Discard reloads using the detected UTF-8 encoding.
            app.press(detect)?;
            app.wait_for("id:reload-encoding-dialog")?;
            app.wait_for("id:reload-encoding-message")?;
            let expected_prompt = prompt.replace("{file}", &file);
            assert!(
                app.screen()
                    .texts()
                    .iter()
                    .any(|text| text.trim() == expected_prompt),
                "{lang}: expected prompt {expected_prompt:?}, got {:?}",
                app.screen().texts()
            );
            app.press("id:reload-encoding-discard")?;
            app.wait_for_gone("id:reload-encoding-dialog", gone)?;
            app.wait_for("id:reload-flags >> Flags D0=false D1=false E=UTF-8 Open=false")?;
            app.wait_for("id:reload-p >> P=[disk|]")?;

            // A clean buffer reloads immediately. B is named `.utf16` but holds
            // GB18030 bytes, proving detection uses file content, not the name.
            app.press("Open B")?;
            app.wait_for("id:reload-p >> P=[staleB|]")?;
            app.wait_for("id:reload-flags >> Flags D0=false D1=false E=UTF-8 Open=false")?;
            app.press("id:status-encoding")?;
            app.wait_for(detect)?;
            app.press(detect)?;
            app.wait_for("id:reload-flags >> Flags D0=false D1=false E=GB18030 Open=false")?;
            app.wait_for("id:reload-p >> P=[磁盘B|]")?;
        }
        Ok(())
    }

    #[test]
    fn invalid_utf8_reload_warns_and_requires_explicit_lossy_choice() -> Result<(), String> {
        let ReloadUiTest {
            mut app,
            ctx,
            _dir,
            _clear,
            ..
        } = start();
        let gone = Duration::from_secs(1);
        let raw = [0xFFu8, 0xCC, 0xFF, 0x41, 0x42, 0x43];
        app.wait_for("id:workspace-editor")?;
        app.wait_for("id:reload-flags >> Flags D0=false D1=false E=UTF-8 Open=false")?;
        app.wait_for("id:reload-p >> P=[disk|]")?;

        app.press("Write Disk Invalid")?;
        app.press("Reload UTF8")?;
        app.wait_for("id:reload-encoding-dialog")?;
        app.wait_for("id:reload-encoding-loss")?;
        app.wait_for("0x000000: FF, 0x000001: CC, 0x000002: FF")?;
        app.wait_for(
            "id:reload-flags >> Flags D0=false D1=false E=UTF-8 Open=true Err=false Loss=3 Enc=UTF-8",
        )?;
        app.wait_for("id:reload-p >> P=[disk|]")?;
        assert_eq!(std::fs::read(&ctx.a).unwrap(), raw);

        // Cancelling leaves the buffer, dirty state and disk untouched.
        app.press("id:reload-encoding-cancel")?;
        app.wait_for_gone("id:reload-encoding-dialog", gone)?;
        app.wait_for("id:reload-flags >> Flags D0=false D1=false E=UTF-8 Open=false")?;
        app.wait_for("id:reload-p >> P=[disk|]")?;
        assert_eq!(std::fs::read(&ctx.a).unwrap(), raw);

        // Return activates the focused Cancel button, never lossy reload.
        app.press("Reload UTF8")?;
        app.wait_for("id:reload-encoding-loss")?;
        app.wait_for(
            "id:reload-flags >> Flags D0=false D1=false E=UTF-8 Open=true Err=false Loss=3 Enc=UTF-8",
        )?;
        app.press_key("return")?;
        app.wait_for_gone("id:reload-encoding-dialog", gone)?;
        app.wait_for("id:reload-flags >> Flags D0=false D1=false E=UTF-8 Open=false")?;
        app.wait_for("id:reload-p >> P=[disk|]")?;
        assert_eq!(std::fs::read(&ctx.a).unwrap(), raw);

        // Choosing another encoding reloads losslessly without touching disk.
        app.press("Reload UTF8")?;
        app.wait_for("id:reload-encoding-loss")?;
        app.press("id:reload-encoding-choice-iso88591")?;
        app.wait_for_gone("id:reload-encoding-dialog", gone)?;
        app.wait_for("id:reload-flags >> Flags D0=false D1=false E=ISO-8859-1 Open=false")?;
        app.wait_for("id:reload-p >> P=[ÿÌÿABC]")?;
        app.wait_for("id:reload-status >> text:/ISO-8859-1/")?;
        assert_eq!(std::fs::read(&ctx.a).unwrap(), raw);

        // Explicit lossy reload shows replacements in the buffer and reports
        // the loss, while the disk file keeps the original bytes.
        app.press("Reload UTF8")?;
        app.wait_for("id:reload-encoding-loss")?;
        app.press("id:reload-encoding-lossy")?;
        app.wait_for_gone("id:reload-encoding-dialog", gone)?;
        app.wait_for("id:reload-flags >> Flags D0=false D1=false E=UTF-8 Open=false")?;
        app.wait_for("id:reload-p >> P=[\u{FFFD}\u{FFFD}\u{FFFD}ABC]")?;
        app.wait_for("id:reload-status >> text:/3 invalid sequence/")?;
        assert_eq!(std::fs::read(&ctx.a).unwrap(), raw);
        Ok(())
    }

    #[test]
    fn dirty_mismatch_preserves_edits_until_another_encoding_is_chosen() -> Result<(), String> {
        let ReloadUiTest {
            mut app,
            ctx,
            _dir,
            _clear,
            ..
        } = start();
        let gone = Duration::from_secs(1);
        let raw = [0xFFu8, 0xCC, 0xFF, 0x41, 0x42, 0x43];
        app.wait_for("id:workspace-editor")?;
        app.press("Edit A")?;
        app.wait_for("id:reload-p >> P=[EDIT|]")?;
        app.wait_for("id:reload-flags >> Flags D0=true D1=false E=UTF-8 Open=false")?;

        app.press("Write Disk Invalid")?;
        app.press("Reload UTF8")?;
        app.wait_for("id:reload-encoding-dialog")?;
        app.wait_for("id:reload-flags >> Flags D0=true D1=false E=UTF-8 Open=true Err=false")?;
        app.wait_for("id:reload-p >> P=[EDIT|]")?;

        app.press("id:reload-encoding-discard")?;
        app.wait_for("id:reload-encoding-loss")?;
        app.wait_for(
            "id:reload-flags >> Flags D0=true D1=false E=UTF-8 Open=true Err=false Loss=3 Enc=UTF-8",
        )?;
        app.wait_for("id:reload-p >> P=[EDIT|]")?;
        assert_eq!(std::fs::read(&ctx.a).unwrap(), raw);

        app.press("id:reload-encoding-cancel")?;
        app.wait_for_gone("id:reload-encoding-dialog", gone)?;
        app.wait_for("id:reload-flags >> Flags D0=true D1=false E=UTF-8 Open=false")?;
        app.wait_for("id:reload-p >> P=[EDIT|]")?;
        assert_eq!(std::fs::read(&ctx.a).unwrap(), raw);

        app.press("Reload UTF8")?;
        app.wait_for("id:reload-encoding-dialog")?;
        app.press("id:reload-encoding-discard")?;
        app.wait_for("id:reload-encoding-loss")?;
        app.press("id:reload-encoding-choice-iso88591")?;
        app.wait_for_gone("id:reload-encoding-dialog", gone)?;
        app.wait_for("id:reload-flags >> Flags D0=false D1=false E=ISO-8859-1 Open=false")?;
        app.wait_for("id:reload-p >> P=[ÿÌÿABC]")?;
        app.wait_for("id:reload-status >> text:/ISO-8859-1/")?;
        assert_eq!(std::fs::read(&ctx.a).unwrap(), raw);
        Ok(())
    }
}
