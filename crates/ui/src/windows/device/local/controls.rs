//! The emulator command palette contains only capabilities exposed by the
//! active provider. Devices without a location backend cannot start playback.
use super::*;
use crate::{
    controls::scope_chip,
    store::emulator::controls::{self as ctl, form},
};
use open_deveco_core::{
    EmulatorCapabilities as Caps, EmulatorControl as Control, EmulatorFoldState as Fold,
    EmulatorKey as Key, EmulatorSensor as Sensor, EmulatorSnapshot as Snapshot,
};

const SECTIONS: [&str; 6] = [
    "extended.device",
    "extended.gps",
    "extended.battery",
    "extended.network",
    "extended.sensors",
    "extended.snapshots",
];

fn command(key: &'static str, cmd: Control) -> impl IntoElement {
    secondary_button(tr(key), move || ctl::send(Some(cmd.clone())))
        .test_id(key)
        .disabled(ctl::busy)
}
fn actions() -> View {
    row().flex_wrap().w_full()
}
fn column() -> View {
    view().flex_col().w_full().min_w(px(0.)).gap_3()
}

fn sensor_value(raw: &str, steps: bool) -> Option<f64> {
    let n = raw.trim().parse::<f64>().ok()?;
    ((0.0..=100000.).contains(&n) && (!steps || n.fract() == 0.)).then_some(n)
}

fn level(
    key: &'static str,
    index: usize,
    max: f64,
    apply: impl Fn(f64) -> Control + Copy + 'static,
) -> View {
    let value = move || form().with(|s| s.values[index]);
    let precise = matches!(key, "extended.light" | "extended.steps");
    let steps = key == "extended.steps";
    let raw = signal(form().with_untracked(|s| s.values[index].to_string()));
    let invalid = move || precise && raw.with(|s| sensor_value(s, steps).is_none());
    let disabled = move || ctl::busy() || invalid();
    let submit = move || {
        if !disabled() {
            ctl::send(Some(apply(value())));
        }
    };
    let readout = if precise {
        text_field()
            .w(px(84.))
            .label(tr(key))
            .test_id(&format!("{key}-value"))
            .disabled(ctl::busy)
            .value(move || raw.get())
            .style_when(invalid, |s| s.border_color(|| theme().destructive))
            .tooltip(crate::controls::hint_tooltip(tr(if steps {
                "extended.steps_range"
            } else {
                "extended.light_range"
            })))
            .on_change(move |v: &str| {
                raw.set(v.to_owned());
                form().update(|s| {
                    s.success = false;
                    if let Some(n) = sensor_value(v, steps) {
                        s.values[index] = n;
                    }
                });
            })
            .on_submit(move |_: &str| submit())
            .into_element()
    } else {
        text(move || format!("{:.0}", value()))
            .w(px(53.))
            .text_size(px(12.))
            .into_element()
    };
    actions()
        .child(view().w(px(96.)).child(caption(key)))
        .child(
            nsh_base::slider()
                .min(0.)
                .max(max)
                .step(1.)
                .disabled(ctl::busy)
                .value(move || nsh_base::SliderValue::Single(value()))
                .on_change(move |v: &nsh_base::SliderValue| {
                    raw.set(v.start().to_string());
                    form().update(|s| {
                        s.success = false;
                        s.values[index] = v.start()
                    })
                })
                .accessibility_label(tr(key))
                .track_style(|s| s.w(px(148.)).h(px(24.)).justify_center())
                .indicator_style(|s| s.h(px(4.)).rounded_full().bg(|| theme().muted))
                .range_style(|s| s.rounded_full().bg(|| theme().ring))
                .thumb_style(|s| s.size(px(12.)).rounded_full().bg(|| theme().ring)),
        )
        .child(readout)
        .child(
            primary_button(tr("extended.apply"), submit)
                .disabled(disabled)
                .test_id(key),
        )
}
fn device(cap: &Caps) -> View {
    let mut panel = column();
    if !cap.keys.is_empty() {
        let mut keys = actions();
        for k in &cap.keys {
            keys = keys.child(command(
                match k {
                    Key::Power => "extended.power",
                    Key::Home => "extended.home",
                    Key::Back => "extended.back",
                    Key::Recent => "extended.recent",
                    Key::VolumeUp => "extended.up",
                    Key::VolumeDown => "extended.down",
                },
                Control::PressKey(*k),
            ));
        }
        panel = panel.child(keys);
    }
    if cap.rotation {
        panel = panel.child(
            actions()
                .child(command(
                    "extended.left",
                    Control::Rotate { clockwise: false },
                ))
                .child(command(
                    "extended.right",
                    Control::Rotate { clockwise: true },
                )),
        );
    }
    if !cap.folds.is_empty() {
        let mut folds = actions();
        for fold in &cap.folds {
            folds = folds.child(command(
                match fold {
                    Fold::Open => "extended.opened",
                    Fold::HalfOpen => "extended.half",
                    Fold::Closed => "extended.closed",
                    Fold::Portrait => "extended.portrait",
                    Fold::Single => "extended.single",
                    Fold::Double => "extended.double",
                    Fold::Triple => "extended.triple",
                },
                Control::SetFoldState(*fold),
            ));
        }
        panel = panel.child(folds);
    }
    panel
}

