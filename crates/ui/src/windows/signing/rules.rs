//! The docked ObfuscationHelper edits one release rule file at a time.
use super::*;
use open_deveco_core::Obfuscation;

const FLAGS: [(&str, &str); 5] = [
    ("release.property", "-enable-property-obfuscation"),
    ("release.top", "-enable-toplevel-obfuscation"),
    ("release.filename", "-enable-filename-obfuscation"),
    ("release.export", "-enable-export-obfuscation"),
    ("release.compact", "-compact"),
];

#[derive(Default, Clone)]
struct Rules {
    root: PathBuf,
    saved: Obfuscation,
    draft: Obfuscation,
    history: Vec<Obfuscation>,
    message: String,
    failed: bool,
}

fn editor() -> Signal<Rules> {
    crate::projects::local::<Rules>()
}
pub(super) fn dirty() -> bool {
    editor().with(|s| s.draft != s.saved)
}
fn flag(line: &str) -> &str {
    line.split('#').next().unwrap_or("").trim()
}
fn has(text: &str, option: &str) -> bool {
    text.lines().any(|l| flag(l) == option)
}
fn set(text: &mut String, option: &str, on: bool) {
    if on == has(text, option) {
        return;
    }
    if on {
        let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
        if !text.is_empty() && !text.ends_with('\n') {
            text.push_str(newline)
        }
        text.push_str(option);
        text.push_str(newline)
    } else {
        *text = text
            .split_inclusive('\n')
            .map(|line| {
                if flag(line) == option {
                    line.find('#').map_or("", |n| &line[n..])
                } else {
                    line
                }
            })
            .collect()
    }
}
fn fail(msg: String) {
    editor().update(|s| {
        s.message = msg;
        s.failed = true
    })
}
fn select(module: String, index: usize) {
    if dirty() {
        fail(nsh_core::t!("release.pending"));
        return;
    }
    let root = store::current_project_root();
    match app_services().project.obfuscation(&root, &module, index) {
        Ok(draft) => editor().update(|s| {
            s.root = root;
            s.saved = draft.clone();
            s.draft = draft;
            s.message.clear();
            s.failed = false;
        }),
        Err(e) => fail(e.to_string()),
    }
}
fn reset() {
    let (name, index) = editor().with_untracked(|s| (s.saved.module.clone(), s.saved.selected));
    editor().update(|s| s.draft = s.saved.clone());
    select(name, index)
}
fn selected_file(draft: &Obfuscation) -> Option<&str> {
    draft
        .files
        .get(draft.selected)
        .map(String::as_str)
        .filter(|file| !file.trim().is_empty())
}
fn apply() {
    let (root, draft) = editor().with_untracked(|s| (s.root.clone(), s.draft.clone()));
    if root != store::current_project_root() || store::build_busy() {
        return;
    }
    let Some(module) = store::release_modules()
        .into_iter()
        .find(|m| m.name == draft.module)
    else {
        return;
    };
    let Some(selected) = selected_file(&draft) else {
        return fail(nsh_core::t!("release.choose_rules"));
    };
    let files = [
        module.root.join("build-profile.json5"),
        module.root.join(selected),
    ];
    if store::has_dirty_path(|p| {
        files.iter().any(|f| f == p) || p.file_name() == files[1].file_name()
    }) {
        fail(nsh_core::t!("release.save_first"));
        return;
    }
    match app_services().project.save_obfuscation(&root, &draft) {
        Err(e) => fail(e.to_string()),
        Ok(saved) => {
            editor().update(|s| {
                s.history.insert(0, s.saved.clone());
                s.history.truncate(12);
                s.saved = saved.clone();
                s.draft = saved;
                s.message = nsh_core::t!("release.saved");
                s.failed = false;
            });
            store::files_written(&files)
        }
    }
}

pub(crate) fn open_rules() {
    crate::plugins::app_owner().run(reveal)
}
fn reveal() {
    if is_open() {
        close()
    }
    let tab = store::RightPanelTab::Obfuscation;
    if !tab.visible() {
        store::select_right_stripe_tab(tab)
    }
}

fn all() -> bool {
    editor().with(|s| FLAGS.iter().all(|(_, f)| has(&s.draft.rules, f)))
}
fn scenarios() -> View {
    let mut content = view()
        .w_full()
        .flex_col()
        .gap_2()
        .p_2()
        .bg(|| theme().background)
        .border_1()
        .border_color(|| theme().border)
        .child(check("release.all", all, || {
            let on = !all();
            editor().update(|s| {
                for (_, f) in FLAGS {
                    set(&mut s.draft.rules, f, on)
                }
            })
        }));
    for (label, f) in FLAGS {
        content = content.child(
            view()
                .pl_3()
                .tooltip(crate::controls::hint_tooltip(f))
                .child(check(
                    label,
                    move || editor().with(|s| has(&s.draft.rules, f)),
                    move || {
                        editor().update(|s| {
                            let on = !has(&s.draft.rules, f);
                            set(&mut s.draft.rules, f, on);
                        });
                    },
                )),
        );
    }
    content
}

