//! Project Structure, Generate Key and CSR, and Upload Product.
mod configs;
mod release;
mod rules;
mod whitescan;
pub(crate) use release::{open_release, release_window};
pub(crate) use rules::{open_rules, rules_panel};
pub(crate) fn open_whitescan(mode: String) {
    crate::plugins::app_owner().run(move || {
        rules::open_mode(mode);
        whitescan::start();
    })
}
mod keys;
mod package;
mod structure;

use std::collections::BTreeMap;
use std::path::PathBuf;

use nsh_base::{button, theme};
use nsh_core::{
    desktop::WindowKind,
    file_dialog::{FileFilter, OpenDialog},
    prelude::*,
};
use open_deveco_core::{
    CertificateInfo, CoreResult, SignatureVerification, SigningApp, SigningConfig, SigningProvider,
    SigningSettings, SigningTeam,
};

use super::{tool_window, window_title_bar};
use crate::controls::{
    field_frame, icon_button, icon_menu_radio_action, inline_input, item_background, lucide_icon,
    menu_action, modal_backdrop, modal_shell, popup_menu, primary_button, secondary_button,
    select_trigger,
};
use crate::i18n::{tr, tr_string};
use crate::icons::Lucide;
use crate::services::app_services;
use crate::store;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Page {
    #[default]
    Closed,
    Structure,
    Wizard,
    Release,
    Upload,
}

#[derive(Default, Clone)]
struct Session {
    page: Page,
    root: PathBuf,
    structure: structure::Editor,
    release: release::Editor,
    draft: SigningSettings,
    original: SigningSettings,
    signing_loaded: bool,
    config: usize,
    fields: BTreeMap<&'static str, String>,
    wizard: keys::Draft,
    wizard_open: bool,
    adding: bool,
    automatic: bool,
    link_app: bool,
    teams: Vec<SigningTeam>,
    teams_loaded: bool,
    registered_apps: Vec<SigningApp>,
    apps_team: String,
    cert: Option<CertificateInfo>,
    certs: BTreeMap<String, CertificateInfo>,
    report: Option<SignatureVerification>,
    transfer: Option<package::Transfer>,
    busy: bool,
    cancelled: std::sync::Arc<std::sync::atomic::AtomicBool>,
    message: String,
    failed: bool,
    id: u64,
}

pub(super) fn is_auto_debug_signing(config: &SigningConfig) -> bool {
    config.key_alias.as_deref() == Some("agcDebug")
}

pub(super) fn is_remote_signing(config: &SigningConfig) -> bool {
    config
        .key_alias
        .as_deref()
        .is_some_and(|a| a.starts_with("agc:"))
}

impl Session {
    fn field(&self, key: &str) -> String {
        self.fields.get(key).cloned().unwrap_or_default()
    }
    fn product(&self) -> Option<&open_deveco_core::ProductSigning> {
        self.draft
            .products
            .iter()
            .find(|p| p.name == self.draft.selected_product)
    }
    fn bundle(&self) -> String {
        self.product().map(|p| p.bundle.clone()).unwrap_or_default()
    }
    fn change_config(&mut self, index: usize) {
        self.config = index;
        self.message.clear();
        self.cert = None;
        // `provision_debug` creates a local keystore with alias `agcDebug`.
        // `agc:<alias>` identifies an external/remote signer and must never
        // be conflated with automatic debug signing.
        self.automatic = self
            .draft
            .configs
            .get(index)
            .is_some_and(is_auto_debug_signing);
        if self.automatic {
            self.link_app = true;
        }
    }
    fn select(&mut self, name: String) {
        self.structure.select_product(&name);
        self.draft.selected_product = name;
        let index = self
            .draft
            .configs
            .iter()
            .position(|c| self.product().and_then(|p| p.config.as_ref()) == Some(&c.name))
            .unwrap_or(0);
        self.change_config(index);
    }
    fn bind(&mut self, name: Option<String>) {
        if let Some(p) = self
            .draft
            .products
            .iter_mut()
            .find(|p| p.name == self.draft.selected_product)
        {
            p.config = name;
            if p.config.is_none() {
                p.sign_on_build = false
            }
            self.structure.bind(p);
        }
    }
    fn in_wizard(&self) -> bool {
        self.page == Page::Wizard || self.wizard_open
    }
}