fn location() -> View {
    let mut panel = column().gap_2();
    for (i, key) in [
        "extended.latitude",
        "extended.longitude",
        "extended.altitude",
    ]
    .into_iter()
    .enumerate()
    {
        panel = panel.child(
            row()
                .w_full()
                .child(view().w(px(145.)).child(caption(key)))
                .child(
                    text_field()
                        .test_id(key)
                        .flex_1()
                        .value(move || form().with(|f| f.coordinates[i].clone()))
                        .on_change(move |s: &str| {
                            form().update(|f| f.coordinates[i] = s.to_string())
                        }),
                ),
        );
    }
    let playing = || form().with(|s| s.playback.running);
    let mut options = actions();
    for speed in [1, 2, 4, 8] {
        options = options.child(
            scope_chip(
                format!("{speed}×"),
                move || form().with(|s| s.speed == speed),
                move || form().update(|s| s.speed = speed),
            )
            .disabled(playing),
        );
    }
    panel
        .child(
            primary_button(tr("extended.send"), ctl::locate)
                .test_id("extended.send")
                .disabled(move || playing() || ctl::busy()),
        )
        .child(heading("extended.track"))
        .child(caption("extended.track_hint"))
        .child(
            row()
                .w_full()
                .child(
                    secondary_button(tr("extended.import"), ctl::pick)
                        .disabled(move || playing() || ctl::busy()),
                )
                .child(
                    text(|| {
                        form().with(|s| {
                            s.path
                                .as_ref()
                                .and_then(|p| p.file_name())
                                .map(|v| v.to_string_lossy().into_owned())
                                .unwrap_or_default()
                        })
                    })
                    .text_size(px(12.))
                    .flex_1()
                    .truncate(),
                ),
        )
        .child(
            options.child(
                scope_chip(
                    tr("extended.repeat"),
                    || form().with(|s| s.repeat),
                    || form().update(|s| s.repeat = !s.repeat),
                )
                .disabled(move || playing() || ctl::busy()),
            ),
        )
        .child(
            actions()
                .child(when(
                    move || !playing(),
                    || {
                        primary_button(tr("extended.play"), ctl::play)
                            .disabled(|| ctl::busy() || form().with(|s| s.path.is_none()))
                    },
                ))
                .child(when(playing, || {
                    row()
                        .child(
                            secondary_button(
                                || {
                                    tr(if form().with(|s| s.playback.paused) {
                                        "extended.resume"
                                    } else {
                                        "extended.pause"
                                    })()
                                },
                                || {
                                    let paused = form().with_untracked(|s| s.playback.paused);
                                    ctl::send(Some(Control::PauseGpx(!paused)));
                                },
                            )
                            .disabled(ctl::busy),
                        )
                        .child(command("emulator.stop", Control::StopGpx))
                }))
                .child(
                    text(|| {
                        form().with(|s| {
                            let p = &s.playback;
                            if p.total == 0 {
                                String::new()
                            } else {
                                format!("{} / {}", p.current, p.total)
                            }
                        })
                    })
                    .text_size(px(12.)),
                ),
        )
        .child(
            text(|| form().with(|s| s.playback.error.clone().unwrap_or_default()))
                .text_color(|| theme().destructive)
                .text_size(px(12.)),
        )
}
fn battery(cap: &Caps) -> View {
    let mut panel = column();
    if cap.battery {
        panel = panel.child(level("extended.level", 0, 100., |n| {
            Control::SetBattery(n as u8)
        }));
    }
    if cap.charging {
        panel = panel.child(heading("extended.charging")).child(
            actions()
                .child(command("extended.plug", Control::SetCharging(true)))
                .child(command("extended.unplug", Control::SetCharging(false))),
        );
    }
    if cap.power_saver {
        panel = panel.child(heading("extended.mode")).child(
            actions()
                .child(command("extended.normal", Control::SetPowerSaver(false)))
                .child(command("extended.extreme", Control::SetPowerSaver(true))),
        );
    }
    panel
}
fn numeric<const N: usize>(
    label: &'static str,
    initial: [f64; N],
    min: f64,
    max: f64,
    command: impl Fn([f64; N]) -> Control + Copy + 'static,
) -> View {
    let raw = signal(initial.map(|v| v.to_string()));
    let parse = move || {
        raw.with(|text| {
            let mut values = [0.; N];
            for (i, s) in text.iter().enumerate() {
                let n = s.trim().parse::<f64>().ok()?;
                if !(min..=max).contains(&n) || (label == "extended.latency" && n.fract() != 0.) {
                    return None;
                }
                values[i] = n;
            }
            Some(values)
        })
    };
    let apply = move || {
        if let Some(values) = parse() {
            ctl::send(Some(command(values)))
        }
    };
    let mut fields = actions();
    for i in 0..N {
        if N == 3 {
            fields = fields.child(text(["X", "Y", "Z"][i]).text_size(px(12.)));
        }
        fields = fields.child(
            text_field()
                .label(tr(label))
                .w(px(76.))
                .test_id(&format!("{label}-{i}"))
                .value(move || raw.with(|v| v[i].clone()))
                .disabled(ctl::busy)
                .on_change(move |s: &str| {
                    raw.update(|v| v[i] = s.into());
                    form().update(|f| f.success = false);
                })
                .on_submit(move |_: &str| apply())
                .style_when(
                    move || parse().is_none(),
                    |s| s.border_color(|| theme().destructive),
                ),
        );
    }
    column().child(caption(label)).child(
        fields.child(
            secondary_button(tr("extended.send"), apply)
                .test_id(label)
                .disabled(move || ctl::busy() || parse().is_none()),
        ),
    )
}

