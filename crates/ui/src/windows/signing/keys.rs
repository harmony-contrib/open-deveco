use super::*;
use open_deveco_core::KeyRequest;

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

fn request(s: &Session) -> Result<KeyRequest, String> {
    let folder = open_deveco_core::path::expand_user_input_path(&s.field("signing.folder"));
    let alias = s.field("signing.alias");
    let password = s.field("signing.password");
    let store = if s.existing {
        open_deveco_core::path::expand_user_input_path(&s.field("signing.store"))
    } else {
        let name = filename(&s.field("signing.keystore"), ".p12")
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
    if alias.trim().is_empty() || !folder.is_absolute() || !store.is_absolute() {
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
        let mut v = s.field(key);
        if attr == "CN" && v.trim().is_empty() {
            v = alias.clone()
        }
        if !v.trim().is_empty() {
            if attr == "C" && (v.len() != 2 || !v.chars().all(|c| c.is_ascii_alphabetic())) {
                return Err(nsh_core::t!("signing.country"));
            }
            let mut value = String::new();
            for ch in v.trim().chars() {
                if ",+\"\\<>;=#".contains(ch) {
                    value.push('\\')
                }
                value.push(ch);
            }
            subject.push(format!("{attr}={value}"));
        }
    }
    let csr_folder = if s.step_two {
        open_deveco_core::path::expand_user_input_path(&s.field("signing.csr_folder"))
    } else {
        folder.clone()
    };
    if !csr_folder.is_absolute() {
        return Err(nsh_core::t!("signing.required"));
    }
    let csr = filename(&s.field("signing.csr"), ".csr");
    if s.step_two && csr.is_none() {
        return Err(nsh_core::t!("signing.required"));
    }
    Ok(KeyRequest {
        existing: s.existing,
        store,
        alias,
        years,
        store_password: password,
        key_password: s.field("signing.key_password"),
        subject: subject.join(","),
        csr: csr_folder.join(csr.unwrap_or_default()),
    })
}

fn next() {
    let request = match state().with_untracked(request) {
        Ok(r) => r,
        Err(e) => {
            error(e);
            return;
        }
    };
    if !state().with_untracked(|s| s.step_two) {
        state().update(|s| {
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
                s.fields
                    .insert("signing.csr_folder", s.field("signing.folder"));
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
        .child(view().flex_1().min_w(px(0.)).child(input(key, ext, masked)))
}
fn first() -> View {
    view()
        .w_full()
        .gap_2()
        .flex_col()
        .child(
            when(
                || state().with(|s| s.existing),
                || key_input("signing.store", "p12", false),
            )
            .otherwise(|| key_input("signing.keystore", "", false)),
        )
        .child(key_input("signing.folder", "folder", false))
        .child(when(
            || state().with(|s| !s.existing && !s.field("signing.keystore").is_empty()),
            || {
                row().pl(px(198.)).child(
                    text(|| {
                        state().with(|s| {
                            let file =
                                filename(&s.field("signing.keystore"), ".p12").unwrap_or_default();
                            SharedString::from(format!(
                                "{}  {}",
                                nsh_core::t!("signing.destination"),
                                PathBuf::from(s.field("signing.folder"))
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
                || state().with(|s| s.existing),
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
            state().update(|s| s.advanced = !s.advanced);
            resize(state().with_untracked(|s| s.advanced));
        }))
        .child(when(
            || state().with(|s| s.advanced),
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
            text(|| state().with(|s| SharedString::from(s.field("signing.csr_folder"))))
                .text_size(px(13.))
                .text_color(|| theme().foreground),
        )
}

fn step_two() -> bool {
    state().with(|s| s.step_two)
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
            || state().with(|s| !s.message.is_empty()),
            || row().h(px(22.)).px_4().child(status()),
        ))
        .child(
            footer()
                .child(
                    when(step_two, || {
                        link("signing.back", || {
                            state().update(|s| {
                                s.step_two = false;
                                resize(s.advanced);
                                s.message.clear();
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
                            .on_press(|| {
                                state().update(|s| {
                                    s.existing = !s.existing;
                                    s.message.clear();
                                    s.fields.remove("signing.key_password");
                                })
                            })
                            .child(
                                text(|| {
                                    if state().with(|s| s.existing) {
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
                    .min_w(px(82.)),
                ),
        )
        .into_element()
}