fn state() -> Signal<Session> {
    crate::projects::local::<Session>()
}
pub(crate) fn is_open() -> bool {
    state().with(|s| s.page != Page::Closed)
}
fn busy() -> bool {
    state().with(|s| s.busy)
}
pub(crate) fn close() {
    package::cancel_upload();
    if state().with_untracked(|s| s.page == Page::Release && s.release.running) {
        store::cancel_active_build()
    }
    let id = state().with_untracked(|s| {
        s.cancelled
            .store(true, std::sync::atomic::Ordering::Release);
        s.id + 1
    });
    state().set(Session {
        id,
        ..Default::default()
    });
}

fn open(page: Page) {
    if state().with_untracked(|s| s.page != Page::Closed) {
        return;
    }
    let root = store::current_project_root();
    state().update(|s| {
        s.page = page;
        s.root = root.clone();
        if page == Page::Wizard {
            s.wizard = keys::Draft::new();
        }
    });
    if page == Page::Structure {
        structure::load(&root);
        load_signing(&root);
    }
}
fn load_signing(root: &std::path::Path) -> bool {
    let result = app_services()
        .build
        .signing_provider()
        .map(|p| p.settings(root));
    match result {
        Some(Ok(draft)) => {
            let active = store::active_product();
            state().update(|s| {
                let product = if draft.products.iter().any(|p| p.name == active) {
                    active
                } else {
                    draft.selected_product.clone()
                };
                s.original = draft.clone();
                s.original.selected_product.clone_from(&product);
                s.draft = draft;
                s.signing_loaded = true;
                s.select(product);
            });
            return true;
        }
        Some(Err(e)) => error(e.to_string()),
        None => error(nsh_core::t!("signing.unavailable")),
    }
    false
}
pub(crate) fn open_structure() {
    open(Page::Structure)
}
pub(crate) fn open_signing_configs() {
    open_structure();
    structure::signing_tab();
}
pub(crate) fn close_wizard() {
    if state().with_untracked(|s| s.page == Page::Wizard) {
        return close();
    }
    state().update(|s| {
        if s.wizard_open {
            s.id += 1;
            s.busy = false;
            s.wizard_open = false;
            s.wizard = keys::Draft::default();
        }
    });
}
pub(crate) fn open_wizard() {
    if state().with_untracked(|s| s.page == Page::Structure) {
        state().update(|s| {
            if s.busy || s.wizard_open {
                return;
            }
            s.id += 1;
            s.wizard_open = true;
            s.wizard = keys::Draft::new();
        });
    } else {
        open(Page::Wizard);
    }
}
pub(crate) fn open_upload() {
    open(Page::Upload)
}
pub(crate) fn open_upload_with_package(path: PathBuf) {
    open(Page::Upload);
    state().update(|s| {
        s.fields
            .insert("signing.package", path.display().to_string());
        s.report = None;
        s.transfer = None;
        s.message.clear();
        s.failed = false;
    });
}

fn window(
    page: Page,
    id: &'static str,
    title: &'static str,
    size: (f32, f32),
    glyph: Lucide,
    content: fn() -> AnyElement,
) -> impl IntoElement {
    tool_window(
        id,
        WindowKind::Dialog,
        size,
        tr_string(title),
        move || state().with(|s| s.page == page),
        move |show| {
            if !show && state().with_untracked(|s| s.page == page) {
                close()
            }
        },
        move || {
            view()
                .flex_1()
                .w_full()
                .h_full()
                .flex_col()
                .bg(|| theme().sidebar)
                .relative()
                .child(window_title_bar(glyph, tr(title), None))
                .child(content())
                .child(when(busy, move || {
                    if page == Page::Upload && state().with(|s| s.transfer.is_some()) {
                        package::working_overlay()
                    } else {
                        modal_backdrop(
                            tr("signing.working"),
                            secondary_button(tr("signing.working"), || {}).disabled(true),
                        )
                        .into_element()
                    }
                }))
        },
    )
}
pub(crate) fn structure() -> impl IntoElement {
    window(
        Page::Structure,
        "project-structure",
        "signing.structure",
        (980., 610.),
        Lucide::FolderCog,
        structure::body,
    )
}
pub(crate) fn wizard() -> impl IntoElement {
    tool_window(
        "key-and-csr",
        WindowKind::Dialog,
        (650., 398.),
        tr_string("signing.wizard"),
        move || state().with(|s| s.page == Page::Wizard || s.wizard_open),
        move |show| {
            if !show && state().with_untracked(|s| s.page == Page::Wizard || s.wizard_open) {
                close_wizard()
            }
        },
        move || {
            view()
                .flex_1()
                .w_full()
                .h_full()
                .flex_col()
                .bg(|| theme().sidebar)
                .relative()
                .child(window_title_bar(
                    Lucide::KeyRound,
                    tr("signing.wizard"),
                    None,
                ))
                .child(keys::body())
                .child(when(busy, || {
                    modal_backdrop(
                        tr("signing.working"),
                        secondary_button(tr("signing.working"), || {}).disabled(true),
                    )
                }))
        },
    )
}
pub(crate) fn upload() -> impl IntoElement {
    window(
        Page::Upload,
        "upload-product",
        "signing.upload",
        (980., 627.),
        Lucide::Upload,
        package::body,
    )
}

