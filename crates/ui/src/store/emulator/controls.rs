//! A control dialog always refers to the same running emulator job.
use super::*;
use open_deveco_core::{EmulatorCapabilities, EmulatorControl, GpxPlayback};
use std::path::PathBuf;

#[derive(Clone)]
pub(crate) struct Form {
    pub target: String,
    pub pid: Option<u32>,
    pub section: usize,
    pub caps: Option<EmulatorCapabilities>,
    pub busy: bool,
    pub success: bool,
    pub coordinates: [String; 3],
    pub values: [f64; 4],
    pub path: Option<PathBuf>,
    pub speed: u8,
    pub repeat: bool,
    pub playback: GpxPlayback,
    pub confirm: Option<EmulatorControl>,
    pub name: String,
    generation: u64,
}
impl Default for Form {
    fn default() -> Self {
        Self {
            target: String::new(),
            pid: None,
            section: 0,
            caps: None,
            busy: false,
            success: false,
            coordinates: Default::default(),
            values: [75., 300., 1000., 75.],
            path: None,
            speed: 1,
            repeat: false,
            playback: Default::default(),
            confirm: None,
            name: String::new(),
            generation: 0,
        }
    }
}
pub(crate) fn form() -> Signal<Form> {
    crate::projects::local::<Form>()
}
pub(crate) fn busy() -> bool {
    form().with(|s| s.busy)
}
pub(crate) fn active() -> bool {
    form().with(|f| {
        state().with(|s| {
            s.page == Page::Controls
                && s.inventory.instances.iter().any(|d| {
                    d.id == f.target && d.status == EmulatorStatus::Running && d.pid == f.pid
                })
        })
    })
}
pub(crate) fn error(message: String) {
    state().update(|s| s.error = message)
}
pub(super) fn open() {
    let (target, pid) = state().with_untracked(|s| {
        (
            s.id.clone(),
            s.inventory
                .instances
                .iter()
                .find(|d| d.id == s.id)
                .and_then(|d| d.pid),
        )
    });
    let generation = form().with_untracked(|f| f.generation.wrapping_add(1));
    form().set(Form {
        target,
        pid,
        generation,
        ..Default::default()
    });
    send(None)
}
pub(crate) fn play() {
    let command = form().with_untracked(|f| {
        Some(EmulatorControl::PlayGpxTrack {
            path: f.path.clone()?,
            speed: f.speed,
            repeat: f.repeat,
        })
    });
    if let Some(c) = command {
        send(Some(c))
    }
}
pub(crate) fn locate() {
    let point = form().with_untracked(|f| {
        let [lat, lon, alt] = &f.coordinates;
        let parse = |v: &String| v.trim().parse::<f64>().ok();
        Some(EmulatorControl::SetLocation {
            latitude: parse(lat).filter(|v| (-90.0..=90.).contains(v))?,
            longitude: parse(lon).filter(|v| (-180.0..=180.).contains(v))?,
            altitude: if alt.trim().is_empty() {
                None
            } else {
                Some(parse(alt).filter(|v| (-10000.0..=10000.).contains(v))?)
            },
        })
    });
    if point.is_some() {
        send(point)
    } else {
        error(nsh_core::t!("extended.invalid"))
    }
}
pub(crate) fn pick() {
    let generation = form().with_untracked(|s| s.generation);
    spawn(async move {
        use nsh_core::file_dialog::{FileFilter, OpenDialog};
        let dialog = OpenDialog::files()
            .title(nsh_core::t!("extended.import"))
            .filter(FileFilter::new("GPX", ["gpx"]));
        let selection = pick_paths(dialog).await;
        if generation != form().with_untracked(|s| s.generation) || !active() {
            return;
        }
        match selection {
            Ok(Some(paths)) => form().update(|s| s.path = paths.into_iter().next()),
            Ok(None) => (),
            Err(e) => error(e.to_string()),
        }
    });
}

