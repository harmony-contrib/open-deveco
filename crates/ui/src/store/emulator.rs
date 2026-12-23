//! Device manager presentation state. Background operations survive closing the tool window.
pub(crate) mod controls;
use crate::services::app_services;
use nsh_core::prelude::*;
use open_deveco_core::{
    EmulatorBackend, EmulatorCommand, EmulatorImageInfo, EmulatorInstance, EmulatorInventory,
    EmulatorSpec, EmulatorStatus,
};

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub(crate) enum Page {
    #[default]
    List,
    Hardware,
    Images,
    Details,
    Edit,
    Clone,
    Wipe,
    Delete,
    RemoveImage,
    Controls,
    Log,
}
impl Page {
    pub(crate) fn title(self) -> &'static str {
        match self {
            Self::Hardware | Self::Images | Self::Details => "emulator.new",
            Self::Edit => "emulator.edit",
            Self::Clone => "emulator.clone",
            Self::Wipe => "emulator.wipe",
            Self::Delete => "emulator.delete",
            Self::RemoveImage => "emulator.remove_image",
            Self::Controls => "extended.title",
            Self::Log => "emulator.logs",
            Self::List => "emulator.local",
        }
    }
}
#[derive(Default, Clone, PartialEq)]
pub(crate) struct Session {
    pub local: bool,
    pub inventory: EmulatorInventory,
    pub page: Page,
    pub kind: String,
    pub image: String,
    pub id: String,
    pub name: String,
    pub values: [String; 5],
    pub host_audio: bool,
    pub log: String,
    pub error: String,
    pub busy: bool,
    pub downloading: bool,
    pub download_generation: u64,
}

pub(crate) fn state() -> Signal<Session> {
    crate::projects::local::<Session>()
}
pub(crate) fn instances() -> Vec<EmulatorInstance> {
    state().with(|s| s.inventory.instances.clone())
}
/// The HDC serial bound to a running local emulator, when available.
pub(crate) fn serial(d: &EmulatorInstance) -> Option<String> {
    if d.status != EmulatorStatus::Running {
        return None;
    }
    let detail = d.detail.trim();
    if !detail.is_empty() {
        Some(detail.to_owned())
    } else {
        d.hdc_port.map(|port| format!("127.0.0.1:{port}"))
    }
}
pub(crate) fn page() -> Page {
    state().with(|s| s.page)
}
pub(crate) fn busy() -> bool {
    state().with(|s| s.busy)
}
pub(crate) fn dismiss() {
    state().update(|s| {
        s.page = Page::List;
        s.error.clear();
        s.log.clear();
    });
}
pub(crate) fn local() -> bool {
    state().with(|s| s.local)
}
pub(crate) fn select_local(local: bool) {
    state().update(|s| s.local = local);
}
pub(crate) fn go(page: Page) {
    state().update(|s| {
        s.page = page;
        s.error.clear();
    });
}

fn snapshot(inventory: EmulatorInventory) {
    let mut refresh = false;
    let mut select = None;
    let mut errors = Vec::new();
    state().update(|s| {
        for item in &inventory.instances {
            let prev = s.inventory.instances.iter().find(|old| old.id == item.id);
            if prev.is_some_and(|d| d.status == item.status) {
                continue;
            }
            if item.status == EmulatorStatus::Running {
                refresh = true;
                select = serial(item).or_else(|| select.take());
            } else if prev.is_some_and(|p| p.hdc_port.is_some()) {
                refresh = true;
            }
            if item.status == EmulatorStatus::Error {
                errors.push(format!("{} · {}", item.spec.name, item.detail));
            }
        }
        s.inventory = inventory;
    });
    for e in errors {
        super::set_status_custom(e);
    }
    if refresh {
        let linked = select.clone();
        super::state().update(|s| {
            s.emulator_revision = s.emulator_revision.wrapping_add(1);
            if let Some(id) = select {
                s.pending_emulator = Some(id);
            }
        });
        super::discover_devices(app_services().device, false);
        if let Some(serial) = linked {
            super::simulator::link_running(serial);
        }
    }
}

pub(crate) fn poll() {
    let needs_poll =
        state().with_untracked(|s| s.busy || s.inventory.instances.iter().any(|d| d.pid.is_some()));
    if !needs_poll {
        return;
    }
    if let Some(service) = app_services().device.emulators() {
        let inventory = service.inventory();
        if state().with_untracked(|s| s.inventory != inventory) {
            snapshot(inventory);
        }
    }
}