fn sensors(cap: &Caps) -> View {
    let mut panel = column();
    for &s in &cap.sensors {
        let field = match s {
            Sensor::Light => ("extended.light", 1, 100000.),
            Sensor::Steps => ("extended.steps", 2, 100000.),
            Sensor::HeartRate => ("extended.heart", 3, 255.),
            Sensor::Shake => continue,
            Sensor::Gyroscope | Sensor::Magnetic => {
                let (k, bound) = if s == Sensor::Gyroscope {
                    ("extended.gyro", 100.)
                } else {
                    ("extended.magnetic", 10000.)
                };
                panel = panel.child(numeric(k, [0.; 3], -bound, bound, move |v| {
                    Control::SetSensorAxes(s, v)
                }));
                continue;
            }
            Sensor::Proximity | Sensor::Barometer | Sensor::Thermal => {
                let (k, value, min, max) = match s {
                    Sensor::Thermal => ("extended.thermal", 36.5, -20., 100.),
                    Sensor::Barometer => ("extended.pressure", 1013.25, 0., 1200.),
                    _ => ("extended.proximity", 0., 0., 1000.),
                };
                panel = panel.child(numeric(k, [value], min, max, move |[v]| {
                    Control::SetSensor(s, v)
                }));
                continue;
            }
        };
        panel = panel.child(level(field.0, field.1, field.2, move |v| {
            Control::SetSensor(s, v)
        }));
    }
    let mut preset = actions();
    if cap.sensors.contains(&Sensor::Steps) {
        preset = preset
            .child(command(
                "extended.still",
                Control::SetSensor(Sensor::Steps, 0.),
            ))
            .child(command(
                "extended.walk",
                Control::SetSensor(Sensor::Steps, 1000.),
            ));
    }
    if cap.sensors.contains(&Sensor::Shake) {
        preset = preset.child(command(
            "extended.shake",
            Control::SetSensor(Sensor::Shake, 1.),
        ));
    }
    panel.child(preset)
}
fn snapshots(caps: &Caps) -> View {
    let status = caps.snapshot;
    let mut panel = column().child(caption("extended.snap_hint"));
    if status == Snapshot::Incompatible {
        panel = panel.child(caption("extended.stale"));
    }
    panel = panel.child(actions().child(command("extended.save", Control::SaveSnapshot)));
    if matches!(status, Snapshot::Saved | Snapshot::QuickBoot) {
        panel = panel
            .child(
                actions().child(
                    scope_chip(
                        tr("extended.quick"),
                        move || status == Snapshot::QuickBoot,
                        move || {
                            ctl::send(Some(Control::SetQuickBoot(status != Snapshot::QuickBoot)))
                        },
                    )
                    .test_id("extended.quick")
                    .disabled(ctl::busy),
                ),
            )
            .child(
                actions().child(
                    secondary_button(tr("extended.load"), || {
                        form().update(|s| s.confirm = Some(Control::LoadSnapshot))
                    })
                    .test_id("extended.load")
                    .disabled(ctl::busy),
                ),
            );
    }
    let confirm = dynamic(|| {
        let (message, action, name) = match form().with(|s| s.confirm.clone()) {
            Some(Control::LoadSnapshot) => {
                ("extended.restore_hint", "extended.restore", String::new())
            }
            Some(Control::RestoreCheckpoint(n)) => ("extended.restore_hint", "extended.restore", n),
            Some(Control::DeleteCheckpoint(n)) => ("extended.forget_hint", "extended.forget", n),
            _ => return view().into_element(),
        };
        column()
            .child(caption(message))
            .child(
                actions()
                    .child(text(name).truncate().flex_1())
                    .child(secondary_button(tr("modals.cancel"), || {
                        form().update(|s| s.confirm = None)
                    }))
                    .child(
                        secondary_button(tr(action), || {
                            ctl::send(form().with_untracked(|s| s.confirm.clone()))
                        })
                        .test_id(action)
                        .disabled(ctl::busy),
                    ),
            )
            .into_element()
    });
    let existing = caps.checkpoints.clone();
    let disabled = move || {
        ctl::busy()
            || form().with(|s| {
                !open_deveco_core::valid_checkpoint_name(&s.name)
                    || existing.iter().any(|(name, _)| name == &s.name)
            })
    };
    let save = || {
        ctl::send(Some(Control::CreateCheckpoint(
            form().with_untracked(|s| s.name.clone()),
        )))
    };
    panel = panel
        .child(confirm)
        .child(caption("extended.checkpoint_hint"))
        .child(
            actions()
                .child(
                    text_field()
                        .flex_1()
                        .min_w(px(90.))
                        .test_id("extended.checkpoint")
                        .label(tr("extended.checkpoint"))
                        .placeholder(crate::i18n::tr_string("extended.checkpoint"))
                        .value(|| form().with(|s| s.name.clone()))
                        .disabled(ctl::busy)
                        .on_change(|v: &str| {
                            form().update(|s| {
                                s.name = v.into();
                                s.success = false;
                                s.confirm = None;
                            })
                        }),
                )
                .child(
                    secondary_button(tr("extended.create"), save)
                        .disabled(disabled)
                        .test_id("extended.create"),
                ),
        );
    for (name, ok) in caps.checkpoints.clone() {
        let restore = name.clone();
        let remove = name.clone();
        let mut line = actions().child(text(name).flex_1().truncate());
        if !ok {
            line = line.child(caption("extended.stale"));
        }
        panel = panel.child(
            line.child(
                secondary_button(tr("extended.load"), move || {
                    form().update(|s| s.confirm = Some(Control::RestoreCheckpoint(restore.clone())))
                })
                .disabled(move || !ok || ctl::busy()),
            )
            .child(
                secondary_button(tr("extended.forget"), move || {
                    form().update(|s| s.confirm = Some(Control::DeleteCheckpoint(remove.clone())))
                })
                .disabled(ctl::busy),
            ),
        );
    }
    panel
}
fn page() -> impl IntoElement {
    let selection = computed(|| form().with(|s| (s.caps.clone(), s.section)));
    let active = computed(ctl::active);
    dynamic(move || {
        if !active.get() {
            return caption("extended.offline").into_element();
        }
        let (caps, i) = selection.get();
        let Some(c) = caps else {
            // The header shows probe progress and the dialog footer reports
            // any error. Avoid leaving a busy message after a failed probe.
            return view().into_element();
        };
        let qemu = state().with_untracked(|s| {
            s.inventory
                .instances
                .iter()
                .any(|d| d.id == s.id && d.spec.provider == EmulatorBackend::OhosQemu)
        });
        let mut body = match i {
            0 if c.rotation || !c.folds.is_empty() || !c.keys.is_empty() => device(&c),
            1 if c.location => location(),
            2 if c.battery || c.charging || c.power_saver => battery(&c),
            3 if c.network => column().child(caption("extended.network_hint")).child(
                actions()
                    .child(command("extended.online", Control::SetNetwork(true)))
                    .child(command("extended.off", Control::SetNetwork(false))),
            ),
            4 if !c.sensors.is_empty() => sensors(&c),
            5 if c.snapshot != Snapshot::Unsupported => snapshots(&c),
            _ => column().child(caption("extended.unsupported")),
        };
        if i == 0 && c.camera {
            let mut patterns = actions();
            for (key, pattern) in [
                ("extended.bars", "bars"),
                ("extended.smpte", "smpte"),
                ("extended.squares", "squares"),
                ("extended.checkers", "checkers"),
                ("extended.cross", "cross"),
                ("extended.ramp", "ramp"),
                ("extended.noise", "noise"),
                ("extended.moving", "moving"),
            ] {
                patterns = patterns.child(command(key, Control::SetCameraPattern(pattern.into())));
            }
            body = body.child(caption("extended.camera")).child(patterns);
        }
        if i == 3 && c.latency {
            body = body.child(numeric("extended.latency", [0.], 0., 5000., |[v]| {
                Control::SetLatency(v as u16)
            }));
        }
        if qemu {
            let hint = |key: &'static str| view().w_full().test_id(key).child(caption(key));
            match i {
                0 => {
                    body = body.child(hint(if c.rotation {
                        "qemu_controls.rotate_hint"
                    } else {
                        "qemu_controls.rotation"
                    }));
                    if c.folds.is_empty() {
                        body = body.child(hint("qemu_controls.fold"));
                    }
                }
                1 if !c.location => body = body.child(hint("qemu_controls.location")),
                4 if c.sensors.is_empty() => body = body.child(hint("qemu_controls.sensors")),
                4 => {
                    if c.sensors.contains(&Sensor::Light) {
                        body = body.child(hint("qemu_controls.light_hint"));
                    }
                    if !c.sensors.contains(&Sensor::Shake) {
                        body = body.child(hint("qemu_controls.shake"));
                    }
                }
                _ => {}
            }
        }
        column()
            .child(heading(SECTIONS[i]))
            .child(body)
            .into_element()
    })
}
pub(super) fn is_open() -> bool {
    model::page() == Page::Controls
}
pub(super) fn dialog() -> impl IntoElement {
    tool_window(
        "open-deveco-emulator-controls",
        WindowKind::Dialog,
        (750., 520.),
        || nsh_core::t!("extended.title"),
        is_open,
        |open| {
            if !open {
                model::dismiss();
            }
        },
        || {
            crate::modals::dismiss_on_escape(|| {
                if form().with_untracked(|s| s.confirm.is_some()) {
                    form().update(|s| s.confirm = None);
                } else {
                    model::dismiss();
                }
            });
            view()
                .w_full()
                .h_full()
                .min_w(px(0.))
                .min_h(px(0.))
                .flex_col()
                .bg(|| theme().background)
                .text_color(|| theme().foreground)
                .child(window_title_bar(
                    Lucide::SlidersHorizontal,
                    tr("extended.title"),
                    None,
                ))
                .child(body())
                .child(problem())
        },
    )
}

