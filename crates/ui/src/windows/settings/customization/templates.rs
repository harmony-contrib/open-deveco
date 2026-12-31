use super::*;

fn key(value: Option<ExpansionKey>) -> SharedString {
    match value {
        None => tr("navigation.default")(),
        Some(ExpansionKey::Tab) => "Tab".into(),
        Some(ExpansionKey::Space) => tr("customization.space")(),
        Some(ExpansionKey::Enter) => "Enter".into(),
    }
}
const KEYS: [ExpansionKey; 3] = [ExpansionKey::Space, ExpansionKey::Tab, ExpansionKey::Enter];

fn toolbar(
    add: impl Fn() + 'static,
    duplicate: impl Fn() + 'static,
    remove: impl Fn() + 'static,
    restore: impl Fn() + 'static,
    empty: impl Fn() -> bool + Copy + 'static,
) -> View {
    row()
        .child(
            icon_button(Lucide::Plus, tr("customization.create"), || false, add)
                .test_id("template-add"),
        )
        .child(
            icon_button(Lucide::Trash, tr("customization.remove"), || false, remove)
                .test_id("template-remove")
                .disabled(empty),
        )
        .child(
            icon_button(
                Lucide::Copy,
                tr("customization.duplicate"),
                || false,
                duplicate,
            )
            .test_id("template-copy")
            .disabled(empty),
        )
        .child(
            icon_button(
                Lucide::RotateCcw,
                tr("customization.restore"),
                || false,
                restore,
            )
            .test_id("template-restore"),
        )
}

#[derive(Clone, Copy)]
struct Live(Signal<usize>);
impl Live {
    fn get(self) -> LiveTemplate {
        draft(|p| {
            p.live_templates
                .items
                .get(self.0.get())
                .cloned()
                .unwrap_or_default()
        })
    }
    fn update(self, f: impl FnOnce(&mut LiveTemplate)) {
        edit(|p| {
            if let Some(item) = p.live_templates.items.get_mut(self.0.get_untracked()) {
                f(item);
            }
        });
    }
    fn insert(self, duplicate: bool) {
        let mut item = if duplicate {
            self.get()
        } else {
            LiveTemplate {
                language: self.get().language,
                ..Default::default()
            }
        };
        if duplicate {
            item.abbreviation.push_str("_copy");
        }
        edit(|p| p.live_templates.items.push(item));
        self.0.set(draft(|p| p.live_templates.items.len() - 1));
    }
    fn remove(self) {
        let i = self.0.get_untracked();
        edit(|p| {
            if i < p.live_templates.items.len() {
                p.live_templates.items.remove(i);
            }
        });
        self.0
            .set(i.min(draft(|p| p.live_templates.items.len().saturating_sub(1))));
    }
    fn restore(self) {
        edit(|p| {
            for item in LiveTemplates::default().items {
                if !p
                    .live_templates
                    .items
                    .iter()
                    .any(|v| v.language == item.language && v.abbreviation == item.abbreviation)
                {
                    p.live_templates.items.push(item);
                }
            }
        });
    }
    fn list(self) -> impl IntoElement {
        let groups = computed(|| {
            draft(|p| {
                let mut groups = std::collections::BTreeMap::<String, Vec<usize>>::new();
                for (i, t) in p.live_templates.items.iter().enumerate() {
                    groups.entry(t.language.clone()).or_default().push(i);
                }
                groups
            })
        });
        dynamic(move || {
            let mut rows = view().w_full().flex_col();
            for (id, indices) in groups.get() {
                let check = id.clone();
                let change = id.clone();
                rows = rows.child(crate::controls::labeled_checkbox(
                    move || language(&id),
                    move || {
                        draft(|p| {
                            p.live_templates
                                .items
                                .iter()
                                .filter(|t| t.language == check)
                                .all(|t| t.enabled)
                        })
                    },
                    move |v| {
                        edit(|p| {
                            for t in p
                                .live_templates
                                .items
                                .iter_mut()
                                .filter(|t| t.language == change)
                            {
                                t.enabled = v;
                            }
                        })
                    },
                ));
                for i in indices {
                    rows = rows.child(view().pl_4().w_full().child(item(
                        move || {
                            let t = draft(|p| p.live_templates.items.get(i).cloned())
                                .unwrap_or_default();
                            let label = if t.abbreviation.is_empty() {
                                nsh_core::t!("customization.untitled")
                            } else {
                                t.abbreviation
                            };
                            format!(
                                "{}  {}   {}",
                                if t.enabled { "✓" } else { "–" },
                                label,
                                t.description
                            )
                        },
                        move || self.0.get() == i,
                        move || self.0.set(i),
                    )));
                }
            }
            rows
        })
    }
}