fn error(message: String) {
    state().update(|s| {
        if s.in_wizard() {
            s.wizard.message = message;
            return;
        }
        s.message = message;
        s.failed = true;
    });
}
fn note(key: &'static str) {
    store::notices::post(store::notices::Level::Success, nsh_core::t!(key), None);
    state().update(|s| {
        s.message = nsh_core::t!(key);
        s.failed = false;
    });
}

fn run<T: Send + 'static>(
    task: impl FnOnce(&dyn SigningProvider) -> CoreResult<T> + Send + 'static,
    finish: impl FnOnce(T) + 'static,
) {
    if busy() {
        return;
    }
    let id = state().with_untracked(|s| s.id);
    state().update(|s| {
        s.busy = true;
        if s.in_wizard() {
            s.wizard.message.clear();
        } else {
            s.message.clear();
        }
    });
    let service = app_services().build;
    let unavailable = nsh_core::t!("signing.unavailable");
    crate::plugins::app_owner().run(move || {
        spawn(async move {
            let result = blocking(move || {
                service
                    .signing_provider()
                    .ok_or(unavailable)
                    .and_then(|provider| task(provider).map_err(|e| e.to_string()))
            })
            .await
            .map_err(|e| e.to_string())
            .and_then(|v| v);
            if state().with_untracked(|s| s.id != id) {
                return;
            }
            state().update(|s| s.busy = false);
            match result {
                Ok(value) => finish(value),
                Err(e) => {
                    if !state().with_untracked(Session::in_wizard) {
                        store::notices::post(store::notices::Level::Error, e.clone(), None);
                    }
                    error(e)
                }
            }
        });
    });
}

fn row() -> View {
    view().flex_row().items_center().min_w(px(0.)).gap_2()
}
fn label(key: &'static str) -> impl IntoElement {
    text(tr(key))
        .text_size(px(13.))
        .text_color(|| theme().foreground)
}
fn link(key: &'static str, action: impl Fn() + 'static) -> impl IntoElement {
    button()
        .on_press(action)
        .h(px(24.))
        .px_1p5()
        .rounded(px(4.))
        .items_center()
        .justify_center()
        .hover(|s| s.bg(|| theme().accent))
        .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
        .accessibility_label(tr(key))
        .child(
            text(tr(key))
                .text_color(crate::theme::link)
                .text_size(px(13.)),
        )
}
fn check(
    key: &'static str,
    selected: impl Fn() -> bool + Copy + 'static,
    action: impl Fn() + 'static,
) -> impl IntoElement {
    button()
        .accessibility_label(tr(key))
        .selected(selected)
        .h(px(26.))
        .px_1p5()
        .rounded(px(4.))
        .hover(|s| s.bg(|| theme().accent))
        .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
        .flex_row()
        .gap_1p5()
        .items_center()
        .on_press(action)
        .child(lucide_icon(
            move || {
                if selected() {
                    Lucide::SquareCheck
                } else {
                    Lucide::Square
                }
            },
            16.,
            move || {
                color(if selected() {
                    theme().ring
                } else {
                    theme().muted_foreground
                })
            },
        ))
        .child(label(key))
}

