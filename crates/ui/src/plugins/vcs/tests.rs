use super::*;
use crate::{
    i18n::{LanguageOption, init_i18n},
    services::set_app_services,
};
use nsh_testing::Headless;
use open_deveco_core::{
    AppServices,
    plugin::{ToolService, vcs::Preview},
};
use std::{
    path::Path,
    sync::atomic::{AtomicUsize, Ordering},
};

#[derive(Default)]
struct Tools(AtomicUsize);

impl ToolService for Tools {
    fn vcs(&self, _: &Path, request: Request) -> Result<Response, String> {
        match &request.operation {
            Operation::Status => Ok(Response::Status {
                branch: "main".into(),
                changes: vec![VcsChange {
                    path: "note.txt".into(),
                    status: ChangeKind::Modified,
                    staged: self.0.load(Ordering::Relaxed) > 0,
                    previous: None,
                    message: String::new(),
                }],
            }),
            Operation::Stage { path } if path == "note.txt" => {
                let preview = Preview {
                    provider: request.provider,
                    generation: request.generation,
                    operation: request.operation,
                    detail: "Review note.txt".into(),
                    revision: "private git index".into(),
                    target_revision: None,
                };
                if let Some(approved) = request.confirmation {
                    assert_eq!(preview, approved);
                    self.0.fetch_add(1, Ordering::Relaxed);
                    Ok(Response::Applied {
                        summary: String::new(),
                    })
                } else {
                    Ok(Response::Preview(preview))
                }
            }
            _ => Err("Unexpected test operation".into()),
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
fn Harness() -> impl IntoElement {
    init_i18n(LanguageOption::En);
    crate::theme::apply_ide_theme();
    crate::plugins::initialize();
    view()
        .size_full()
        .child(
            nsh_base::button()
                .on_press(open)
                .child(text("Review changes")),
        )
        .child(dialog())
}

#[test]
fn the_review_dialog_cannot_stage_before_explicit_confirmation() -> Result<(), String> {
    let original = app_services();
    let _restore = Restore(original.clone());
    let tools = Arc::new(Tools::default());
    set_app_services(AppServices {
        plugin_tools: tools.clone(),
        ..original
    });
    let mut app = Headless::start(nsh_engine::EngineConfig {
        viewport: nsh_engine::Size::new(px(1080.), px(720.)),
        ..nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<Harness>())
    })
    .expect("VCS dialog");
    app.wait_for("Review changes")?;
    app.press("Review changes")?;
    app.wait_for("note.txt")?;
    app.press("Stage")?;
    app.wait_for("Review note.txt")?;
    app.press("Back to changes")?;
    app.wait_for("Stage")?;
    assert_eq!(tools.0.load(Ordering::Relaxed), 0);
    app.press("Stage")?;
    app.wait_for("Confirm operation")?;
    app.press("Confirm operation")?;
    app.wait_for("Unstage")?;
    assert_eq!(tools.0.load(Ordering::Relaxed), 1);
    Ok(())
}
