use super::*;
use open_deveco_core::{
    BuildService, DeviceService, ModuleKind, ReleaseArchive, SignatureVerification,
    ToolchainSettings,
};
use std::path::{Path, PathBuf};

#[derive(Default, Clone)]
pub(super) struct Editor {
    products: Vec<String>,
    mode: String,
    archives: Vec<ReleaseArchive>,
    pub(super) running: bool,
    action: String,
    action_failed: bool,
    installing: bool,
}

#[cfg(test)]
impl Editor {
    pub(super) fn fixture() -> Self {
        Self {
            products: vec!["dev".into()],
            mode: "release".into(),
            ..Default::default()
        }
    }
    pub(super) fn with_archives(archives: Vec<ReleaseArchive>) -> Self {
        Self {
            products: vec!["dev".into()],
            mode: "release".into(),
            archives,
            ..Default::default()
        }
    }
}
fn filter_modes(input: Vec<String>) -> Vec<String> {
    let mut modes = input;
    modes.retain(|m| !m.is_empty() && !m.eq_ignore_ascii_case("debug"));
    modes.dedup();
    if !modes.iter().any(|m| m == "release") {
        modes.insert(0, "release".into());
    }
    modes
}
fn initial_mode_from(current: String, modes: &[String]) -> String {
    if modes.contains(&current) {
        current
    } else {
        "release".into()
    }
}
pub(super) fn modes() -> Vec<String> {
    filter_modes(store::hvigor::modes().1)
}

pub(super) fn initial_mode() -> String {
    initial_mode_from(store::hvigor::modes().0, &modes())
}

pub(crate) fn open_release() {
    if store::build_busy() || is_open() {
        return;
    }
    open(Page::Release);
    load_signing(&store::current_project_root());
    let mode = rules::selected_mode();
    state().update(|s| {
        s.release.mode = mode;
        if let Some(p) = s.product() {
            s.release.products = vec![p.name.clone()]
        }
    });
}
pub(crate) fn release_window() -> impl IntoElement {
    window(
        Page::Release,
        "release-app",
        "release.title",
        (704., 540.),
        Lucide::Package,
        body,
    )
}
fn selected() -> String {
    state().with(|s| s.draft.selected_product.clone())
}
fn select(name: String) {
    state().update(|s| {
        if s.release.products == [s.draft.selected_product.clone()] {
            s.release.products.clear()
        }
        if !s.release.products.contains(&name) {
            s.release.products.push(name.clone())
        }
        s.select(name)
    })
}
fn build() {
    // Replacing the actions with progress disposes the button owner synchronously.
    crate::plugins::app_owner().run(start)
}

