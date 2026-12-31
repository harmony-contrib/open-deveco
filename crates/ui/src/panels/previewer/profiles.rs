//! Profile selection and per-device controls. Each slot owns its screen,
//! hit-testing geometry and input route for the lifetime of the preview.
use super::*;
use crate::controls::{option_checkbox, primary_button, secondary_button};
use nsh_base::{SliderValue, slider};
use std::path::Path;

pub(super) fn grid(panel: Panel, width: Signal<f32>, height: Signal<f32>) -> impl IntoElement {
    // Fit the grid to the pane. A narrow sidebar stacks devices so that
    // horizontal scrolling always belongs to just the zoomed canvas.
    let layout = computed(move || {
        let count = panel.count.get();
        (count, if width.get() < 440. { 1 } else { count.min(2) })
    });
    dynamic(move || {
        let (count, cols) = layout.get();
        let rows = count.div_ceil(cols);
        let cell = signal(0.);
        let cell_width = move || (width.get() / cols as f32).max(1.);
        effect(move || {
            cell.set((height.get() / rows as f32).max(if rows == 1 { 1. } else { 200. }));
            for viewport in panel.views.iter().take(count) {
                viewport.available.set(cell_width());
            }
        });
        let mut list = view().flex_col().w(move || px(cell_width() * cols as f32));
        for row in 0..rows {
            let mut devices = view()
                .flex_row()
                .w_full()
                .h(move || px(cell.get()))
                .flex_shrink_0();
            for index in row * cols..((row + 1) * cols).min(count) {
                let slot = panel.slot(index);
                devices = devices.child(
                    view()
                        .w(move || px(cell_width()))
                        .h_full()
                        .min_h(px(0.))
                        .flex_col()
                        .child(when(
                            move || index > 0 && !slot.error.get().is_empty(),
                            move || error_banner(move || slot.error.get()),
                        ))
                        .child(
                            when(
                                move || slot.frame.with(Option::is_some),
                                move || device_view(slot, cell),
                            )
                            .otherwise(move || {
                                view().size_full().items_center().justify_center().child(
                                    text(move || device_label(slot))
                                        .text_color(|| theme().muted_foreground)
                                        .text_size(px(12.)),
                                )
                            }),
                        ),
                );
            }
            list = list.child(devices);
        }
        if rows == 1 {
            view()
                .w_full()
                .min_h(px(0.))
                .flex_1()
                .child(list)
                .into_element()
        } else {
            scroll()
                .test_id("preview.grid")
                .w_full()
                .min_h(px(0.))
                .flex_1()
                .child(list)
                .into_element()
        }
    })
}

pub(super) fn font_slider(panel: Panel) -> impl IntoElement {
    let percent = signal(100.);
    effect(move || percent.set(panel.target.with(|t| f64::from(t.profile.font_scale))));
    view()
        .flex_row()
        .items_center()
        .gap_1()
        .w_full()
        .child(
            slider()
                .min(85.)
                .max(200.)
                .step(5.)
                .accessibility_label(tr("panels.preview_font"))
                .value(move || SliderValue::Single(percent.get()))
                .track_style(|s| s.h(px(24.)).flex_1().justify_center())
                .indicator_style(|s| s.h(px(3.)).bg(|| theme().primary))
                .thumb_style(|s| s.size(px(12.)).rounded(px(6.)).bg(|| theme().primary))
                .on_change(move |v: &SliderValue| {
                    if let SliderValue::Single(v) = v {
                        percent.set(*v)
                    }
                })
                .on_change_end(move |v: &SliderValue| {
                    if let SliderValue::Single(v) = v {
                        panel.profile(|p| p.font_scale = *v as u16)
                    }
                }),
        )
        .child(
            text(move || format!("{:.2}×", percent.get() / 100.))
                .text_size(px(11.))
                .text_color(|| theme().muted_foreground),
        )
}