pub(super) fn live() -> impl IntoElement {
    let current = Live(
        use_context::<super::super::PageSelection>()
            .unwrap_or_default()
            .live,
    );
    let count = computed(|| draft(|p| p.live_templates.items.len()));
    effect(move || {
        let len = count.get();
        if current.0.get_untracked() >= len {
            current.0.set(len.saturating_sub(1));
        }
    });
    let empty = || draft(|p| p.live_templates.items.is_empty());
    let langs = languages();
    column()
        .child(crate::theme::preference(
            "customization.default_expand",
            choices(
                "customization.default_expand",
                KEYS,
                |k| key(Some(k)),
                || draft(|p| p.live_templates.key),
                |k| edit(|p| p.live_templates.key = k),
            ),
        ))
        .child(toolbar(
            move || current.insert(false),
            move || current.insert(true),
            move || current.remove(),
            move || current.restore(),
            empty,
        ))
        .child(table(current.list(), 168.))
        .child(when(
            move || !empty(),
            move || {
                let values = langs.clone();
                column()
                    .child(
                        row()
                            .child(option_checkbox(
                                "customization.enabled",
                                move || current.get().enabled,
                                move |v| current.update(|t| t.enabled = v),
                            ))
                            .child(text(tr("customization.context")).text_size(px(12.)))
                            .child(choices(
                                "customization.context",
                                values,
                                language,
                                move || {
                                    let t = current.get();
                                    languages()
                                        .into_iter()
                                        .find(|k| *k == t.language)
                                        .unwrap_or("arkts")
                                },
                                move |s| current.update(|t| t.language = s.into()),
                            )),
                    )
                    .child(field(
                        "customization.abbreviation",
                        move || current.get().abbreviation,
                        move |v| current.update(|t| t.abbreviation = v),
                    ))
                    .child(field(
                        "customization.description",
                        move || current.get().description,
                        move |v| current.update(|t| t.description = v),
                    ))
                    .child(area(
                        "customization.template_text",
                        move || current.get().text,
                        move |v| current.update(|t| t.text = v),
                    ))
                    .child(crate::theme::preference(
                        "customization.expand",
                        choices(
                            "customization.expand",
                            std::iter::once(None).chain(KEYS.map(Some)),
                            key,
                            move || current.get().key,
                            move |v| current.update(|t| t.key = v),
                        ),
                    ))
                    .child(hint("customization.variables"))
            },
        ))
}