pub(crate) fn execute(cmd: EmulatorCommand) {
    if state().with_untracked(|s| s.busy) {
        return;
    }
    let device = app_services().device;
    if device.emulators().is_none() {
        return;
    }
    let removing = matches!(cmd, EmulatorCommand::RemoveImage(_));
    let finish = matches!(
        cmd,
        EmulatorCommand::Create(_)
            | EmulatorCommand::Edit(..)
            | EmulatorCommand::Clone(..)
            | EmulatorCommand::Delete(_)
            | EmulatorCommand::Wipe(_)
    );
    state().update(|s| {
        s.error.clear();
        s.busy = true;
        s.downloading = matches!(cmd, EmulatorCommand::Download(_));
        if s.downloading {
            s.download_generation = s.download_generation.wrapping_add(1);
        }
    });
    crate::plugins::app_owner().run(|| {
        spawn(async move {
            let worker = device.clone();
            let result = blocking(move || {
                worker
                    .emulators()
                    .expect("registered emulator service")
                    .execute(cmd)
            })
            .await
            .map_err(|e| e.to_string())
            .and_then(|r| r.map_err(|e| e.to_string()));
            if let Some(service) = device.emulators() {
                snapshot(service.inventory());
            }
            state().update(|s| {
                s.busy = false;
                s.downloading = false;
                if let Err(error) = &result {
                    s.error.clone_from(error);
                } else if removing && s.page == Page::RemoveImage {
                    s.page = Page::Images;
                    s.image.clear();
                } else if finish {
                    s.page = Page::List;
                }
            });
            if let Err(error) = result {
                super::set_status_custom(error);
            }
        });
    });
}

pub(crate) fn location() {
    spawn(async move {
        let dialog =
            nsh_core::file_dialog::OpenDialog::folders().title(nsh_core::t!("emulator.location"));
        match pick_paths(dialog).await {
            Ok(Some(paths)) => {
                if let Some(path) = paths.into_iter().next() {
                    execute(EmulatorCommand::SetDirectory(path));
                }
            }
            Ok(None) => (),
            Err(e) => state().update(|s| s.error = e.to_string()),
        }
    });
}
pub(crate) fn refresh(online: bool) {
    execute(EmulatorCommand::Refresh { online });
}
pub(crate) fn start(id: String, cold: bool) {
    execute(EmulatorCommand::Start(id, cold));
}
pub(crate) fn cancel() {
    if let Some(service) = app_services().device.emulators() {
        service.cancel_download();
    }
}

fn dimensions(kind: &str) -> [String; 5] {
    let (w, h) = match kind {
        "2in1" => (1920, 1080),
        "tablet" => (1600, 1200),
        "foldable" => (1200, 1200),
        "wearable" => (466, 466),
        _ => (720, 1280),
    };
    [4, 4096, 6, w, h].map(|v| v.to_string())
}

pub(crate) fn new_device() {
    state().update(|s| {
        s.page = Page::Hardware;
        s.host_audio = false;
        s.kind = "phone".into();
        s.id.clear();
        s.image.clear();
        s.name.clear();
        s.error.clear();
        s.values = dimensions(&s.kind);
    });
}

pub(crate) fn hardware(kind: &str) {
    state().update(|s| {
        s.kind = kind.into();
        s.values = dimensions(kind);
        s.image.clear();
    });
}

