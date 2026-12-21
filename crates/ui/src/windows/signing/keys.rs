use super::*;
use open_deveco_core::KeyRequest;

#[derive(Default, Clone)]
pub(super) struct Draft {
    fields: BTreeMap<&'static str, String>,
    existing: bool,
    advanced: bool,
    step_two: bool,
    pub(super) message: String,
}

impl Draft {
    pub(super) fn new() -> Self {
        Self {
            fields: BTreeMap::from([("signing.years", "25".into())]),
            ..Default::default()
        }
    }
    fn field(&self, key: &str) -> &str {
        self.fields.get(key).map(String::as_str).unwrap_or_default()
    }
    fn switch_source(&mut self) {
        self.existing = !self.existing;
        self.message.clear();
        for key in [
            "signing.password",
            "signing.confirm",
            "signing.key_password",
            "signing.csr",
            "signing.csr_folder",
        ] {
            self.fields.remove(key);
        }
    }
    fn csr_path(&self) -> Option<PathBuf> {
        let folder =
            open_deveco_core::path::expand_user_input_path(self.field("signing.csr_folder").trim());
        let file = filename(self.field("signing.csr"), ".csr")?;
        folder.is_absolute().then(|| folder.join(file))
    }
}

const ADVANCED: [(&str, &str); 6] = [
    ("signing.cn", "CN"),
    ("signing.unit", "OU"),
    ("signing.org", "O"),
    ("signing.city", "L"),
    ("signing.province", "ST"),
    ("signing.country", "C"),
];

fn filename(raw: &str, ext: &str) -> Option<String> {
    let name = raw.trim().strip_suffix(ext).unwrap_or(raw.trim());
    (!name.is_empty() && !name.contains(['/', '\\']) && name != "." && name != "..")
        .then(|| format!("{name}{ext}"))
}

fn resize(expanded: bool) {
    let frame = nsh_core::desktop::WindowFrame {
        height: Some(px(if expanded { 660. } else { 398. })),
        animated: Some(true),
        ..Default::default()
    };
    nsh_core::element::desktop::current_window().set_bounds(frame);
}

fn request(s: &Draft) -> Result<KeyRequest, String> {
    let alias = s.field("signing.alias").trim();
    let password = s.field("signing.password");
    let store = if s.existing {
        if password.trim().is_empty() {
            return Err(nsh_core::t!("signing.password_required"));
        }
        let path = open_deveco_core::path::expand_user_input_path(s.field("signing.store").trim());
        if path.extension().is_none_or(|e| e != "p12") {
            return Err(nsh_core::t!("signing.required"));
        }
        path
    } else {
        let folder =
            open_deveco_core::path::expand_user_input_path(s.field("signing.folder").trim());
        let name = filename(s.field("signing.keystore"), ".p12")
            .ok_or_else(tr_string("signing.required"))?;
        if password != s.field("signing.confirm") {
            return Err(nsh_core::t!("signing.mismatch"));
        }
        let classes = [
            password.chars().any(|c| c.is_ascii_lowercase()),
            password.chars().any(|c| c.is_ascii_uppercase()),
            password.chars().any(|c| c.is_ascii_digit()),
            password.chars().any(|c| c.is_ascii_punctuation()),
        ];
        if password.chars().count() < 8 || classes.into_iter().filter(|b| *b).count() < 2 {
            return Err(nsh_core::t!("signing.rule"));
        }
        folder.join(name)
    };
    if alias.is_empty() || !store.is_absolute() {
        return Err(nsh_core::t!("signing.required"));
    }
    let years = s
        .field("signing.years")
        .parse::<u32>()
        .ok()
        .filter(|v| (1..=100).contains(v))
        .ok_or_else(tr_string("signing.required"))?;
    let mut subject = Vec::new();
    for (key, attr) in ADVANCED {
        let mut v = s.field(key).trim();
        if attr == "CN" && v.is_empty() {
            v = alias
        }
        if !v.is_empty() {
            if attr == "C" && (v.len() != 2 || !v.chars().all(|c| c.is_ascii_alphabetic())) {
                return Err(nsh_core::t!("signing.country"));
            }
            let mut value = String::new();
            for ch in v.chars() {
                if ",+\"\\<>;=#".contains(ch) {
                    value.push('\\')
                }
                value.push(ch);
            }
            subject.push(format!("{attr}={value}"));
        }
    }
    let csr = if s.step_two {
        s.csr_path().ok_or_else(tr_string("signing.required"))?
    } else {
        store.with_extension("csr")
    };
    Ok(KeyRequest {
        existing: s.existing,
        store,
        alias: alias.to_owned(),
        years,
        store_password: password.to_owned(),
        key_password: s.field("signing.key_password").to_owned(),
        subject: subject.join(","),
        csr,
    })
}

