//! Keep every asynchronous completion bound to its originating tab, device
//! and generation. A late result can never target whichever tab is visible.
use super::*;
type Stream = Box<dyn HiLogSession>;

fn target_error() {
    set_status_custom(nsh_core::t!("status.no_hdc_device"));
}

pub(in crate::store) fn source() -> Option<String> {
    peek(|h| {
        h.tabs
            .iter()
            .find(|t| t.running && t.stream.is_none() && !t.busy)
            .and_then(|t| t.device.clone())
    })
}
pub(in crate::store) fn drain(device: &dyn open_deveco_core::DeviceService) -> Vec<HiLogEntry> {
    if source().is_none()
        || peek(|h| {
            h.tabs
                .iter()
                .any(|t| t.running && t.stream.is_none() && t.paused)
        })
    {
        Vec::new()
    } else {
        device.drain_hilog()
    }
}
pub(in crate::store) fn append(entries: Vec<HiLogEntry>) {
    if entries.is_empty() {
        return;
    }
    update(|h| {
        if let Some(t) = h
            .tabs
            .iter_mut()
            .find(|t| t.running && t.stream.is_none() && !t.busy)
        {
            t.rows.push(
                entries.into_iter().map(Into::into),
                t.options.capacity,
                &t.filters,
            );
        }
    });
}
pub(in crate::store) fn poll_streams() {
    let updates = peek(|h| {
        h.tabs
            .iter()
            .filter(|t| !t.paused)
            .filter_map(|t| {
                let rows = t.stream.as_ref()?.drain();
                if rows.as_ref().is_ok_and(Vec::is_empty) {
                    None
                } else {
                    Some((t.id, t.generation, rows))
                }
            })
            .collect::<Vec<_>>()
    });
    if updates.is_empty() {
        return;
    }
    update(|h| {
        for (id, generation, rows) in updates {
            let Some(t) = h.find(id, generation) else {
                continue;
            };
            match rows {
                Ok(batch) => t.rows.push(batch, t.options.capacity, &t.filters),
                Err(e) => {
                    if let Some(stream) = t.stream.take() {
                        std::thread::spawn(move || drop(stream));
                    }
                    t.running = false;
                    t.error = Some(e.to_string());
                }
            }
        }
    });
}

pub(in crate::store) fn reset_workspace() {
    let stopping = peek(|h| h.tabs.iter().any(|t| t.running && t.stream.is_none()));
    update(|h| {
        h.tabs.clear();
        h.add(HiLogOptions::default());
    });
    if stopping && let Err(e) = app_services().device.stop_hilog() {
        log::warn!("HiLog: {e}");
    }
}

// Run/Debug gets a device-specific tab. Never clear a manual capture, and
// never steal focus from Run/Debug while its background collection starts.
pub(in crate::store) fn started(device: &str, current: bool) {
    let dedicated = app_services().device.supports_hilog_sessions();
    let process = if current {
        Process::Current(active_bundle())
    } else {
        Process::All
    };
    let options = defaults();
    update(|h| {
        let existing = h.tabs.iter().position(|t| {
            (!dedicated && t.running && t.stream.is_none())
                || (t.auto && t.device.as_deref() == Some(device))
        });
        if let Some(i) = existing {
            h.active = i;
        } else if h.current().busy
            || h.current().filters.process != Process::All
            || h.current().filters.criteria != Filters::default().criteria
            || h.current().options != options
            || h.current().device.is_some()
            || !h.current().rows.empty()
            || h.current().archive.is_some()
        {
            h.add(options);
        }
        let tab = h.current_mut();
        tab.release();
        tab.select_device(device);
        tab.options = options;
        tab.rows = Rows::default();
        tab.filters = Filters::default();
        tab.filters.process = process;
        tab.auto = true;
        tab.running = !dedicated;
    });
    if dedicated {
        start(device.to_owned(), options, true);
    }
}