pub(crate) fn images() -> Vec<EmulatorImageInfo> {
    state().with(|s| {
        s.inventory
            .images
            .iter()
            .filter(|img| img.kind == s.kind)
            .cloned()
            .collect()
    })
}
pub(crate) fn choose_images() {
    let mut default = images();
    default.retain(|i| i.installed.is_some());
    let arch = if cfg!(target_arch = "aarch64") {
        "arm64"
    } else {
        "x86_64"
    };
    default.sort_by_key(|i| i.arch != arch);
    state().update(|s| {
        s.page = Page::Images;
        s.error.clear();
        if s.image.is_empty()
            && let Some(image) = default.first()
        {
            s.image.clone_from(&image.id);
        }
    });
    if state().with_untracked(|s| !s.inventory.images.iter().any(|img| img.kind == s.kind)) {
        refresh(true);
    }
}
pub(crate) fn image_selected() -> bool {
    state().with(|s| {
        s.inventory
            .images
            .iter()
            .any(|i| i.id == s.image && i.installed.is_some())
    })
}
pub(crate) fn details() {
    state().update(|s| {
        s.page = Page::Details;
        s.error.clear();
        if s.name.trim().is_empty() {
            let mut n = 1;
            let kind = match s.kind.as_str() {
                "2in1" => "2in1",
                "tablet" => "Tablet",
                "foldable" => "Foldable",
                "wearable" => "Wearable",
                _ => "Phone",
            };
            loop {
                let candidate = format!("OpenHarmony {kind} {n}");
                if !s
                    .inventory
                    .instances
                    .iter()
                    .any(|d| d.spec.name == candidate)
                {
                    s.name = candidate;
                    break;
                }
                n += 1;
            }
        }
    });
}
pub(crate) fn action(d: EmulatorInstance, page: Page) {
    let spec = d.spec;
    let id = d.id;
    state().update(|s| {
        s.error.clear();
        s.page = page;
        s.id.clone_from(&id);
        s.kind = spec.kind;
        s.host_audio = spec.host_audio;
        s.name = if page == Page::Clone {
            format!("{} 2", spec.name)
        } else {
            spec.name
        };
        s.values = [
            spec.cpu as u32,
            spec.memory_mb,
            spec.storage_gb,
            spec.width,
            spec.height,
        ]
        .map(|n| n.to_string());
        s.image = s
            .inventory
            .images
            .iter()
            .find(|i| i.installed.as_ref() == Some(&spec.image))
            .map(|i| i.id.clone())
            .unwrap_or_default();
        s.log.clear();
    });
    if page == Page::Controls {
        controls::open();
    }
    if page == Page::Log {
        load_log();
    }
}

pub(crate) fn load_log() {
    let id = state().with_untracked(|s| s.id.clone());
    let device = app_services().device;
    crate::plugins::app_owner().run(move || {
        spawn(async move {
            let query = id.clone();
            let result = blocking(move || {
                device
                    .emulators()
                    .ok_or_else(|| nsh_core::t!("health.unavailable"))?
                    .startup_log(&query)
                    .map_err(|e| e.to_string())
            })
            .await
            .map_err(|e| e.to_string())
            .and_then(|r| r);
            state().update(|s| {
                if s.id == id && s.page == Page::Log {
                    match result {
                        Ok(log) => s.log = log,
                        Err(e) => s.error = e,
                    }
                }
            });
        });
    });
}

fn command(s: &Session) -> Result<EmulatorCommand, &'static str> {
    use EmulatorCommand::*;
    let id = s.id.clone();
    if s.page == Page::RemoveImage {
        return Ok(RemoveImage(s.image.clone()));
    }
    if s.page == Page::Wipe {
        return Ok(Wipe(id));
    }
    if s.page == Page::Delete {
        return Ok(Delete(id));
    }
    let name = s.name.trim().to_owned();
    if name.is_empty()
        || s.inventory.instances.iter().any(|d| {
            (s.page != Page::Edit || d.id != id) && d.spec.name.eq_ignore_ascii_case(&name)
        })
    {
        return Err("emulator.bad_name");
    }
    if s.page == Page::Clone {
        return Ok(Clone(id, name));
    }
    let img = s
        .inventory
        .images
        .iter()
        .find(|i| i.id == s.image)
        .ok_or("emulator.choose")?;
    let [cpu, memory_mb, storage_gb, width, height] = s
        .values
        .each_ref()
        .map(|n| n.trim().parse::<u32>().unwrap_or_default());
    if !(1..=32).contains(&cpu)
        || !(1024..=65536).contains(&memory_mb)
        || !(2..=1024).contains(&storage_gb)
        || !(240..=8192).contains(&width)
        || !(240..=8192).contains(&height)
    {
        return Err("emulator.bad_size");
    }
    if s.page == Page::Edit
        && s.inventory
            .instances
            .iter()
            .any(|d| d.id == id && d.spec.storage_gb > storage_gb)
    {
        return Err("emulator.shrink");
    }
    let spec = EmulatorSpec {
        host_audio: s.host_audio,
        name,
        provider: EmulatorBackend::OhosQemu,
        version: img.version.clone(),
        api_version: img.api_version,
        kind: img.kind.clone(),
        arch: img.arch.clone(),
        cpu: cpu as u16,
        memory_mb,
        storage_gb,
        width,
        height,
        image: img.installed.clone().ok_or("emulator.choose")?,
    };
    if s.page == Page::Edit {
        Ok(Edit(id, spec))
    } else {
        Ok(Create(spec))
    }
}
pub(crate) fn submit() {
    match state().with_untracked(command) {
        Ok(cmd) => execute(cmd),
        Err(key) => state().update(|s| s.error = nsh_core::t!(key)),
    }
}