fn affects_mock_generation(entry: &Path, path: &Path) -> bool {
    // The preview service reads the saved page and N-API declarations, then
    // updates the owning Stage module's mapping and creates missing stubs.
    path == entry
        || entry.ancestors().any(|dir| {
            path.strip_prefix(dir).is_ok_and(|relative| {
                relative.starts_with("src/mock") || relative.starts_with("src/main/cpp/types")
            })
        })
}

pub(super) fn create_mocks(panel: Panel) {
    if let Some(source) = panel.source.get_untracked() {
        if store::has_dirty_path(|path| affects_mock_generation(&source.entry, path)) {
            let message = nsh_core::t!("scaffold.save_first");
            store::preview::append(0, message.clone());
            store::preview::open_tool();
            store::set_status_custom(message);
            return;
        }
        match app_services()
            .preview
            .create_preview_mocks(&source.root, &source.entry)
        {
            Ok(path) => {
                store::files_written(std::slice::from_ref(&path));
                store::open_diagnostic_location(path, 1, 1);
                if !panel.paused.get_untracked() {
                    panel.launch(false);
                }
            }
            Err(e) => {
                store::preview::append(0, e.to_string());
                store::preview::open_tool();
            }
        }
    }
}

#[derive(Clone, PartialEq)]
pub(super) struct Draft {
    original: Option<String>,
    fields: [String; 5],
    device: PreviewDevice,
    locale: String,
    dark: bool,
    error: String,
}
impl Draft {
    fn new(p: Option<PreviewPreset>) -> Self {
        let original = p.as_ref().map(|p| p.id.clone());
        let preset = p.unwrap_or_else(|| PreviewPreset {
            id: String::new(),
            profile: PreviewDeviceProfile::default(),
            corner_radius: None,
        });
        let v = preset.profile;
        Self {
            original,
            fields: [
                preset.id,
                v.width.to_string(),
                v.height.to_string(),
                v.dpi.to_string(),
                preset
                    .corner_radius
                    .map(|v| v.to_string())
                    .unwrap_or_default(),
            ],
            device: v.device,
            locale: v.locale,
            dark: v.dark,
            error: String::new(),
        }
    }
    fn value(&self) -> Option<PreviewPreset> {
        let [id, width, height, dpi, radius] = &self.fields;
        let mut profile = PreviewDeviceProfile::new(self.device);
        profile.width = width.trim().parse().ok()?;
        profile.height = height.trim().parse().ok()?;
        profile.landscape = profile.width > profile.height;
        profile.dpi = dpi.trim().parse().ok()?;
        profile.locale = self.locale.clone();
        profile.dark = self.dark;
        let corner_radius = if radius.trim().is_empty() {
            None
        } else {
            Some(radius.trim().parse().ok()?)
        };
        if !profile.valid()
            || id.trim().is_empty()
            || id.len() > 96
            || corner_radius.is_some_and(|r| r > profile.width.min(profile.height) / 2)
        {
            return None;
        }
        Some(PreviewPreset {
            id: id.trim().into(),
            profile,
            corner_radius,
        })
    }
    fn validate(&self, items: &[PreviewPreset]) -> Result<PreviewPreset, &'static str> {
        let value = self.value().ok_or("profiles.invalid")?;
        if items
            .iter()
            .any(|i| i.id == value.id && Some(&i.id) != self.original.as_ref())
        {
            return Err("profiles.invalid");
        }
        Ok(value)
    }
    fn revalidate(&mut self, items: &[PreviewPreset]) {
        self.error = match self.validate(items) {
            Ok(_) => String::new(),
            Err(key) => tr(key)().to_string(),
        };
    }
}
fn custom(panel: Panel, list: Vec<PreviewPreset>) -> Result<(), String> {
    match app_services()
        .project
        .save_preview_presets(&store::current_project_root(), &list)
    {
        Ok(()) => {
            panel.custom.set(list);
            Ok(())
        }
        Err(e) => {
            let error = e.to_string();
            store::preview::append(0, error.clone());
            store::preview::open_tool();
            Err(error)
        }
    }
}
fn current(slot: Panel) -> PreviewPreset {
    let v = slot.views[slot.index];
    PreviewPreset {
        id: v.name.get().unwrap_or_default(),
        profile: v.target.get().profile,
        corner_radius: v.radius.get(),
    }
}
fn assign(slot: Panel, next: &PreviewPreset) {
    let v = slot.views[slot.index];
    v.name.set((!next.id.is_empty()).then(|| next.id.clone()));
    v.radius.set(next.corner_radius);
    v.target.update(|t| t.profile = next.profile.clone());
}
fn select(panel: Panel, item: &PreviewPreset) {
    let n = panel.count.get_untracked();
    let index = if panel.multi.get_untracked() { n } else { 0 };
    if index >= panel.views.len() {
        return;
    }
    let mut selected = item.clone();
    if index == 0 && item.id.is_empty() {
        let old = current(panel);
        if old.id.is_empty() && old.profile.device.foldable() && item.profile.device.foldable() {
            selected.profile.font_scale = old.profile.font_scale;
            selected.profile.dark = old.profile.dark;
            selected.profile.locale = old.profile.locale;
            if old.profile.landscape {
                std::mem::swap(&mut selected.profile.width, &mut selected.profile.height);
                selected.profile.landscape = true;
            }
        }
    }
    assign(panel.slot(index), &selected);
    if index > 0 {
        panel.slot(index).clear();
    }
    panel.count.set(index + 1);
    panel.manager.set(false);
    panel.launch_mode(PreviewReload::Profiles);
}
fn remove(panel: Panel, index: usize) {
    let n = panel.count.get_untracked();
    if n <= 1 || index >= n {
        return;
    }
    for i in index..n {
        let slot = panel.slot(i);
        // The SDK reassigns routes when a device moves. Do not present
        // the old slot's image or hit regions under the new device name.
        slot.clear();
        slot.status.set(PreviewState::Stopped);
        if i + 1 < n {
            assign(slot, &current(panel.slot(i + 1)));
        } else {
            slot.views[i].name.set(None);
            slot.views[i].radius.set(None);
            slot.target.set(PreviewTarget::default());
        }
    }
    panel.count.set(n - 1);
    panel.active.update(|active| {
        if *active > index {
            *active -= 1;
        } else if *active == index {
            *active = index.min(n - 2);
        }
    });
    panel.launch_mode(PreviewReload::Profiles);
}
fn builtin(device: PreviewDevice) -> PreviewPreset {
    PreviewPreset {
        id: String::new(),
        profile: PreviewDeviceProfile::new(device),
        corner_radius: None,
    }
}
fn toggle(panel: Panel, enabled: bool) {
    panel.multi.set(enabled);
    panel.active.set(0);
    let main = current(panel);
    let mut n = 1;
    if enabled {
        for device in [
            PreviewDevice::Phone,
            PreviewDevice::Unfolded,
            PreviewDevice::Tablet,
        ] {
            if main.profile.device != device {
                assign(panel.slot(n), &builtin(device));
                n += 1;
            }
        }
    }
    panel.count.set(n);
    for i in 1..panel.views.len() {
        panel.slot(i).clear()
    }
    panel.launch_mode(PreviewReload::Profiles);
}
fn close(panel: Panel) {
    panel.manager.set(false);
    panel.draft.set(None);
}
fn submit(panel: Panel) {
    let Some(draft) = panel.draft.get_untracked() else {
        return;
    };
    let mut items = panel.custom.get_untracked();
    let value = match draft.validate(&items) {
        Ok(value) => value,
        Err(key) => {
            let error = tr(key)().to_string();
            panel.draft.update(|d| {
                if let Some(d) = d {
                    d.error = error
                }
            });
            return;
        }
    };
    if let Some(item) = items
        .iter_mut()
        .find(|i| Some(&i.id) == draft.original.as_ref())
    {
        *item = value.clone()
    } else {
        items.push(value.clone())
    }
    if let Err(error) = custom(panel, items) {
        panel.draft.update(|d| {
            if let Some(d) = d {
                d.error = error
            }
        });
        return;
    }
    panel.draft.set(None);
    if let Some(old) = draft.original {
        for i in 0..panel.count.get_untracked() {
            if panel.views[i].name.get_untracked().as_deref() == Some(&old) {
                assign(panel.slot(i), &value);
                panel.launch_mode(PreviewReload::Profiles);
                break;
            }
        }
    }
}
fn label(key: &'static str) -> impl IntoElement {
    text(tr(key))
        .text_size(px(12.))
        .text_color(|| theme().muted_foreground)
}
fn row() -> View {
    view()
        .flex_row()
        .w_full()
        .items_center()
        .gap_1()
        .min_w(px(0.))
}
fn editor(panel: Panel, room: Signal<f32>) -> impl IntoElement {
    let update = move |cb: &dyn Fn(&mut Draft)| {
        let items = panel.custom.get_untracked();
        panel.draft.update(|d| {
            if let Some(d) = d {
                cb(d);
                d.revalidate(&items);
            }
        })
    };
    let field = move |i: usize| {
        let test_id = [
            "profiles.name",
            "profiles.width",
            "profiles.height",
            "profiles.dpi",
            "profiles.radius",
        ][i];
        text_field()
            .test_id(test_id)
            .h(px(30.))
            .min_w(px(0.))
            .flex_1()
            .value(move || {
                panel
                    .draft
                    .with(|d| d.as_ref().map(|v| v.fields[i].clone()).unwrap_or_default())
            })
            .on_change(move |s: &str| update(&|d| d.fields[i] = s.to_string()))
            .on_submit(move |_: &str| submit(panel))
    };
    view()
        .w_full()
        .flex_col()
        .gap_1p5()
        .child(label("profiles.id"))
        .child(row().child(field(0).auto_focus(true)))
        .child(label("profiles.device"))
        .child(config_menu(
            Lucide::Smartphone,
            move || {
                let kind = panel
                    .draft
                    .with(|d| d.as_ref().map(|d| d.device).unwrap_or_default());
                tr(DEVICES.iter().find(|(d, _)| *d == kind).unwrap().1)()
            },
            move || px((room.get() - 32.).clamp(60., 225.)),
            DEVICES
                .iter()
                .map(|&(kind, key)| {
                    menu_action(tr(key), move || {
                        update(&|d| {
                            d.device = kind;
                            let p = PreviewDeviceProfile::new(kind);
                            d.fields[1] = p.width.to_string();
                            d.fields[2] = p.height.to_string();
                            d.fields[3] = p.dpi.to_string();
                        })
                    })
                    .into_element()
                })
                .collect(),
        ))
        .child(label("profiles.resolution"))
        .child(row().child(field(1)).child(text("×")).child(field(2)))
        .child(label("panels.preview_locale"))
        .child(config_menu(
            Lucide::Languages,
            move || {
                panel.draft.with(|d| {
                    d.as_ref()
                        .map(|d| d.locale.clone())
                        .unwrap_or_default()
                        .into()
                })
            },
            move || px((room.get() - 32.).clamp(60., 210.)),
            [
                "zh_CN", "zh_TW", "en_US", "ru_RU", "de_DE", "fr_FR", "ja_JP", "ko_KR", "ar_EG",
                "he_IL", "fa_IR",
            ]
            .into_iter()
            .map(|locale| {
                menu_action(locale, move || update(&|d| d.locale = locale.to_string()))
                    .into_element()
            })
            .collect(),
        ))
        .child(option_checkbox(
            "panels.preview_dark",
            move || panel.draft.with(|d| d.as_ref().is_some_and(|d| d.dark)),
            move |v| update(&|d| d.dark = v),
        ))
        .child(label("profiles.dpi"))
        .child(row().child(field(3)))
        .child(label("profiles.radius"))
        .child(row().child(field(4)))
        .child(when(
            move || {
                panel
                    .draft
                    .with(|d| d.as_ref().is_some_and(|v| !v.error.is_empty()))
            },
            move || {
                text(move || {
                    panel
                        .draft
                        .with(|d| d.as_ref().map(|v| v.error.clone()).unwrap_or_default())
                })
                .test_id("profiles.error")
                .text_size(px(11.))
                .text_color(|| theme().destructive)
            },
        ))
        .child(
            row()
                .flex_wrap()
                .justify_end()
                .child(secondary_button(tr("modals.cancel"), move || {
                    panel.draft.set(None)
                }))
                .child(
                    primary_button(tr("profiles.ok"), move || submit(panel)).test_id("profiles.ok"),
                ),
        )
}

