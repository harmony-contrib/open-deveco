use super::providers::{DevEco, EmulatorProvider, Qemu};
use super::*;
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::process::{Child, Command, Stdio};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

#[derive(Debug)]
pub(super) struct Job {
    stop: Arc<AtomicBool>,
    pub(super) controls: Option<controls::Session>,
    thread: Option<JoinHandle<()>>,
}
impl Job {
    pub(super) fn finished(&self) -> bool {
        self.thread.as_ref().is_none_or(|t| t.is_finished())
    }
    pub(super) fn request_stop(&self) {
        self.stop.store(true, Ordering::Release);
    }
    pub(super) fn stop(&mut self) -> CoreResult<()> {
        self.request_stop();
        if let Some(handle) = self.thread.take() {
            handle
                .join()
                .map_err(|_| failed("Emulator worker panicked"))?;
        }
        Ok(())
    }
}
impl Drop for Job {
    fn drop(&mut self) {
        if let Err(e) = self.stop() {
            log::error!("{e}");
        }
    }
}

struct OwnedChild(Child);
impl Drop for OwnedChild {
    fn drop(&mut self) {
        if self.0.try_wait().ok().flatten().is_none() {
            if let Err(e) = self.0.kill() {
                log::warn!("Emulator termination: {e}");
            }
            if let Err(e) = self.0.wait() {
                log::warn!("Emulator wait: {e}");
            }
        }
    }
}

// Capture via a file, so a server inheriting the command's stdout cannot keep a pipe open.
pub(super) fn output(command: &mut Command) -> CoreResult<String> {
    let mut temp = tempfile::tempfile().map_err(failed)?;
    let mut process = OwnedChild(
        command
            .stdin(Stdio::null())
            .stdout(temp.try_clone().map_err(failed)?)
            .stderr(temp.try_clone().map_err(failed)?)
            .spawn()
            .map_err(failed)?,
    );
    let start = Instant::now();
    loop {
        if let Some(status) = process.0.try_wait().map_err(failed)? {
            temp.rewind().map_err(failed)?;
            let mut bytes = Vec::new();
            temp.take(1 << 20).read_to_end(&mut bytes).map_err(failed)?;
            let text = String::from_utf8_lossy(&bytes).into_owned();
            if !status.success() {
                return Err(failed(format!("{status} · {text}")));
            }
            return Ok(text);
        }
        if start.elapsed() > Duration::from_secs(5) {
            return Err(failed(format!(
                "{} timed out",
                command.get_program().to_string_lossy()
            )));
        }
        thread::sleep(Duration::from_millis(30));
    }
}

pub(super) fn launch(
    root: &Path,
    device: EmulatorInstance,
    tools: ToolchainSettings,
    cold: bool,
    state: Arc<Mutex<EmulatorInventory>>,
) -> CoreResult<Job> {
    let hdc = crate::hdc::resolve_hdc(&tools)?;
    let provider: Box<dyn EmulatorProvider> = match device.spec.provider {
        EmulatorBackend::OhosQemu => Box::new(Qemu {
            directory: root.join("devices").join(&device.id).join("data"),
            headless: std::env::var_os("OPEN_DEVECO_QEMU_HEADLESS").is_some(),
        }),
        EmulatorBackend::LocalDevEco => Box::new(DevEco::locate(&tools)?),
    };
    let reserved = lock(&state)
        .instances
        .iter()
        .filter_map(|i| i.hdc_port)
        .collect::<Vec<_>>();
    let socket = (10000..=16555)
        .filter(|p| !reserved.contains(p))
        .find_map(|port| TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, port)).ok())
        .ok_or_else(|| failed("No free emulator HDC port"))?;
    let port = socket.local_addr().map_err(failed)?.port();
    let (mut command, store) = provider.start(&device, port, cold)?;
    let listener = if device.spec.provider == EmulatorBackend::OhosQemu {
        Some(qmp::listen(&mut command)?)
    } else {
        None
    };
    let devtool = if device.spec.provider == EmulatorBackend::LocalDevEco {
        Some(PathBuf::from(command.get_program()))
    } else {
        None
    };
    let stop = provider.stop(&device);
    drop(socket);
    let mut job = supervise(root, &device.id, port, hdc.clone(), command, stop, state)?;
    let monitor = listener
        .map(|l| qmp::Monitor::accept(l, || job.finished()))
        .transpose()?;
    job.controls = Some(controls::Session::new(
        hdc,
        port,
        devtool,
        monitor,
        store,
        job.stop.clone(),
    ));
    Ok(job)
}