fn footer() -> View {
    row()
        .w_full()
        .flex_shrink_0()
        .px_5()
        .py_3()
        .gap_3()
        .border_t_1()
        .border_color(|| theme().border)
}
fn status() -> impl IntoElement {
    let message = || state().with(|s| SharedString::from(s.message.clone()));
    text(message)
        .flex_1()
        .min_w(px(0.))
        .truncate()
        .text_size(px(12.))
        .text_color(|| {
            if state().with(|s| s.failed) {
                theme().destructive
            } else {
                theme().muted_foreground
            }
        })
        .tooltip(crate::controls::hint_tooltip_with_max_width(message, 440.))
}
fn cancel() -> impl IntoElement {
    secondary_button(tr("modals.cancel"), close).min_w(px(82.))
}
fn form_row(key: &'static str, width: f32, body: impl IntoElement) -> View {
    row()
        .w_full()
        .child(view().w(px(width)).flex_shrink_0().child(label(key)))
        .child(view().flex_1().min_w(px(0.)).child(body))
}
fn field(
    key: &'static str,
    ext: &'static str,
    secret: bool,
    get: impl Fn() -> String + 'static,
    set: impl Fn(String) + Copy + 'static,
) -> View {
    field_frame()
        .w_full()
        .child(
            inline_input()
                .flex_1()
                .h(px(27.))
                .text_size(px(13.))
                .test_id(key)
                .label(tr(key))
                .disabled(busy)
                .masked(secret)
                .value(get)
                .on_change(move |v: &str| set(v.into())),
        )
        .child((!ext.is_empty()).then(|| {
            icon_button(
                Lucide::FolderOpen,
                tr("modals.browse"),
                || false,
                move || {
                    let id = state().with_untracked(|s| s.id);
                    spawn(async move {
                        let dialog = if ext == "folder" {
                            OpenDialog::folders()
                        } else {
                            OpenDialog::files().filter(FileFilter::new(ext, ext.split('|')))
                        };
                        match pick_paths(dialog.title(nsh_core::t!(key))).await {
                            Ok(Some(paths)) => {
                                if let Some(p) = paths.first()
                                    && state().with_untracked(|s| s.id == id)
                                {
                                    set(p.display().to_string())
                                }
                            }
                            Ok(None) => {}
                            Err(e) => {
                                if state().with_untracked(|s| s.id == id) {
                                    error(e.to_string());
                                }
                            }
                        }
                    });
                },
            )
        }))
}
fn input(key: &'static str, ext: &'static str, secret: bool) -> View {
    field(
        key,
        ext,
        secret,
        move || state().with(|s| s.field(key)),
        move |value| {
            state().update(|s| {
                s.fields.insert(key, value);
                s.message.clear();
                if matches!(key, "signing.team" | "signing.package") && !s.busy {
                    s.transfer = None;
                }
                if key == "signing.package" {
                    s.report = None
                }
            })
        },
    )
}
fn empty_choice(key: &'static str, id: &'static str) -> View {
    field_frame()
        .test_id(id)
        .accessible(true)
        .label(tr(key))
        .disabled(true)
        .w_full()
        .opacity(0.6)
        .child(view().flex_1())
        .child(lucide_icon(Lucide::ChevronDown, 14., || {
            color(theme().muted_foreground)
        }))
}