fn next() {
    let request = match state().with_untracked(|s| request(&s.wizard)) {
        Ok(r) => r,
        Err(e) => {
            error(e);
            return;
        }
    };
    if !state().with_untracked(|s| s.wizard.step_two) {
        state().update(|session| {
            let s = &mut session.wizard;
            if s.field("signing.csr").is_empty() {
                s.fields.insert(
                    "signing.csr",
                    request
                        .store
                        .file_stem()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned(),
                );
            }
            if s.field("signing.csr_folder").is_empty() {
                s.fields.insert(
                    "signing.csr_folder",
                    request
                        .store
                        .parent()
                        .unwrap_or_else(|| std::path::Path::new(""))
                        .display()
                        .to_string(),
                );
            }
            s.step_two = true;
            s.message.clear();
        });
        resize(false);
    } else {
        let path = request.csr.display().to_string();
        run(
            move |p| p.generate_key_and_csr(&request),
            move |()| {
                close_wizard();
                let message = format!("{} {path}", nsh_core::t!("signing.created"));
                store::notices::post(store::notices::Level::Success, message.clone(), None);
                store::set_status_custom(message);
            },
        );
    }
}

fn key_input(key: &'static str, ext: &'static str, masked: bool) -> View {
    let required = matches!(
        key,
        "signing.keystore"
            | "signing.alias"
            | "signing.folder"
            | "signing.store"
            | "signing.password"
            | "signing.confirm"
            | "signing.csr"
            | "signing.csr_folder"
    );
    row()
        .w_full()
        .child(
            row()
                .w(px(190.))
                .gap_1()
                .flex_shrink_0()
                .child(required.then(|| {
                    text("*")
                        .text_size(px(13.))
                        .text_color(|| theme().destructive)
                }))
                .child(label(key)),
        )
        .child(view().flex_1().min_w(px(0.)).child(field(
            key,
            ext,
            masked,
            move || state().with(|s| s.wizard.field(key).to_owned()),
            move |value| {
                state().update(|s| {
                    if s.in_wizard() {
                        s.wizard.fields.insert(key, value);
                        s.wizard.message.clear();
                    }
                })
            },
        )))
}
fn first() -> View {
    view()
        .w_full()
        .gap_2()
        .flex_col()
        .child(
            when(
                || state().with(|s| s.wizard.existing),
                || key_input("signing.store", "p12", false),
            )
            .otherwise(|| key_input("signing.keystore", "", false)),
        )
        .child(when(
            || state().with(|s| !s.wizard.existing),
            || key_input("signing.folder", "folder", false),
        ))
        .child(when(
            || {
                state()
                    .with(|s| !s.wizard.existing && !s.wizard.field("signing.keystore").is_empty())
            },
            || {
                row().pl(px(198.)).child(
                    text(|| {
                        state().with(|s| {
                            let file = filename(s.wizard.field("signing.keystore"), ".p12")
                                .unwrap_or_default();
                            SharedString::from(format!(
                                "{}  {}",
                                nsh_core::t!("signing.destination"),
                                PathBuf::from(s.wizard.field("signing.folder"))
                                    .join(file)
                                    .display()
                            ))
                        })
                    })
                    .truncate()
                    .text_size(px(11.))
                    .text_color(|| theme().muted_foreground),
                )
            },
        ))
        .child(key_input("signing.password", "", true))
        .child(
            when(
                || state().with(|s| s.wizard.existing),
                || key_input("signing.key_password", "", true),
            )
            .otherwise(|| key_input("signing.confirm", "", true)),
        )
        .child(
            row()
                .child(label("signing.key"))
                .child(view().h(px(1.)).flex_1().bg(|| theme().border)),
        )
        .child(key_input("signing.alias", "", false))
        .child(link("signing.advanced", || {
            state().update(|s| s.wizard.advanced = !s.wizard.advanced);
            resize(state().with_untracked(|s| s.wizard.advanced));
        }))
        .child(when(
            || state().with(|s| s.wizard.advanced),
            || {
                view()
                    .flex_col()
                    .gap_2()
                    .w_full()
                    .child(key_input("signing.years", "", false))
                    .children(
                        ADVANCED
                            .into_iter()
                            .map(|(key, _)| key_input(key, "", false).into_element()),
                    )
            },
        ))
}

fn second() -> View {
    view()
        .w_full()
        .gap_3()
        .flex_col()
        .child(key_input("signing.csr", "", false))
        .child(key_input("signing.csr_folder", "folder", false))
        .child(label("signing.destination"))
        .child(
            text(|| {
                state().with(|s| {
                    s.wizard
                        .csr_path()
                        .map(|p| p.display().to_string())
                        .unwrap_or_default()
                })
            })
            .test_id("signing.csr_destination")
            .w_full()
            .text_size(px(13.))
            .text_color(|| theme().foreground),
        )
}