#[derive(Clone, Default)]
struct Screen(Option<(String, Option<u32>, u32, u32)>);
pub(crate) fn screen() -> Option<(u32, u32)> {
    let (target, pid, w, h) = crate::projects::local::<Screen>().get().0?;
    let selected = super::super::selected_device_id()?;
    state()
        .with(|s| {
            s.inventory.instances.iter().any(|d| {
                d.id == target
                    && d.pid == pid
                    && d.status == EmulatorStatus::Running
                    && d.detail == selected
            })
        })
        .then_some((w, h))
}

pub(crate) fn poll() {
    if !active() || busy() {
        return;
    }
    let device = app_services().device;
    if let Some(service) = device.emulators() {
        let progress = form().with_untracked(|s| service.playback(&s.target));
        if form().with_untracked(|s| s.playback != progress) {
            form().update(|s| {
                if progress.error.is_some() {
                    s.success = false;
                }
                s.playback = progress;
            })
        }
    }
}
pub(crate) fn send(command: Option<EmulatorControl>) {
    if busy() || !active() {
        return;
    }
    let (id, generation, pid) = form().with_untracked(|s| (s.target.clone(), s.generation, s.pid));
    let resize = matches!(
        command,
        Some(
            EmulatorControl::Rotate { .. }
                | EmulatorControl::SetFoldState(_)
                | EmulatorControl::LoadSnapshot
                | EmulatorControl::RestoreCheckpoint(_)
        )
    );
    let refresh = command.is_none()
        || matches!(
            command,
            Some(
                EmulatorControl::CreateCheckpoint(_)
                    | EmulatorControl::RestoreCheckpoint(_)
                    | EmulatorControl::DeleteCheckpoint(_)
                    | EmulatorControl::SaveSnapshot
                    | EmulatorControl::LoadSnapshot
                    | EmulatorControl::SetQuickBoot(_)
            )
        );
    // Playback starts a worker. Its first frame is only acknowledged later.
    let creating = matches!(command, Some(EmulatorControl::CreateCheckpoint(_)));
    let applied =
        command.is_some() && !matches!(command, Some(EmulatorControl::PlayGpxTrack { .. }));
    let device = app_services().device;
    error(String::new());
    form().update(|s| {
        s.busy = true;
        s.success = false;
        s.confirm = None
    });
    crate::plugins::app_owner().run(|| {
        spawn(async move {
            let result = blocking(move || {
                let service = device
                    .emulators()
                    .ok_or_else(|| nsh_core::t!("extended.offline"))?;
                service
                    .inventory()
                    .instances
                    .into_iter()
                    .find(|d| d.id == id && d.pid == pid && d.status == EmulatorStatus::Running)
                    .ok_or_else(|| nsh_core::t!("extended.offline"))?;
                if let Some(action) = command {
                    service.control(&id, action).map_err(|e| e.to_string())?;
                }
                let caps = if refresh {
                    Some(service.capabilities(&id).map_err(|e| e.to_string())?)
                } else {
                    None
                };
                let size = if resize {
                    service
                        .display_size(&id)
                        .map_err(|e| e.to_string())?
                        .map(|(w, h)| (id, pid, w, h))
                } else {
                    None
                };
                Ok::<_, String>((caps, size))
            })
            .await
            .map_err(|e| e.to_string())
            .and_then(|v| v);
            if form().with_untracked(|s| s.generation) != generation {
                return;
            }
            form().update(|s| s.busy = false);
            if !active() {
                return;
            }
            match result {
                Ok((caps, size)) => {
                    form().update(|s| {
                        if caps.is_some() {
                            s.caps = caps;
                        }
                        if creating {
                            s.name.clear();
                        }
                        s.success = applied;
                    });
                    if resize {
                        crate::projects::local::<Screen>().set(Screen(size));
                    }
                    poll()
                }
                Err(e) => error(e),
            }
        })
    });
}