fn list(panel: Panel, deleting: Signal<Option<String>>) -> impl IntoElement {
    dynamic(move || {
        let n = panel.count.get();
        let multi = panel.multi.get();
        let mut content = view()
            .w_full()
            .flex_col()
            .gap_1()
            .child(option_checkbox(
                "profiles.multi",
                move || panel.multi.get(),
                move |enabled| toggle(panel, enabled),
            ))
            .child(label("profiles.running"));
        let mut active = vec![];
        for i in 0..n {
            let slot = panel.slot(i);
            let preset = current(slot);
            let mut line = row()
                .child(lucide_icon(Lucide::Smartphone, 14., || {
                    color(theme().muted_foreground)
                }))
                .child(
                    text(move || device_label(slot))
                        .min_w(px(0.))
                        .text_size(px(13.))
                        .flex_1()
                        .truncate()
                        .text_color(|| theme().foreground),
                );
            if !preset.id.is_empty() {
                let id = preset.id.clone();
                line = line.child(icon_button(
                    Lucide::Pencil,
                    tr("profiles.edit"),
                    || false,
                    move || {
                        let item = panel
                            .custom
                            .with_untracked(|items| items.iter().find(|v| v.id == id).cloned());
                        panel.draft.set(Some(Draft::new(item)))
                    },
                ));
            }
            active.push(preset);
            if n > 1 {
                line = line.child(icon_button(
                    Lucide::Minus,
                    tr("profiles.remove"),
                    || false,
                    move || remove(panel, i),
                ));
            }
            content = content.child(line.h(px(29.)));
        }
        content = content.child(label("profiles.available"));
        let all = DEVICES
            .iter()
            .map(|&(d, _)| builtin(d))
            .chain(panel.custom.get());
        for preset in all {
            if active.iter().any(|p| {
                p.id == preset.id && (!p.id.is_empty() || p.profile.device == preset.profile.device)
            }) {
                continue;
            }
            let name: SharedString = if preset.id.is_empty() {
                tr(DEVICES
                    .iter()
                    .find(|(d, _)| *d == preset.profile.device)
                    .unwrap()
                    .1)()
            } else {
                preset.id.clone().into()
            };
            let item = preset.clone();
            let mut line = row().child(
                button()
                    .h(px(29.))
                    .flex_1()
                    .min_w(px(0.))
                    .flex_row()
                    .gap_2()
                    .items_center()
                    .px_1()
                    .disabled(move || multi && n == 4)
                    .disabled_style(|s| s.opacity(0.45))
                    .hover(|s| s.bg(|| theme().accent))
                    .on_press(move || select(panel, &item))
                    .child(lucide_icon(Lucide::Smartphone, 14., || {
                        color(theme().muted_foreground)
                    }))
                    .child(
                        text(name)
                            .text_size(px(13.))
                            .truncate()
                            .text_color(|| theme().foreground),
                    ),
            );
            if !preset.id.is_empty() {
                let p = preset.clone();
                line = line
                    .child(icon_button(
                        Lucide::Pencil,
                        tr("profiles.edit"),
                        || false,
                        move || panel.draft.set(Some(Draft::new(Some(p.clone())))),
                    ))
                    .child(
                        icon_button(
                            Lucide::Trash,
                            tr("profiles.delete"),
                            || false,
                            move || deleting.set(Some(preset.id.clone())),
                        )
                        .test_id("profiles.delete"),
                    );
            }
            content = content.child(line);
        }
        for d in open_deveco_core::NewWidgetConfig::DIMENSIONS {
            let (width, height) = widget_viewport(d);
            let mut card = builtin(PreviewDevice::Phone);
            card.profile.width = width;
            card.profile.height = height;
            card.profile.dpi = 320;
            card.profile.landscape = width > height;
            content = content.child(
                button()
                    .w_full()
                    .h(px(29.))
                    .px_1()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .hover(|s| s.bg(|| theme().accent))
                    .disabled(move || multi && n == 4)
                    .disabled_style(|s| s.opacity(0.45))
                    .on_press(move || select(panel, &card))
                    .child(lucide_icon(Lucide::LayoutGrid, 14., || {
                        color(theme().muted_foreground)
                    }))
                    .child(
                        text(move || format!("{} · {d}", tr("widget.title")()))
                            .text_size(px(13.))
                            .truncate()
                            .text_color(|| theme().foreground),
                    ),
            );
        }
        content.child(
            secondary_button(tr("profiles.new"), move || {
                panel.draft.set(Some(Draft::new(None)))
            })
            .test_id("profiles.new"),
        )
    })
}
fn confirm_delete(panel: Panel, deleting: Signal<Option<String>>) -> impl IntoElement {
    let cancel = element_ref();
    nsh_core::element::after_render(move || cancel.focus());
    view()
        .w_full()
        .gap_2()
        .flex_col()
        .child(
            text(move || {
                let name = deleting.get().unwrap_or_default();
                nsh_core::t!("profiles.confirm_delete", name = name)
            })
            .text_size(px(13.))
            .w_full(),
        )
        .child(
            row()
                .flex_wrap()
                .justify_end()
                .child(
                    secondary_button(tr("modals.cancel"), move || deleting.set(None))
                        .element_ref(&cancel)
                        .test_id("profiles.cancel-delete"),
                )
                .child(
                    primary_button(tr("modals.delete"), move || {
                        let Some(id) = deleting.get_untracked() else {
                            return;
                        };
                        let mut items = panel.custom.get_untracked();
                        items.retain(|p| p.id != id);
                        if custom(panel, items).is_ok() {
                            deleting.set(None);
                        }
                    })
                    .test_id("profiles.confirm-delete"),
                ),
        )
}