fn start() {
    if store::build_busy() || running() {
        return;
    }
    if rules::dirty() {
        error(nsh_core::t!("release.pending"));
        return;
    }
    let (id, batch, mode) =
        state().with_untracked(|s| (s.id, s.release.products.clone(), s.release.mode.clone()));
    if batch.is_empty() {
        return error(nsh_core::t!("release.select_product"));
    }
    state().update(|s| {
        s.release.running = true;
        s.failed = false;
        s.message.clear();
    });
    store::release_products(batch, mode, move |result| {
        if state().with_untracked(|s| s.id != id) {
            return;
        }
        state().update(|s| {
            s.release.running = false;
            match result {
                Ok(archives) => s.release.archives = archives,
                Err(message) => {
                    s.failed = true;
                    s.message = message;
                }
            }
        })
    })
}
fn configuration() {
    let product = selected();
    crate::plugins::app_owner().run(|| {
        close();
        open_signing_configs();
        state().update(|s| s.select(product));
    });
}
fn running() -> bool {
    state().with(|s| s.release.running)
}
fn finished() -> bool {
    state().with(|s| !s.release.archives.is_empty())
}
fn header(key: &'static str) -> impl IntoElement {
    text(tr(key))
        .text_size(px(13.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(|| theme().foreground)
}
fn muted(value: impl Into<SharedString>) -> impl IntoElement {
    text(value.into())
        .text_size(px(13.))
        .text_color(|| theme().muted_foreground)
}
fn result_value(value: String) -> impl IntoElement {
    text(value.clone())
        .flex_1()
        .min_w(px(0.))
        .truncate()
        .text_size(px(13.))
        .text_color(|| theme().muted_foreground)
        .when(!value.is_empty(), |v| {
            v.tooltip(crate::controls::hint_tooltip_with_max_width(
                SharedString::from(value),
                500.,
            ))
        })
}
fn table() -> View {
    view()
        .w_full()
        .flex_col()
        .border_1()
        .border_color(|| theme().border)
        .bg(|| theme().background)
}
fn targets() -> View {
    table()
        .child(
            row()
                .px_3()
                .h(px(29.))
                .border_b_1()
                .border_color(|| theme().border)
                .child(view().flex_1().child(header("release.module")))
                .child(view().flex_1().child(header("release.target"))),
        )
        .child(dynamic(|| {
            let product = selected();
            store::release_modules()
                .into_iter()
                .map(|module| {
                    let targets = module
                        .targets
                        .iter()
                        .filter(|t| t.applies_to(&product))
                        .map(|t| t.name.as_str())
                        .collect::<Vec<_>>()
                        .join(", ");
                    row()
                        .h(px(29.))
                        .px_3()
                        .child(view().flex_1().child(muted(match module.kind {
                            ModuleKind::Har => format!("{} · HAR", module.name),
                            ModuleKind::Hsp => format!("{} · HSP", module.name),
                            _ => module.name,
                        })))
                        .child(view().flex_1().child(muted(if targets.is_empty() {
                            nsh_core::t!("release.none")
                        } else {
                            targets
                        })))
                        .into_element()
                })
                .collect::<Vec<_>>()
        }))
}
fn channels() -> View {
    view()
        .w_full()
        .flex_col()
        .gap_2()
        .child(header("release.batch"))
        .child(dynamic(|| {
            state()
                .with(|s| {
                    s.draft
                        .products
                        .iter()
                        .map(|p| p.name.clone())
                        .collect::<Vec<_>>()
                })
                .into_iter()
                .map(|name| {
                    let label = name.clone();
                    let id = name.clone();
                    crate::controls::labeled_checkbox(
                        move || label.clone().into(),
                        move || state().with(|s| s.release.products.contains(&id)),
                        move |v| {
                            state().update(|s| {
                                s.release.products.retain(|p| p != &name);
                                if v {
                                    s.release.products.push(name.clone())
                                }
                            })
                        },
                    )
                    .into_element()
                })
                .collect::<Vec<_>>()
        }))
}
fn choices() -> View {
    view()
        .w_full()
        .flex_col()
        .gap_3()
        .child(
            row()
                .child(view().flex_1().child(form_row(
                    "release.product",
                    92.,
                    values(
                        "release.product",
                        || {
                            state()
                                .with(|s| s.draft.products.iter().map(|p| p.name.clone()).collect())
                        },
                        selected,
                        select,
                    ),
                )))
                .child(view().w(px(35.)))
                .child(header("release.mode"))
                .child(view().w(px(162.)).child(values(
                    "release.mode",
                    modes,
                    || state().with(|s| s.release.mode.clone()),
                    |mode| state().update(|s| s.release.mode = mode),
                ))),
        )
        .child(header("release.info"))
        .child(form_row(
            "signing.bundle",
            150.,
            text(|| state().with(|s| SharedString::from(s.bundle())))
                .text_size(px(13.))
                .text_color(|| theme().foreground),
        ))
        .child(form_row(
            "signing.configs",
            150.,
            row()
                .child(
                    text(|| {
                        state().with(|s| {
                            SharedString::from(
                                s.product()
                                    .and_then(|p| p.config.clone())
                                    .unwrap_or_else(|| nsh_core::t!("signing.none")),
                            )
                        })
                    })
                    .text_size(px(13.))
                    .text_color(|| theme().foreground),
                )
                .child(link("signing.structure", configuration)),
        ))
        .child(header("release.targets"))
        .child(targets())
        .child(channels())
        .child(
            text(tr("release.require"))
                .text_size(px(12.))
                .text_color(|| theme().muted_foreground),
        )
        .child(
            row()
                .child(link("release.helper", || {
                    rules::open_mode(state().with_untracked(|s| s.release.mode.clone()))
                }))
                .child(link("whitescan.title", || {
                    super::open_whitescan(state().with_untracked(|s| s.release.mode.clone()))
                }))
                .child(link("signing.wizard", || {
                    crate::plugins::app_owner().run(|| {
                        close();
                        open_wizard()
                    })
                })),
        )
}
fn results() -> View {
    view()
        .flex_col()
        .w_full()
        .gap_3()
        .child(header("release.success"))
        .child(dynamic(|| {
            state()
                .with(|s| s.release.archives.clone())
                .into_iter()
                .map(|archive| {
                    let dir = archive.directory.clone();
                    let mut panel = table()
                        .p_3()
                        .gap_2()
                        .child(
                            row()
                                .w_full()
                                .child(result_value(format!(
                                    "{} · {}",
                                    archive.product, archive.bundle
                                )))
                                .child(link("release.reveal", move || {
                                    drop(nsh_core::element::reveal_path(dir.clone()))
                                })),
                        )
                        .child(row().w_full().child(result_value(
                            archive.directory.to_string_lossy().into_owned(),
                        )))
                        .child(row().w_full().child(label("release.permissions")).child(
                            result_value(if archive.permissions.is_empty() {
                                "—".into()
                            } else {
                                archive.permissions.join(", ")
                            }),
                        ));
                    let buttons = action_buttons(&archive);
                    for module in archive.modules {
                        let path = archive.directory.join(&module);
                        let files = archive.mappings.get(&module);
                        let mut line = row().w_full().child(result_value(module));
                        if let Some(files) = files {
                            line = line.child(muted(files.join(" · ")));
                            if files.len() == 2 {
                                line = line.child(link("release.fault", move || {
                                    crate::plugins::app_owner().run(|| {
                                        close();
                                        crate::panels::faultlog::use_release(path.clone())
                                    })
                                }));
                            }
                        }
                        panel = panel.child(line);
                    }
                    panel = panel.child(buttons);
                    panel.into_element()
                })
                .collect::<Vec<_>>()
        }))
        .child(when(
            || state().with(|s| !s.release.action.is_empty()),
            || {
                text(|| state().with(|s| SharedString::from(s.release.action.clone())))
                    .test_id("release.action-status")
                    .text_size(px(12.))
                    .text_color(|| {
                        if state().with(|s| s.release.action_failed) {
                            theme().destructive
                        } else {
                            theme().muted_foreground
                        }
                    })
            },
        ))
}
fn package_with(archive: &ReleaseArchive, extensions: &[&str]) -> Option<PathBuf> {
    archive.packages.iter().find_map(|path| {
        let extension = path
            .extension()
            .and_then(|e| e.to_str())
            .map(str::to_ascii_lowercase)?;
        extensions
            .contains(&extension.as_str())
            .then(|| path.clone())
    })
}
fn analyze_package(archive: &ReleaseArchive) -> Option<PathBuf> {
    package_with(archive, &["app"]).or_else(|| package_with(archive, &["hap"]))
}
fn upload_package(archive: &ReleaseArchive) -> Option<PathBuf> {
    package_with(archive, &["app"]).or_else(|| package_with(archive, &["hap"]))
}
fn install_package(archive: &ReleaseArchive) -> Option<PathBuf> {
    package_with(archive, &["hap"])
}
fn set_action_error(message: String) {
    state().update(|s| {
        s.release.action = message;
        s.release.action_failed = true;
    });
}
fn analyze_archive(archive: ReleaseArchive) {
    let Some(path) = analyze_package(&archive) else {
        return set_action_error(nsh_core::t!("release.no_package"));
    };
    crate::plugins::app_owner().run(move || {
        close();
        store::analysis::open_package(path);
    });
}
fn upload_archive(archive: ReleaseArchive) {
    let Some(path) = upload_package(&archive) else {
        return set_action_error(nsh_core::t!("release.no_package"));
    };
    crate::plugins::app_owner().run(move || {
        close();
        super::open_upload_with_package(path);
    });
}
fn verify_and_install(
    build: &dyn BuildService,
    device: &dyn DeviceService,
    toolchain: &ToolchainSettings,
    device_id: &str,
    path: &Path,
) -> Result<SignatureVerification, String> {
    let provider = build
        .signing_provider()
        .ok_or_else(|| nsh_core::t!("signing.unavailable"))?;
    let verified = provider.verify(path).map_err(|e| e.to_string())?;
    if verified.debug {
        return Err(nsh_core::t!("release.install_release_only"));
    }
    device.configure_toolchain(toolchain);
    device
        .install_package(device_id, path)
        .map_err(|e| e.to_string())?;
    Ok(verified)
}
fn install_archive(archive: ReleaseArchive) {
    if state().with(|s| s.release.installing) {
        return;
    }
    let Some(path) = install_package(&archive) else {
        return set_action_error(nsh_core::t!("release.no_package"));
    };
    let Some(device) = store::selected_online_device() else {
        return set_action_error(nsh_core::t!("status.no_device"));
    };
    let id = state().with_untracked(|s| s.id);
    let services = app_services();
    let toolchain = store::current_toolchain();
    state().update(|s| {
        s.release.installing = true;
        s.release.action = nsh_core::t!("release.installing");
        s.release.action_failed = false;
        s.message.clear();
        s.failed = false;
    });
    crate::plugins::app_owner().run(move || {
        crate::plugins::background_task(
            move |_| {
                verify_and_install(
                    services.build.as_ref(),
                    services.device.as_ref(),
                    &toolchain,
                    &device,
                    &path,
                )
            },
            move |result| {
                if state().with_untracked(|s| s.id != id) {
                    return;
                }
                state().update(|s| {
                    s.release.installing = false;
                    match result {
                        Ok(_) => {
                            s.release.action = nsh_core::t!("release.installed");
                            s.release.action_failed = false;
                        }
                        Err(message) => {
                            s.release.action = message;
                            s.release.action_failed = true;
                        }
                    }
                });
            },
        );
    });
}
fn action_buttons(archive: &ReleaseArchive) -> View {
    let analyze = archive.clone();
    let upload = archive.clone();
    let install = archive.clone();
    let has_analyze = analyze_package(archive).is_some();
    let has_upload = upload_package(archive).is_some();
    let has_install = install_package(archive).is_some();
    let installing = state().with(|s| s.release.installing);
    row()
        .w_full()
        .flex_wrap()
        .gap_2()
        .child(
            secondary_button(tr("release.analyze"), move || {
                analyze_archive(analyze.clone())
            })
            .test_id(&format!("release.analyze.{}", archive.product))
            .disabled(move || !has_analyze || store::build_busy()),
        )
        .child(
            secondary_button(tr("release.upload"), move || upload_archive(upload.clone()))
                .test_id(&format!("release.upload.{}", archive.product))
                .disabled(move || !has_upload || store::build_busy()),
        )
        .child(
            secondary_button(tr("release.install"), move || {
                install_archive(install.clone())
            })
            .test_id(&format!("release.install.{}", archive.product))
            .disabled(move || {
                !has_install
                    || installing
                    || store::build_busy()
                    || store::selected_online_device().is_none()
            }),
        )
}

fn body() -> AnyElement {
    view()
        .w_full()
        .flex_1()
        .flex_col()
        .min_h(px(0.))
        .child(
            scroll()
                .flex_1()
                .min_h(px(0.))
                .w_full()
                .child(
                    view()
                        .w_full()
                        .p_5()
                        .flex_col()
                        .child(when(finished, results).otherwise(|| {
                            when(running, || {
                                view()
                                    .w_full()
                                    .flex_col()
                                    .gap_3()
                                    .child(header("release.running"))
                                    .child(dynamic(|| {
                                        store::output_logs()
                                            .into_iter()
                                            .rev()
                                            .take(10)
                                            .collect::<Vec<_>>()
                                            .into_iter()
                                            .rev()
                                            .map(|line| muted(line).into_element())
                                            .collect::<Vec<_>>()
                                    }))
                            })
                            .otherwise(choices)
                        })),
                ),
        )
        .child(when(
            || {
                !running()
                    && !finished()
                    && state().with(|s| s.release.products.is_empty() && !s.failed)
            },
            || {
                text(tr("release.select_product"))
                    .test_id("release.select-product")
                    .px_5()
                    .text_size(px(13.))
                    .text_color(|| theme().destructive)
            },
        ))
        .child(when(
            || state().with(|s| s.failed),
            || {
                text(|| state().with(|s| SharedString::from(s.message.clone())))
                    .test_id("release.error")
                    .px_5()
                    .text_size(px(13.))
                    .text_color(|| theme().destructive)
            },
        ))
        .child(footer().child(view().flex_1()).child(
            when(finished, || primary_button(tr("signing.finish"), close)).otherwise(|| {
                when(running, || {
                    secondary_button(tr("modals.cancel"), store::cancel_active_build)
                        .disabled(store::cancelling)
                })
                .otherwise(|| {
                    row().child(cancel()).child(
                        primary_button(tr("release.build"), build)
                            .test_id("release.build")
                            .disabled(|| {
                                store::build_busy()
                                    || state().with(|s| s.release.products.is_empty())
                            }),
                    )
                })
            }),
        ))
        .into_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use open_deveco_core::{
        CertificateInfo, CoreError, CoreResult, KeyRequest, SigningConfig, SigningProvider,
        SigningSettings,
    };
    use std::sync::{Arc, Mutex};

    #[test]
    fn release_modes_include_project_custom_modes_but_not_debug() {
        let modes = filter_modes(vec![
            "debug".into(),
            "production".into(),
            "release".into(),
            "store".into(),
        ]);
        assert_eq!(modes, ["production", "release", "store"]);
        let modes = filter_modes(vec!["debug".into(), "production".into()]);
        assert_eq!(modes, ["release", "production"]);
        assert_eq!(initial_mode_from("production".into(), &modes), "production");
        assert_eq!(initial_mode_from("debug".into(), &modes), "release");
    }

    #[test]
    fn release_actions_select_signed_app_and_hap_packages() {
        let archive = ReleaseArchive {
            packages: vec![
                PathBuf::from("/tmp/demo.app"),
                PathBuf::from("/tmp/entry.hap"),
            ],
            ..Default::default()
        };
        assert_eq!(
            analyze_package(&archive),
            Some(PathBuf::from("/tmp/demo.app"))
        );
        assert_eq!(
            upload_package(&archive),
            Some(PathBuf::from("/tmp/demo.app"))
        );
        assert_eq!(
            install_package(&archive),
            Some(PathBuf::from("/tmp/entry.hap"))
        );
        let hap_only = ReleaseArchive {
            packages: vec![PathBuf::from("/tmp/entry.hap")],
            ..Default::default()
        };
        assert_eq!(
            analyze_package(&hap_only),
            Some(PathBuf::from("/tmp/entry.hap"))
        );
        let app_only = ReleaseArchive {
            packages: vec![PathBuf::from("/tmp/demo.app")],
            ..Default::default()
        };
        assert_eq!(install_package(&app_only), None);
    }

    struct StubSigning {
        debug: bool,
        valid: bool,
    }
    impl SigningProvider for StubSigning {
        fn settings(&self, _: &Path) -> CoreResult<SigningSettings> {
            unreachable!()
        }
        fn save(&self, _: &Path, _: &SigningSettings) -> CoreResult<SigningSettings> {
            unreachable!()
        }
        fn generate_key_and_csr(&self, _: &KeyRequest) -> CoreResult<()> {
            unreachable!()
        }
        fn generate_debug(&self, _: &str, _: &str) -> CoreResult<SigningConfig> {
            unreachable!()
        }
        fn certificate(&self, _: &Path) -> CoreResult<CertificateInfo> {
            unreachable!()
        }
        fn verify(&self, _: &Path) -> CoreResult<SignatureVerification> {
            if self.valid {
                Ok(SignatureVerification {
                    block_version: 3,
                    package_sha256: [0; 32],
                    algorithm: "SHA256withECDSA".into(),
                    certificate: CertificateInfo {
                        subject: "CN=Demo".into(),
                        issuer: "CN=Issuer".into(),
                        valid_from: "2026-01-01".into(),
                        valid_until: "2027-12-31".into(),
                        valid_now: true,
                        sha256: "AA:BB".into(),
                    },
                    debug: self.debug,
                })
            } else {
                Err(CoreError::InvalidInput("bad signature".into()))
            }
        }
    }
    struct StubBuild(StubSigning);
    impl BuildService for StubBuild {
        fn name(&self) -> &'static str {
            "stub-build"
        }
        fn sync_project(&self, _: &Path) -> CoreResult<()> {
            unreachable!()
        }
        fn build(
            &self,
            _: &Path,
            _: open_deveco_core::BuildTarget,
            _: bool,
        ) -> CoreResult<open_deveco_core::BuildArtifact> {
            unreachable!()
        }
        fn signing_provider(&self) -> Option<&dyn SigningProvider> {
            Some(&self.0)
        }
    }
    struct StubDevice(Arc<Mutex<Vec<(String, PathBuf)>>>);
    impl DeviceService for StubDevice {
        fn name(&self) -> &'static str {
            "stub-device"
        }
        fn list_devices(&self) -> CoreResult<Vec<open_deveco_core::DeviceInfo>> {
            unreachable!()
        }
        fn install_package(&self, device: &str, path: &Path) -> CoreResult<()> {
            self.0
                .lock()
                .unwrap()
                .push((device.to_owned(), path.to_owned()));
            Ok(())
        }
    }

    #[component]
    fn InstallVerifyFixture() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        let installed = Arc::new(Mutex::new(Vec::new()));
        let build = StubBuild(StubSigning {
            debug: false,
            valid: true,
        });
        let device = StubDevice(installed.clone());
        let path = PathBuf::from("/tmp/entry.hap");
        let ok = verify_and_install(
            &build,
            &device,
            &ToolchainSettings::default(),
            "dev-1",
            &path,
        )
        .is_ok_and(|verified| !verified.debug);
        let recorded = installed.lock().unwrap().clone();
        installed.lock().unwrap().clear();
        let debug = StubBuild(StubSigning {
            debug: true,
            valid: true,
        });
        let debug_err = verify_and_install(
            &debug,
            &device,
            &ToolchainSettings::default(),
            "dev-1",
            &path,
        )
        .is_err();
        let after_debug = installed.lock().unwrap().len();
        let invalid = StubBuild(StubSigning {
            debug: false,
            valid: false,
        });
        let invalid_err = verify_and_install(
            &invalid,
            &device,
            &ToolchainSettings::default(),
            "dev-1",
            &path,
        )
        .is_err();
        let final_count = installed.lock().unwrap().len();
        text(format!(
            "ok={ok} installed={recorded:?} debug_err={debug_err} after_debug={after_debug} invalid_err={invalid_err} final={final_count}"
        ))
    }

    #[test]
    fn install_verifies_release_signature_before_installing() -> Result<(), String> {
        let config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<InstallVerifyFixture>());
        nsh_testing::Headless::start(config)
            .unwrap()
            .wait_for("ok=true installed=[(\"dev-1\", \"/tmp/entry.hap\")] debug_err=true after_debug=0 invalid_err=true final=0")
    }

    #[component]
    fn ReleaseResultsFixture() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        let archive = ReleaseArchive {
            directory: PathBuf::from("/tmp/archive/dev"),
            product: "dev".into(),
            bundle: "org.example.app".into(),
            modules: vec!["entry".into()],
            mappings: std::collections::BTreeMap::from([(
                "entry".to_string(),
                vec!["sourceMaps.map".into(), "nameCache.json".into()],
            )]),
            packages: vec![
                PathBuf::from("/tmp/Demo.app"),
                PathBuf::from("/tmp/entry.hap"),
            ],
            ..Default::default()
        };
        state().set(Session {
            page: Page::Release,
            release: Editor::with_archives(vec![archive]),
            draft: SigningSettings {
                selected_product: "dev".into(),
                products: vec![open_deveco_core::ProductSigning {
                    name: "dev".into(),
                    ..Default::default()
                }],
                ..Default::default()
            },
            ..Default::default()
        });
        view()
            .w_full()
            .flex_col()
            .child(super::super::release_window())
            .child(super::super::upload())
            .child(text(move || {
                if store::selected_online_device().is_none() {
                    "device:none"
                } else {
                    "device:online"
                }
            }))
    }

    #[test]
    fn release_results_expose_analyze_upload_and_install_actions() -> Result<(), String> {
        let mut config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<ReleaseResultsFixture>());
        config.viewport = nsh_engine::Size::new(px(1120.), px(760.));
        let mut ui = nsh_testing::Headless::start(config).unwrap();
        ui.wait_for("Analyze Package")?;
        ui.wait_for("Upload to AGC")?;
        ui.wait_for("Install & Verify")?;
        ui.wait_until(
            "device state rendered",
            std::time::Duration::from_secs(1),
            |screen| {
                screen
                    .texts()
                    .iter()
                    .any(|text| text.starts_with("device:"))
            },
        )?;
        let online = ui.screen().texts().contains(&"device:online");
        let install = ui
            .screen()
            .accessibility(Some("id:release.install.dev"))?
            .unwrap();
        assert_eq!(install.disabled, !online);
        ui.press("id:release.upload.dev")?;
        ui.wait_for("id:signing.package")?;
        assert_eq!(
            ui.screen().input_text("id:signing.package")?,
            Some("/tmp/Demo.app")
        );
        Ok(())
    }
}