fn step_two() -> bool {
    state().with(|s| s.wizard.step_two)
}
fn step(key: &'static str, num: &'static str, second: bool) -> View {
    let active = move || step_two() == second;
    row()
        .child(
            view()
                .rounded(px(14.))
                .w(px(23.))
                .h(px(23.))
                .items_center()
                .justify_center()
                .bg(move || {
                    if active() {
                        theme().primary
                    } else {
                        theme().muted
                    }
                })
                .child(text(num).text_size(px(13.)).text_color(move || {
                    if active() {
                        theme().primary_foreground
                    } else {
                        theme().muted_foreground
                    }
                })),
        )
        .child(label(key))
}
pub(super) fn body() -> AnyElement {
    crate::modals::dismiss_on_escape(close_wizard);
    view()
        .flex_col()
        .flex_1()
        .min_h(px(0.))
        .w_full()
        .child(
            row()
                .px_5()
                .py_3()
                .child(step("signing.generate", "1", false))
                .child(view().h(px(1.)).flex_1().bg(|| theme().border))
                .child(step("signing.request_file", "2", true)),
        )
        .child(
            scroll().min_h(px(0.)).flex_1().child(
                view()
                    .px_5()
                    .py_2()
                    .w_full()
                    .child(when(step_two, second).otherwise(first)),
            ),
        )
        .child(when(
            || state().with(|s| !s.wizard.message.is_empty()),
            || {
                row().w_full().px_4().child(
                    text(|| state().with(|s| s.wizard.message.clone()))
                        .test_id("signing.key_error")
                        .w_full()
                        .text_size(px(12.))
                        .text_color(|| theme().destructive),
                )
            },
        ))
        .child(
            footer()
                .child(
                    when(step_two, || {
                        link("signing.back", || {
                            state().update(|s| {
                                s.wizard.step_two = false;
                                resize(s.wizard.advanced);
                                s.wizard.message.clear();
                            })
                        })
                    })
                    .otherwise(|| {
                        button()
                            .h(px(24.))
                            .px_1p5()
                            .rounded(px(4.))
                            .items_center()
                            .justify_center()
                            .hover(|s| s.bg(|| theme().accent))
                            .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
                            .on_press(|| state().update(|s| s.wizard.switch_source()))
                            .child(
                                text(|| {
                                    if state().with(|s| s.wizard.existing) {
                                        tr("signing.generate")()
                                    } else {
                                        tr("signing.existing")()
                                    }
                                })
                                .text_color(|| theme().ring)
                                .text_size(px(13.)),
                            )
                    }),
                )
                .child(view().flex_1())
                .child(secondary_button(tr("modals.cancel"), close_wizard).min_w(px(82.)))
                .child(
                    primary_button(
                        || {
                            if step_two() {
                                tr("signing.finish")()
                            } else {
                                tr("modals.next")()
                            }
                        },
                        next,
                    )
                    .test_id("signing.key_next")
                    .disabled(busy)
                    .min_w(px(82.)),
                ),
        )
        .into_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[component]
    fn WizardHost() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        state().set(Session {
            page: Page::Structure,
            message: "parent status".into(),
            failed: true,
            ..Default::default()
        });
        view()
            .size_full()
            .flex_col()
            .child(primary_button("Open", open_wizard))
            .child(text(|| {
                state()
                    .with(|s| format!("{} {} {}", s.message, s.failed, s.wizard.fields.is_empty()))
            }))
            .child(wizard())
    }

    #[test]
    fn existing_store_derives_the_csr_path_and_dismissal_clears_the_child_only()
    -> Result<(), String> {
        let mut ui = nsh_testing::Headless::start(nsh_engine::EngineConfig::new(
            nsh_testing::windowed_root::<WizardHost>(),
        ))
        .unwrap();
        let path = std::env::temp_dir().join("example.p12");
        ui.wait_for("Open")?;
        ui.press("Open")?;
        ui.wait_for("id:signing.folder")?;
        ui.type_text("id:signing.password", "test-only")?;
        ui.press("Select an existing key.")?;
        assert!(!ui.screen().matches("id:signing.folder")?);
        ui.type_text("id:signing.alias", "example")?;
        ui.type_text("id:signing.store", &path.display().to_string())?;
        ui.press("id:signing.key_next")?;
        ui.wait_for("Enter the keystore password.")?;
        ui.type_text("id:signing.password", "test-only")?;
        ui.press("Advance Setting")?;
        ui.type_text("id:signing.country", " CN ")?;
        ui.press("id:signing.key_next")?;
        ui.wait_for(&path.with_extension("csr").display().to_string())?;
        ui.press_key("escape")?;
        ui.wait_for("parent status true true")?;
        ui.press("Open")?;
        ui.wait_for("id:signing.confirm")?;
        assert!(!ui.screen().matches("id:signing.key_error")?);
        ui.press("Cancel")?;
        ui.wait_for("parent status true true")
    }
}