pub(super) fn manager(panel: Panel, room: Signal<f32>) -> impl IntoElement {
    let deleting = signal(None::<String>);
    let back = move || {
        if deleting.with_untracked(Option::is_some) {
            deleting.set(None);
        } else if panel.draft.with_untracked(Option::is_some) {
            panel.draft.set(None);
        } else {
            close(panel);
            panel.manager_button.focus();
        }
    };
    // The top overlay owns Escape. A nested device/locale menu consumes it
    // before the editor, and the list receives it only after the editor.
    overlay()
        .anchor(&panel.manager_button)
        .placement(Placement::Bottom)
        .align(Align::End)
        .margin(px(5.))
        .offset(px(4.))
        .on_cancel(back)
        .on_press_outside(move |_: &Point<Points>| close(panel))
        .child(
            view()
                .test_id("profiles.manager")
                .w(move || px((room.get() - 10.).clamp(1., 330.)))
                .max_h(move || px((nsh_core::element::window().height.0 - 110.).clamp(100., 600.)))
                .flex_col()
                .p_2()
                .gap_2()
                .rounded(px(6.))
                .bg(|| theme().card)
                .border_1()
                .border_color(|| theme().border)
                .child(
                    row()
                        .justify_between()
                        .child(
                            text(move || {
                                tr(
                                    match panel
                                        .draft
                                        .with(|d| d.as_ref().map(|v| v.original.is_some()))
                                    {
                                        Some(true) => "profiles.edit",
                                        Some(false) => "profiles.create",
                                        None => "profiles.title",
                                    },
                                )()
                            })
                            .flex_1()
                            .min_w(px(0.))
                            .truncate()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(px(14.))
                            .text_color(|| theme().foreground),
                        )
                        .child(icon_button(
                            Lucide::X,
                            tr("tab_menu.close"),
                            || false,
                            move || close(panel),
                        )),
                )
                .child(
                    scroll()
                        .test_id("profiles.scroll")
                        .w_full()
                        .min_h(px(0.))
                        .child(
                            when(
                                move || deleting.with(Option::is_some),
                                move || confirm_delete(panel, deleting),
                            )
                            .otherwise(move || {
                                when(
                                    move || panel.draft.with(Option::is_some),
                                    move || editor(panel, room),
                                )
                                .otherwise(move || list(panel, deleting))
                            }),
                        ),
                ),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[component]
    fn Reassign() -> impl IntoElement {
        let panel = Panel::new();
        panel.multi.set(true);
        panel.count.set(3);
        panel.active.set(2);
        for (index, v) in panel.views.iter().take(3).enumerate() {
            v.name.set(Some(index.to_string()));
            v.radius.set(Some(index as u32));
            v.frame.set(Some(ImageSrc::rgba(1, 1, [255; 4])));
            v.regions.set(vec![PreviewRegion {
                file: "a.ets".into(),
                line: 1,
                column: 1,
                bounds: [1.; 4],
            }]);
            v.status.set(PreviewState::Running);
        }
        remove(panel, 1);
        assert_eq!(panel.count.get(), 2);
        assert_eq!(panel.active.get(), 1);
        assert!(panel.frame.with(Option::is_some));
        assert_eq!(panel.views[1].name.get().as_deref(), Some("2"));
        assert_eq!(panel.views[1].radius.get(), Some(2));
        for slot in &panel.views[1..=2] {
            assert!(slot.frame.with(Option::is_none));
            assert!(slot.regions.with(Vec::is_empty));
            assert_eq!(slot.status.get(), PreviewState::Stopped);
        }
        assert!(panel.views[2].name.get().is_none());
        panel.select_target(PreviewTarget::default());
        assert!(panel.views[0].name.get().is_none());
        assert!(panel.views[0].radius.get().is_none());
        text("slots reassigned")
    }
    #[test]
    fn moved_slots_discard_stale_frames_and_target_changes_clear_overrides() -> Result<(), String> {
        let cfg = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<Reassign>());
        nsh_testing::Headless::start(cfg)
            .unwrap()
            .wait_for("slots reassigned")
    }
    #[test]
    fn mock_generation_protects_unsaved_inputs_in_the_previewed_module() {
        let entry = Path::new("project/entry/src/main/ets/pages/Index.ets");
        assert!(affects_mock_generation(entry, entry));
        for path in [
            "project/entry/src/mock/mock-config.json5",
            "project/entry/src/mock/libdemo.mock.ets",
            "project/entry/src/main/cpp/types/libdemo/index.d.ts",
        ] {
            assert!(affects_mock_generation(entry, Path::new(path)), "{path}");
        }
        for path in [
            "project/entry/src/main/ets/pages/Other.ets",
            "project/entry/src/mock-extra/notes.txt",
            "project/feature/src/mock/mock-config.json5",
        ] {
            assert!(!affects_mock_generation(entry, Path::new(path)), "{path}");
        }
    }

    #[test]
    fn profile_size_rotation_and_bezel_are_validated() {
        let mut draft = Draft::new(None);
        assert!(draft.value().is_none());
        draft.fields[0] = "Large display".into();
        draft.fields[1] = "2000".into();
        draft.fields[2] = "1000".into();
        assert!(draft.value().unwrap().profile.landscape);
        draft.fields[4] = "501".into();
        assert!(draft.value().is_none());
        draft.fields[4] = "400".into();
        draft.fields[3] = "0".into();
        assert!(draft.value().is_none());
    }
}