fn values(
    key: &'static str,
    options: impl Fn() -> Vec<String> + 'static,
    selected: impl Fn() -> String + 'static,
    choose: impl Fn(String) + Copy + 'static,
) -> impl IntoElement {
    let selected = computed(selected);
    popup_menu()
        .trigger(
            select_trigger()
                .w_full()
                .cursor_pointer()
                .tooltip(crate::controls::hint_tooltip(tr(key)))
                .child(
                    text(move || SharedString::from(selected.get()))
                        .flex_1()
                        .truncate()
                        .text_size(px(13.))
                        .text_color(|| theme().foreground),
                )
                .child(lucide_icon(Lucide::ChevronDown, 14., || {
                    color(theme().muted_foreground)
                })),
        )
        .child(dynamic(move || {
            options()
                .into_iter()
                .map(|name| {
                    let choice = name.clone();
                    icon_menu_radio_action(
                        move || selected.get() == choice,
                        name.clone(),
                        move || choose(name.clone()),
                    )
                    .into_element()
                })
                .collect::<Vec<_>>()
        }))
}
fn certificate_details(info: CertificateInfo) -> View {
    view()
        .flex_col()
        .w_full()
        .gap_1()
        .child(
            text(info.subject)
                .text_size(px(12.))
                .text_color(|| theme().foreground),
        )
        .child(
            text(format!(
                "{}   {}",
                nsh_core::t!("signing.until"),
                info.valid_until
            ))
            .text_size(px(12.))
            .text_color(move || {
                if info.valid_now {
                    theme().foreground
                } else {
                    theme().destructive
                }
            }),
        )
        .child(
            text(format!(
                "SHA-256\n{}",
                info.sha256.replace(':', ":\u{200b}")
            ))
            .text_size(px(12.))
            .text_color(|| theme().muted_foreground),
        )
}
fn available() -> bool {
    app_services()
        .build
        .signing_provider()
        .is_some_and(|p| p.remote().is_some())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::LanguageOption;
    use nsh_engine::{EngineConfig, Size};
    use nsh_testing::Headless;
    use open_deveco_core::ProductSigning;

    #[component]
    fn Harness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::ZhCn);
        view()
            .w_full()
            .flex_col()
            .child(primary_button(tr("signing.wizard"), open_wizard))
            .child(primary_button(tr("signing.structure"), || {
                state().set(Session {
                    page: Page::Structure,
                    draft: SigningSettings {
                        selected_product: "dev".into(),
                        products: vec![
                            ProductSigning {
                                name: "dev".into(),
                                bundle: "org.example.app".into(),
                                ..Default::default()
                            },
                            ProductSigning {
                                name: "staging-product".into(),
                                bundle: "org.example.staging".into(),
                                ..Default::default()
                            },
                        ],
                        ..Default::default()
                    },
                    ..Default::default()
                });
                state().update(|s| s.original = s.draft.clone());
            }))
            .child(primary_button(tr("release.title"), || {
                state().set(Session {
                    page: Page::Release,
                    release: release::Editor::fixture(),
                    draft: SigningSettings {
                        selected_product: "dev".into(),
                        products: vec![ProductSigning {
                            name: "dev".into(),
                            ..Default::default()
                        }],
                        ..Default::default()
                    },
                    ..Default::default()
                })
            }))
            .child(release_window())
            .child(wizard())
            .child(structure())
    }
    #[test]
    fn failed_release_restores_the_actions_in_the_same_window() -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<Harness>());
        config.viewport = Size::new(px(1100.), px(720.));
        let mut app = Headless::start(config).unwrap();
        app.wait_for("构建发布应用")?;
        app.press("构建发布应用")?;
        app.wait_for("待构建产品")?;
        app.press("role:checkbox")?;
        app.wait_for("id:release.select-product")?;
        assert!(
            app.screen()
                .accessibility(Some("id:release.build"))?
                .unwrap()
                .disabled
        );
        app.press("role:checkbox")?;
        assert!(!app.screen().matches("id:release.select-product")?);
        app.press("构建")?;
        app.wait_for("id:release.error")?;
        app.press("取消")?;
        app.wait_for("项目结构")?;
        Ok(())
    }
    #[test]
    fn project_pages_keep_edits_and_guard_the_shared_signing_file() -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<Harness>());
        config.viewport = Size::new(px(1100.), px(720.));
        let mut app = Headless::start(config).unwrap();
        app.wait_for("项目结构")?;
        app.press("项目结构")?;
        app.wait_for("基本信息")?;
        app.press("构建模式")?;
        app.press("添加构建模式")?;
        app.type_text("id:structure.mode", "staging")?;
        app.press("模块")?;
        app.press("添加已有模块")?;
        app.type_text("id:structure.module", "widgets")?;
        app.type_text("id:structure.src", "./widgets")?;
        app.press("添加构建目标")?;
        app.type_text("id:structure.target", "default")?;
        app.press("项目")?;
        app.press("构建模式")?;
        app.wait_for("staging")?;
        app.press("签名配置")?;
        app.wait_for("点击 + 添加签名配置。")?;
        app.wait_for("生成密钥和 CSR")?;
        app.press("构建模式")?;
        app.wait_for("staging")?;
        app.press("取消")?;
        app.press("项目结构")?;
        app.press("模块")?;
        app.wait_for("请添加已有模块来编辑构建目标。")?;
        app.press("取消")
    }

    #[test]
    fn add_bind_and_remove_in_project_structure() -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<Harness>());
        config.viewport = Size::new(px(1100.), px(720.));
        let mut app = Headless::start(config).unwrap();
        app.wait_for("项目结构")?;
        app.press("项目结构")?;
        app.wait_for("签名配置")?;
        app.press("签名配置")?;
        app.press("添加签名配置")?;
        app.wait_for("org.example.app")?;
        app.type_text("id:signing.name", "demo")?;
        app.press("id:confirm-signing-config")?;
        app.wait_for("demo")?;
        app.press("构建时签名")?;
        app.press("自动生成签名")?;
        app.wait_for("申请签名")?;
        app.press("移除签名配置")?;
        app.wait_for("点击 + 添加签名配置。")?;
        Ok(())
    }

    #[test]
    fn escape_closes_one_signing_layer_at_a_time() -> Result<(), String> {
        use nsh_core::platform::Os;
        use std::time::Duration;

        for os in [Os::MacOs, Os::Windows, Os::Linux] {
            let mut config = EngineConfig::new(nsh_testing::windowed_root::<Harness>());
            config.environment.os = os;
            config.viewport = Size::new(px(1100.), px(720.));
            let mut app = Headless::start(config).unwrap();
            app.wait_for("项目结构")?;
            app.press("项目结构")?;
            app.press("签名配置")?;
            app.press("添加签名配置")?;
            app.type_text("id:signing.name", "unsaved")?;
            app.press("org.example.app")?;
            app.wait_for("org.example.staging")?;
            app.press_key("escape")?;
            app.wait_for_gone("org.example.staging", Duration::from_secs(1))?;
            app.press("id:confirm-signing-config")?;
            app.wait_for("unsaved")?;

            app.press("添加签名配置")?;
            assert!(app.screen().accessibility(Some("移除签名配置"))?.is_none());
            assert!(
                app.screen()
                    .accessibility(Some("id:confirm-signing-config"))?
                    .is_some()
            );
            app.press("org.example.app")?;
            app.press("org.example.staging")?;
            app.wait_for("staging-product")?;
            app.type_text("id:signing.name", "discard")?;
            app.press_key("escape")?;
            app.wait_for_gone("id:signing.name", Duration::from_secs(1))?;
            app.wait_for("unsaved")?;
            assert!(app.screen().accessibility(Some("移除签名配置"))?.is_some());
            assert!(!app.shows("staging-product"));

            app.press("添加签名配置")?;
            app.wait_for("org.example.app")?;
            app.type_text("id:signing.name", "unsaved")?;
            app.press("id:confirm-signing-config")?;
            app.wait_for("请输入未使用的签名配置名称。")?;
            app.press_at(
                "id:signing.backdrop",
                nsh_core::geometry::point(px(12.), px(12.)),
            )?;
            app.wait_for_gone("id:signing.name", Duration::from_secs(1))?;
            app.wait_for("unsaved")?;
            assert!(!app.shows("请输入未使用的签名配置名称。"));
            assert_eq!(app.window_ids()?, ["main", "project-structure"]);
            app.press_key("escape")?;
            assert_eq!(app.window_ids()?, ["main"]);
        }
        Ok(())
    }

    #[test]
    fn wizard_switches_sources_and_expands_subject_fields() -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<Harness>());
        config.viewport = Size::new(px(1000.), px(720.));
        let mut app = Headless::start(config).unwrap();
        app.wait_for("生成密钥和 CSR")?;
        app.press("生成密钥和 CSR")?;
        app.wait_for("确认密码")?;
        app.press("选择已有密钥")?;
        app.wait_for("密钥密码")?;
        app.press("高级设置")?;
        app.wait_for("有效期（年）")?;
        Ok(())
    }

    #[test]
    fn separates_auto_debug_signing_from_remote_agc_alias() {
        let mut s = Session::default();
        s.draft.configs = vec![
            SigningConfig {
                name: "manual".into(),
                key_alias: Some("myLocalKey".into()),
                ..Default::default()
            },
            SigningConfig {
                name: "auto-debug".into(),
                key_alias: Some("agcDebug".into()),
                ..Default::default()
            },
            SigningConfig {
                name: "remote-release".into(),
                key_alias: Some("agc:prod-signer".into()),
                ..Default::default()
            },
        ];

        assert!(!is_auto_debug_signing(&s.draft.configs[0]));
        assert!(!is_remote_signing(&s.draft.configs[0]));
        assert!(is_auto_debug_signing(&s.draft.configs[1]));
        assert!(!is_remote_signing(&s.draft.configs[1]));
        assert!(!is_auto_debug_signing(&s.draft.configs[2]));
        assert!(is_remote_signing(&s.draft.configs[2]));

        // Switching to auto-generated debug config (`agcDebug`) keeps `automatic = true`.
        s.change_config(1);
        assert!(s.automatic);

        // Switching to remote signing (`agc:...`) must NOT set `automatic = true`.
        s.change_config(2);
        assert!(!s.automatic);

        // Switching back to `agcDebug` restores `automatic = true`.
        s.change_config(1);
        assert!(s.automatic);

        // Switching to a plain manual config sets `automatic = false`.
        s.change_config(0);
        assert!(!s.automatic);
    }
}