fn modules() -> Vec<String> {
    store::release_modules()
        .into_iter()
        .map(|m| m.name)
        .collect()
}
fn history(s: &Rules) -> impl Iterator<Item = &Obfuscation> {
    s.history.iter().filter(|v| {
        v.module == s.draft.module && v.files == s.draft.files && v.selected == s.draft.selected
    })
}
fn history_label(v: &Obfuscation) -> String {
    format!(
        "{} · {}",
        v.module,
        v.revision.chars().take(8).collect::<String>()
    )
}

pub(crate) fn rules_panel() -> impl IntoElement {
    effect(|| {
        let root = store::current_project_root();
        if editor().with_untracked(|s| s.root != root) {
            editor().set(Rules {
                root,
                ..Default::default()
            });
            if let Some(module) = modules().first() {
                select(module.clone(), 0)
            }
        }
    });
    let content = view()
        .p_3()
        .w_full()
        .flex_col()
        .gap_2()
        .child(form_row(
            "release.modules",
            74.,
            values(
                "release.modules",
                modules,
                || editor().with(|s| s.draft.module.clone()),
                |m| select(m, 0),
            ),
        ))
        .child(form_row(
            "release.history",
            74.,
            values(
                "release.history",
                || editor().with(|s| history(s).map(history_label).collect()),
                || nsh_core::t!("release.choose"),
                |v| {
                    editor().update(|s| {
                        let old = history(s).find(|h| history_label(h) == v).cloned();
                        if let Some(item) = old {
                            s.draft.rules = item.rules;
                            s.draft.enabled = item.enabled;
                        }
                    })
                },
            ),
        ))
        .child(check(
            "release.enabled",
            || editor().with(|s| s.draft.enabled),
            || editor().update(|s| s.draft.enabled = !s.draft.enabled),
        ))
        .child(label("release.scenarios"))
        .child(scenarios())
        .child(values(
            "release.rules",
            || editor().with(|s| s.draft.files.clone()),
            || {
                editor().with(|s| {
                    s.draft
                        .files
                        .get(s.draft.selected)
                        .cloned()
                        .unwrap_or_default()
                })
            },
            |name| {
                let draft = editor().with_untracked(|s| s.draft.clone());
                if let Some(i) = draft.files.iter().position(|f| *f == name) {
                    select(draft.module, i)
                }
            },
        ))
        .child(
            crate::controls::text_field()
                .multiline(true)
                .max_length(4 * 1024 * 1024)
                .w_full()
                .h(px(154.))
                .placeholder(tr_string("release.hint"))
                .value(|| editor().with(|s| s.draft.rules.clone()))
                .on_change(|v: &str| editor().update(|s| s.draft.rules = v.into())),
        )
        .child(
            text(tr("release.hint"))
                .text_size(px(12.))
                .text_color(|| theme().muted_foreground),
        );
    view()
        .w_full()
        .flex_1()
        .min_h(px(0.))
        .flex_col()
        .child(scroll().flex_1().w_full().min_h(px(0.)).child(content))
        .child(
            text(|| {
                editor().with(|s| {
                    SharedString::from(if !s.failed && s.draft != s.saved {
                        String::new()
                    } else {
                        s.message.clone()
                    })
                })
            })
            .px_3()
            .text_size(px(12.))
            .text_color(|| {
                if editor().with(|s| s.failed) {
                    theme().destructive
                } else {
                    theme().muted_foreground
                }
            }),
        )
        .child(
            row()
                .w_full()
                .p_2()
                .flex_shrink_0()
                .border_t_1()
                .border_color(|| theme().border)
                .child(link("release.title", || {
                    if dirty() {
                        fail(nsh_core::t!("release.pending"))
                    } else {
                        super::open_release()
                    }
                }))
                .child(view().flex_1())
                .child(secondary_button(tr("release.reset"), reset))
                .child(primary_button(tr("release.apply"), apply).disabled(|| {
                    !dirty()
                        || store::build_busy()
                        || editor().with(|s| selected_file(&s.draft).is_none())
                })),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn history_and_apply_handle_partial_rule_metadata() {
        let mut draft = Obfuscation {
            module: "entry".into(),
            revision: "短".into(),
            files: vec!["rules.txt".into(), "  ".into()],
            ..Default::default()
        };
        assert_eq!(history_label(&draft), "entry · 短");
        draft.revision = "编译历史一二三四五".into();
        assert_eq!(history_label(&draft), "entry · 编译历史一二三四");
        assert_eq!(selected_file(&draft), Some("rules.txt"));
        draft.selected = 1;
        assert!(selected_file(&draft).is_none());
        draft.selected = usize::MAX;
        assert!(selected_file(&draft).is_none());
    }

    #[test]
    fn switches_preserve_comments_and_keep_lists() {
        let mut value = "# -compact\r\n-keep\r\n./src/**\r\n-compact # note\r\n".to_owned();
        set(&mut value, "-compact", false);
        assert_eq!(value, "# -compact\r\n-keep\r\n./src/**\r\n# note\r\n");
        set(&mut value, "-compact", true);
        set(&mut value, "-compact", true);
        assert!(value.ends_with("# note\r\n-compact\r\n"));
    }
}