#[derive(Clone, Copy)]
struct File(Signal<usize>, Signal<Option<usize>>);
impl File {
    fn get(self) -> FileTemplate {
        draft(|p| {
            p.file_templates
                .items
                .get(self.0.get())
                .cloned()
                .unwrap_or_default()
        })
    }
    fn file(self) -> TemplateFile {
        let t = self.get();
        self.1
            .get()
            .and_then(|i| t.children.get(i).cloned())
            .unwrap_or(t.file)
    }
    fn update(self, f: impl FnOnce(&mut FileTemplate)) {
        edit(|p| {
            if let Some(t) = p.file_templates.items.get_mut(self.0.get_untracked()) {
                f(t);
            }
        });
    }
    fn update_file(self, f: impl FnOnce(&mut TemplateFile)) {
        self.update(|t| match self.1.get_untracked() {
            Some(i) => {
                if let Some(child) = t.children.get_mut(i) {
                    f(child);
                }
            }
            None => f(&mut t.file),
        });
    }
    fn select(self, index: usize, child: Option<usize>) {
        self.0.set(index);
        self.1.set(child);
    }
    fn insert(self, duplicate: bool) {
        let mut next = if duplicate {
            self.get()
        } else {
            FileTemplate::default()
        };
        if duplicate {
            next.name.push_str(" (2)");
        }
        edit(|p| p.file_templates.items.push(next));
        self.select(draft(|p| p.file_templates.items.len() - 1), None);
    }
    fn child(self) {
        self.update(|t| t.children.push(TemplateFile::default()));
        self.1.set(self.get().children.len().checked_sub(1));
    }
    fn remove(self) {
        if let Some(i) = self.1.get_untracked() {
            self.update(|t| {
                if i < t.children.len() {
                    t.children.remove(i);
                }
            });
            self.1.set(None);
        } else {
            let i = self.0.get_untracked();
            edit(|p| {
                if i < p.file_templates.items.len() {
                    p.file_templates.items.remove(i);
                }
            });
            self.select(
                i.min(draft(|p| p.file_templates.items.len().saturating_sub(1))),
                None,
            );
        }
    }
    fn restore(self) {
        let name = self.get().name;
        edit(|p| {
            for t in FileTemplates::default().items {
                if let Some(i) = p
                    .file_templates
                    .items
                    .iter()
                    .position(|item| item.name == t.name)
                {
                    if name == t.name {
                        p.file_templates.items[i] = t;
                    }
                } else {
                    p.file_templates.items.push(t);
                }
            }
        });
        self.1.set(None);
    }
    fn list(self) -> impl IntoElement {
        let counts = computed(|| {
            draft(|p| {
                p.file_templates
                    .items
                    .iter()
                    .map(|t| t.children.len())
                    .collect::<Vec<_>>()
            })
        });
        dynamic(move || {
            let mut rows = view().w_full().flex_col();
            for (i, count) in counts.get().into_iter().enumerate() {
                rows = rows.child(item(
                    move || {
                        draft(|p| {
                            p.file_templates
                                .items
                                .get(i)
                                .map(|t| t.name.clone())
                                .filter(|s| !s.is_empty())
                                .unwrap_or_else(|| nsh_core::t!("customization.untitled"))
                        })
                    },
                    move || self.0.get() == i && self.1.get().is_none(),
                    move || self.select(i, None),
                ));
                for j in 0..count {
                    rows = rows.child(view().w_full().pl_4().child(item(
                        move || {
                            draft(|p| {
                                p.file_templates
                                    .items
                                    .get(i)
                                    .and_then(|t| t.children.get(j))
                                    .map(|f| format!("\u{24}{{NAME}}.{}", f.extension))
                                    .unwrap_or_default()
                            })
                        },
                        move || self.0.get() == i && self.1.get() == Some(j),
                        move || self.select(i, Some(j)),
                    )));
                }
            }
            rows
        })
    }
}
pub(super) fn files() -> impl IntoElement {
    let pages = use_context::<super::super::PageSelection>().unwrap_or_default();
    let current = File(pages.file, pages.child);
    let counts = computed(|| {
        draft(|p| {
            p.file_templates
                .items
                .iter()
                .map(|t| t.children.len())
                .collect::<Vec<_>>()
        })
    });
    effect(move || {
        let counts = counts.get();
        let selected = current.0.get_untracked();
        if selected >= counts.len() {
            current.0.set(counts.len().saturating_sub(1));
            current.1.set(None);
        } else if let Some(child) = current.1.get_untracked()
            && child >= counts[selected]
        {
            current.1.set(None);
        }
    });
    let empty = || draft(|p| p.file_templates.items.is_empty());
    column()
        .child(
            row()
                .child(view().w(px(142.)).child(toolbar(
                    move || current.insert(false),
                    move || current.insert(true),
                    move || current.remove(),
                    move || current.restore(),
                    empty,
                )))
                .child(
                    secondary_icon_button(
                        Lucide::FilePlus,
                        tr("customization.create_child"),
                        move || current.child(),
                    )
                    .disabled(move || empty() || current.get().children.len() >= 31)
                    .test_id("template-child"),
                ),
        )
        .child(table(current.list(), 132.))
        .child(when(
            move || !empty(),
            move || {
                column()
                    .child(when(
                        move || current.1.get().is_none(),
                        move || {
                            field(
                                "customization.name",
                                move || current.get().name,
                                move |v| current.update(|t| t.name = v),
                            )
                        },
                    ))
                    .child(field(
                        "customization.extension",
                        move || current.file().extension,
                        move |v| current.update_file(|f| f.extension = v),
                    ))
                    .child(area(
                        "customization.template_text",
                        move || current.file().text,
                        move |v| current.update_file(|f| f.text = v),
                    ))
                    .child(
                        row()
                            .child(option_checkbox(
                                "customization.reformat",
                                move || current.get().reformat,
                                move |v| current.update(|t| t.reformat = v),
                            ))
                            .child(option_checkbox(
                                "customization.live",
                                move || current.get().live,
                                move |v| current.update(|t| t.live = v),
                            )),
                    )
            },
        ))
        .child(area(
            "customization.header",
            || draft(|p| p.file_templates.header.clone()),
            |v| edit(|p| p.file_templates.header = v),
        ))
        .child(hint("customization.variables"))
}