pub(in crate::store) fn set_running(run: bool) {
    if with(|t| t.busy || t.archive.is_some()) {
        return;
    }
    if !run {
        if with(|t| t.stream.is_some()) {
            change(Tab::release);
            return;
        }
        if !hilog_running() {
            return;
        }
        let key = with(|t| (t.id, t.generation));
        change(|t| t.busy = true);
        let service = app_services().device;
        background_task(
            move |_| service.stop_hilog().map_err(|e| e.to_string()),
            move |result| {
                update(|h| {
                    if let Some(t) = h.find(key.0, key.1) {
                        t.busy = false;
                        match result {
                            Ok(()) => t.release(),
                            Err(e) => t.error = Some(e),
                        }
                    }
                });
            },
        );
        return;
    }
    let Some(device) = hilog_device() else {
        target_error();
        return;
    };
    start(device, options(), false);
}

pub(crate) fn options() -> HiLogOptions {
    if with(|t| t.device.is_none() && t.options == HiLogOptions::default()) {
        defaults()
    } else {
        with(|t| t.options)
    }
}

fn start(device: String, options: HiLogOptions, auto: bool) {
    let service = app_services().device;
    let dedicated = service.supports_hilog_sessions();
    if !dedicated
        && (source().is_some()
            || peek(|h| h.tabs.iter().any(|t| t.busy))
            || options.kind.is_some()
            || options.level.is_some()
            || options.domain.is_some())
    {
        change(|t| t.error = Some(nsh_core::t!("hilog_sessions.unsupported")));
        return;
    }
    change(|t| {
        t.select_device(&device);
        t.busy = true;
        t.resolving = false;
        t.error = None;
        t.generation = t.generation.wrapping_add(1);
    });
    let (id, generation) = with(|t| (t.id, t.generation));
    let tc = current_toolchain();
    background_task(
        move |_| {
            service.configure_toolchain(&tc);
            if dedicated {
                service.open_hilog(&device, options).map(Some)
            } else {
                service.start_hilog(&device, None).map(|_| None)
            }
            .map_err(|e| e.to_string())
        },
        move |result| finish_start(id, generation, auto, options, result),
    );
}
fn finish_start(
    id: u64,
    generation: u64,
    auto: bool,
    options: HiLogOptions,
    result: Result<Option<Stream>, String>,
) {
    let mut refresh = false;
    update(|h| {
        let selected = h.current().id == id;
        let Some(t) = h.find(id, generation) else {
            return;
        };
        t.busy = false;
        match result {
            Err(e) => {
                t.error = Some(e);
            }
            Ok(stream) => {
                if let Some(old) = std::mem::replace(&mut t.stream, stream) {
                    std::thread::spawn(move || drop(old));
                }
                if options != t.options {
                    t.rows.clear();
                }
                t.options = options;
                t.running = true;
                t.auto = auto;
                t.paused = false;
                refresh = selected && t.filters.process != Process::All;
            }
        }
    });
    if refresh {
        refresh_processes();
    }
}

pub(crate) fn configure(options: HiLogOptions) {
    if with(|t| t.busy || t.archive.is_some())
        || !(MIN_CAPACITY..=MAX_CAPACITY).contains(&options.capacity)
    {
        return;
    }
    if options.capacity != defaults().capacity {
        quick_preference(|p| p.hilog.capacity = options.capacity);
    }
    let previous = with(|t| t.options);
    if options == previous {
        return;
    }
    if hilog_running()
        && (previous.kind != options.kind
            || previous.level != options.level
            || previous.domain != options.domain)
    {
        if let Some(id) = hilog_device() {
            start(id, options, false);
        } else {
            target_error();
        }
    } else {
        change(|t| {
            t.options = options;
            t.rows.trim(options.capacity);
        });
    }
}

pub(crate) fn poll() {
    if with(|t| t.archive.is_some() || !t.running || t.busy || t.error.is_some()) {
        return;
    }
    if with(|t| matches!(t.filters.process, Process::Current(_))) {
        let bundle = active_bundle();
        if with(|t| !matches!(&t.filters.process,Process::Current(s) if *s==bundle)) {
            edit(|f| f.process = Process::Current(bundle));
        }
    }
    if with(|t| t.filters.parsed.package_mine && t.filters.mine != active_bundle()) {
        edit(|f| f.mine = active_bundle());
    }
    if with(|t| t.filters.process != Process::All || t.filters.parsed.package_mine) {
        refresh_processes();
    }
}
pub(crate) fn refresh_processes() {
    if with(|t| t.busy || t.resolving || t.archive.is_some()) {
        return;
    }
    let Some(device) = hilog_device() else {
        return;
    };
    if crate::companion::needs_node() {
        return;
    }
    change(|t| {
        t.select_device(&device);
        t.resolving = true;
    });
    let (id, generation) = with(|t| (t.id, t.generation));
    let service = app_services().device;
    let tc = current_toolchain();
    background_task(
        move |_| {
            service.configure_toolchain(&tc);
            service
                .list_hilog_processes(&device)
                .map_err(|e| e.to_string())
        },
        move |result| {
            update(|h| {
                let Some(t) = h.find(id, generation) else {
                    return;
                };
                t.resolving = false;
                match result {
                    Ok(rows) => {
                        t.rows.processes(rows, &t.filters);
                        t.error = None;
                    }
                    Err(e) => t.error = Some(e),
                }
            });
        },
    );
}

