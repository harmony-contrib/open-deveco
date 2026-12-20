use crate::{
    i18n::{LanguageOption, init_i18n},
    services::{app_services, set_app_services},
    store,
};
use nsh_base::button;
use nsh_core::prelude::*;
use nsh_testing::Headless;
use open_deveco_core::{AppServices, CoreError, CoreResult, Diagnostic, LanguageId, LspService};
use std::{path::Path, sync::Arc};

struct Formatter;
impl LspService for Formatter {
    fn name(&self) -> &'static str {
        "test-formatter"
    }

    fn open_document(&self, _: &Path, _: LanguageId, _: &str) -> CoreResult<()> {
        Ok(())
    }

    fn lint_document(&self, _: &Path, _: &str) -> CoreResult<Vec<Diagnostic>> {
        Ok(Vec::new())
    }

    fn format_document(&self, path: &Path, text: &str) -> CoreResult<String> {
        match LanguageId::builtin(path) {
            Some(LanguageId::Css) => Err(CoreError::UnsupportedFormatting(LanguageId::Css)),
            Some(LanguageId::Rust) => Err(CoreError::MissingFormatter("rustfmt")),
            _ => Ok(text.to_owned()),
        }
    }
}

struct Restore(AppServices);
impl Drop for Restore {
    fn drop(&mut self) {
        set_app_services(self.0.clone());
    }
}

#[component]
fn FormatScreen() -> impl IntoElement {
    crate::theme::apply_ide_theme();
    init_i18n(LanguageOption::En);
    crate::plugins::initialize();
    store::seed_plugin_editor();
    let mut root = view().size_full().flex_col();
    for name in ["main.ets", "styles.css", "lib.rs"] {
        root = root.child(button().child(text(name)).on_press(move || {
            store::state().update(|s| {
                let file = &mut s.files[0];
                file.full_path = name.into();
                file.path = name.into();
                file.display_name = name.into();
                file.language = LanguageId::builtin(&file.full_path).unwrap();
            });
            store::format_active_file();
        }));
    }
    root.child(text(|| format!("Result {}", store::status_message())))
        .child(text(|| {
            store::state().with(|s| {
                let file = &s.files[0];
                format!(
                    "Buffer {} dirty {}",
                    file.content.as_deref().unwrap(),
                    file.dirty
                )
            })
        }))
        .child(text(|| {
            format!(
                "Settings {} {:?}",
                store::show_settings_modal(),
                store::settings_page()
            )
        }))
        .child(crate::notices::timeline())
}

#[test]
fn no_edit_and_unavailable_formatters_leave_text_clean_and_link_language_settings()
-> Result<(), String> {
    let original = app_services();
    let _restore = Restore(original.clone());
    set_app_services(AppServices {
        lsp: Arc::new(Formatter),
        ..original
    });
    let mut ui = Headless::start(nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
        FormatScreen,
    >()))
    .unwrap();
    ui.wait_for("main.ets")?;
    ui.press("main.ets")?;
    ui.wait_for("Result main.ets · No formatting changes needed.")?;
    ui.press("styles.css")?;
    ui.wait_for("Result styles.css · Formatting is unavailable for this file type.")?;
    ui.press("lib.rs")?;
    ui.wait_for(
        "Result rustfmt · Formatter not found. Install it or check the language toolchain path.",
    )?;
    ui.wait_for("Buffer abc dirty false")?;
    ui.wait_for("id:interaction.tools")?;
    ui.press("id:interaction.tools")?;
    ui.wait_for("Settings true Languages")
}