fn body() -> impl IntoElement {
    let _poll = set_interval(std::time::Duration::from_millis(180), ctl::poll);
    let mut nav = view()
        .flex_col()
        .w_full()
        .p_2()
        .gap_1()
        .bg(|| theme().sidebar);
    for (i, key) in SECTIONS.into_iter().enumerate() {
        let selected = move || form().with(|s| s.section == i);
        nav = nav.child(
            button()
                .w_full()
                .h(px(30.))
                .flex_shrink_0()
                .flex_row()
                .items_center()
                .px_3()
                .rounded(px(5.))
                .on_press(move || {
                    form().update(|s| {
                        s.section = i;
                        s.confirm = None;
                        s.success = false;
                    });
                    if form().with_untracked(|s| s.caps.is_some()) {
                        ctl::error(String::new());
                    }
                })
                .test_id(key)
                .selected(selected)
                .bg(move || item_background(selected(), false))
                .hover(|s| s.bg(move || item_background(selected(), true)))
                .child(text(tr(key)).truncate().text_size(px(12.5))),
        );
    }
    row()
        .w_full()
        .flex_1()
        .min_h(px(0.))
        .overflow_hidden()
        .child(
            scroll()
                .w(px(166.))
                .flex_shrink_0()
                .h_full()
                .bg(|| theme().sidebar)
                .child(nav),
        )
        .child(
            view()
                .flex_1()
                .h_full()
                .min_w(px(0.))
                .flex_col()
                .child(
                    row()
                        .w_full()
                        .px_4()
                        .py_2()
                        .child(
                            text(|| state().with(|s| s.name.clone()))
                                .flex_1()
                                .truncate()
                                .font_weight(FontWeight::SEMIBOLD),
                        )
                        .child(when(ctl::busy, || caption("emulator.working")))
                        .child(when(
                            || form().with(|s| s.success),
                            || caption("extended.applied"),
                        ))
                        .child(
                            icon_button(
                                Lucide::RefreshCw,
                                tr("panels.refresh_devices"),
                                || false,
                                || ctl::send(None),
                            )
                            .test_id("extended-refresh")
                            .disabled(ctl::busy),
                        )
                        .child(
                            secondary_button(tr("emulator.close"), model::dismiss)
                                .test_id("extended.close"),
                        ),
                )
                .child(
                    scroll()
                        .flex_1()
                        .min_h(px(0.))
                        .w_full()
                        .child(view().w_full().p_4().child(page())),
                ),
        )
}