fn start_job(device: &str) -> Option<(u64, u64)> {
    if with(|t| t.busy || t.archive.is_some())
        || hilog_device().as_deref() != Some(device)
        || crate::companion::needs_node()
    {
        return None;
    }
    change(|t| {
        t.select_device(device);
        t.generation = t.generation.wrapping_add(1);
        t.resolving = false;
        t.error = None;
        t.busy = true;
    });
    Some(with(|t| (t.id, t.generation)))
}
pub(crate) fn clear_device(tab: u64, device: String) {
    if selected() != tab {
        return;
    }
    let Some((id, generation)) = start_job(&device) else {
        return;
    };
    let service = app_services().device;
    let tc = current_toolchain();
    background_task(
        move |_| {
            service.configure_toolchain(&tc);
            service
                .clear_device_hilog(&device)
                .map_err(|e| e.to_string())
        },
        move |result| {
            update(|h| {
                if let Some(t) = h.find(id, generation) {
                    t.busy = false;
                    match result {
                        Ok(()) => t.rows.clear(),
                        Err(e) => t.error = Some(e),
                    }
                }
            })
        },
    );
}
pub(crate) fn list_archives() {
    let Some(device) = hilog_device() else {
        return;
    };
    let Some((id, generation)) = start_job(&device) else {
        return;
    };
    change(|t| t.archives.clear());
    let service = app_services().device;
    let tc = current_toolchain();
    background_task(
        move |_| {
            service.configure_toolchain(&tc);
            service.hilog_archives(&device).map_err(|e| e.to_string())
        },
        move |result| {
            update(|h| {
                if let Some(t) = h.find(id, generation) {
                    t.busy = false;
                    match result {
                        Ok(files) => t.archives = files,
                        Err(e) => t.error = Some(e),
                    }
                }
            })
        },
    );
}

pub(crate) fn cancel_archive() {
    change(|t| {
        if let Some(flag) = t.transfer.take() {
            flag.store(true, Ordering::Release);
            t.busy = false;
            t.generation = t.generation.wrapping_add(1);
        }
    });
}
pub(crate) fn open_archive(file: DeviceFileEntry) {
    let Some(device) = hilog_device() else {
        return;
    };
    if !with(|t| t.archives.contains(&file)) {
        return;
    }
    let Some((id, generation)) = start_job(&device) else {
        return;
    };
    let stop = Arc::new(AtomicBool::new(false));
    change(|t| t.transfer = Some(stop.clone()));
    let service = app_services().device;
    let tc = current_toolchain();
    let capacity = with(|t| t.options.capacity);
    let name = file.name.clone();
    let origin = device.clone();
    background_task(
        move |_| {
            service.configure_toolchain(&tc);
            service
                .read_hilog_archive(&device, &file, capacity, &stop)
                .map_err(|e| e.to_string())
        },
        move |result| {
            update(|h| {
                let active = h.current().id;
                let Some(t) = h.find(id, generation) else {
                    return;
                };
                t.busy = false;
                t.transfer = None;
                match result {
                    Err(e) => t.error = Some(e),
                    Ok(rows) => {
                        let tab = h.add(HiLogOptions {
                            capacity,
                            ..Default::default()
                        });
                        tab.archive = Some(name);
                        tab.device = Some(origin);
                        tab.rows.push(rows, capacity, &tab.filters);
                        if active != id {
                            h.active = h
                                .tabs
                                .iter()
                                .position(|t| t.id == active)
                                .unwrap_or_default();
                        }
                    }
                }
            })
        },
    );
}