// QEMU release tags identify builds, not API levels. Prefer the running guest.
fn read_guest_api(hdc: &Path, target: &str, id: &str, state: &Mutex<EmulatorInventory>) {
    let value = output(Command::new(hdc).args([
        "-t",
        target,
        "shell",
        "param",
        "get",
        "const.ohos.apiversion",
    ]));
    let api = match value.and_then(|s| s.trim().parse::<u32>().map_err(failed)) {
        Ok(v) => v,
        Err(e) => {
            log::warn!("Reading emulator API from {target}: {e}");
            return;
        }
    };
    let mut inventory = lock(state);
    if let Some(d) = inventory.instances.iter_mut().find(|d| d.id == id) {
        d.spec.api_version = Some(api);
        let path = d.spec.image.clone();
        if let Some(img) = inventory
            .images
            .iter_mut()
            .find(|img| img.installed.as_ref() == Some(&path))
        {
            img.api_version = Some(api);
        }
    }
}

pub(super) fn connect_hdc(hdc: &Path, target: &str) -> CoreResult<()> {
    let message = output(Command::new(hdc).args(["tconn", target]))?;
    let devices = output(Command::new(hdc).args(["list", "targets", "-v"]))?;
    if crate::hdc::parse_list_targets(&devices)
        .iter()
        .any(|d| d.id == target && d.state == open_deveco_core::DeviceState::Online)
    {
        Ok(())
    } else {
        Err(failed(format!("HDC {target} offline · {}", message.trim())))
    }
}

pub(super) fn supervise(
    root: &Path,
    id: &str,
    port: u16,
    hdc: PathBuf,
    mut command: Command,
    mut stop_command: Option<Command>,
    state: Arc<Mutex<EmulatorInventory>>,
) -> CoreResult<Job> {
    fs::create_dir_all(root.join("logs")).map_err(failed)?;
    let mut file = fs::File::create(root.join("logs").join(format!("{id}.log"))).map_err(failed)?;
    writeln!(file, "{command:?}").map_err(failed)?;
    let mut child = OwnedChild(
        command
            .stdin(Stdio::null())
            .stdout(file.try_clone().map_err(failed)?)
            .stderr(file.try_clone().map_err(failed)?)
            .spawn()
            .map_err(failed)?,
    );
    let stop = Arc::new(AtomicBool::new(false));
    let cancel = stop.clone();
    let id = id.to_owned();
    let update_state = state.clone();
    let update_id = id.clone();
    let update = move |status, detail: String, pid| {
        if let Some(d) = lock(&update_state)
            .instances
            .iter_mut()
            .find(|d| d.id == update_id)
        {
            d.status = status;
            d.pid = pid;
            d.hdc_port = pid.map(|_| port);
            d.detail = detail;
        }
    };
    let pid = Some(child.0.id());
    update(EmulatorStatus::Starting, String::new(), pid);
    let handle = thread::Builder::new()
        .name("emulator-monitor".into())
        .spawn(move || {
            let addr = SocketAddr::from(([127, 0, 0, 1], port));
            let target = addr.to_string();
            let mut connected = false;
            let start = Instant::now();
            let mut next = start;
            let mut diagnostic = String::new();
            let result = (|| -> CoreResult<()> {
                loop {
                    if let Some(status) = child.0.try_wait().map_err(failed)? {
                        return if status.success() && (connected || cancel.load(Ordering::Acquire))
                        {
                            Ok(())
                        } else {
                            Err(failed(format!("Emulator exited ({status}) · {diagnostic}")))
                        };
                    }
                    if cancel.load(Ordering::Acquire) {
                        update(EmulatorStatus::Stopping, String::new(), pid);
                        if let Some(command) = stop_command.as_mut() {
                            output(command)?;
                        }
                        return Ok(());
                    }
                    if !connected && Instant::now() >= next {
                        if start.elapsed() > Duration::from_secs(180) {
                            return Err(failed(format!("HDC {target} timed out · {diagnostic}")));
                        }
                        if TcpStream::connect_timeout(&addr, Duration::from_millis(200)).is_ok() {
                            let result = connect_hdc(&hdc, &target);
                            match result {
                                Ok(()) => {
                                    connected = true;
                                    read_guest_api(&hdc, &target, &id, &state);
                                    update(EmulatorStatus::Running, target.clone(), pid);
                                }
                                Err(e) => diagnostic = e.to_string(),
                            }
                        }
                        next = Instant::now() + Duration::from_secs(2);
                    }
                    thread::sleep(Duration::from_millis(100));
                }
            })();
            cancel.store(true, Ordering::Release);
            if connected
                && let Err(e) = output(Command::new(&hdc).args(["tconn", &target, "-remove"]))
            {
                log::warn!("Disconnecting {target}: {e}");
            }
            drop(child);
            match result {
                Ok(()) => update(EmulatorStatus::Stopped, String::new(), None),
                Err(e) => {
                    log::error!("Emulator {target}: {e}");
                    update(EmulatorStatus::Error, e.to_string(), None);
                }
            }
        })
        .map_err(failed)?;
    Ok(Job {
        stop,
        controls: None,
        thread: Some(handle),
    })
}
