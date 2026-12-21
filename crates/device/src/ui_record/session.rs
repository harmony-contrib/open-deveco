//! One foreground shell owns the recorder process, its fixed output file,
//! its private control directory and the bounded disconnect watchdog.
use super::*;
const SCRIPT: &str = include_str!("capture.sh");
const CLEANUP: &str = "Could not confirm UI recorder cleanup. Check /data/local/tmp/record.csv on the selected device";
const EXISTING: &str =
    "The device already contains /data/local/tmp/record.csv. Save it and move it before recording";
const PROBE: Duration = Duration::from_secs(3);
const READY: Duration = Duration::from_secs(15);

fn monitor(key: &str, stop: bool) -> String {
    let command = if stop {
        r#"(set -C; : > "$d/stop") 2>/dev/null && echo ODE_SENT"#
    } else {
        r#"if [ ! -f "$d/ping" ]; then (set -C; : > "$d/ping") 2>/dev/null || exit 1; fi
if grep -Fq 'Started Recording Successfully' "$d/log" 2>/dev/null; then echo ODE_READY; else echo ODE_WAIT; fi"#
    };
    format!(
        "d=/data/local/tmp/ode-record-{key}\nif [ -d \"$d\" ] && [ ! -L \"$d\" ]; then\n{command}\nelse echo ODE_WAIT; fi"
    )
}

fn payload(out: &str) -> CoreResult<String> {
    let lines = out.trim().replace("\r\n", "\n");
    if lines == "ODE_PREEXISTING" {
        return Err(invalid(EXISTING));
    }
    if lines == "ODE_UNAVAILABLE" {
        return Err(failed("Cannot reserve the UI recorder output file"));
    }
    let status = lines
        .strip_suffix("\nODE_CLEAN")
        .ok_or_else(|| failed(CLEANUP))?;
    match status {
        "ODE_PREEXISTING" => Err(invalid(EXISTING)),
        "ODE_UNAVAILABLE" => Err(failed("Cannot reserve the UI recorder output file")),
        "ODE_TIMEOUT" => Err(failed("UI recorder timed out or lost its connection")),
        "ODE_LIMIT" => Err(failed("UI recording exceeds 1 MiB")),
        "ODE_RECORDER_EXIT" => Err(failed(
            "uitest uiRecord is unavailable or stopped unexpectedly",
        )),
        _ => {
            let data = status
                .strip_prefix("ODE_DATA\n")
                .and_then(|s| s.strip_suffix("ODE_END"))
                .ok_or_else(|| failed("Cannot read this UI recording"))?;
            if !data.is_empty() && !data.ends_with('\n') {
                return Err(failed("Incomplete UI recording"));
            }
            Ok(data.to_owned())
        }
    }
}

pub(super) fn record(
    device: &Device<'_>,
    target: &Target,
    stop: &AtomicBool,
    cancel: &AtomicBool,
    started: &mut dyn FnMut(),
) -> CoreResult<String> {
    let now = Instant::now();
    let key = uuid::Uuid::new_v4().simple().to_string();
    let script = SCRIPT.replace("\r\n", "\n").replace("@SESSION@", &key);
    let abort = AtomicBool::new(false);
    thread::scope(|pool| {
        let active = pool.spawn(|| device.shell(&[&script], Duration::from_secs(330), &abort));
        let mut ready = false;
        let mut result = Ok(());
        let mut next = now;
        while !active.is_finished() {
            if let Err(err) = check(cancel, now) {
                result = Err(err);
                break;
            }
            if stop.load(Ordering::Acquire) {
                break;
            }
            if !ready && now.elapsed() > READY {
                result = Err(failed("UI recorder did not become ready"));
                break;
            }
            if Instant::now() >= next {
                let state = device.shell(&[&monitor(&key, false)], PROBE, cancel);
                match state.as_deref().map(str::trim) {
                    Ok("ODE_READY") => {
                        if !device
                            .target(cancel)
                            .is_ok_and(|current| current == *target)
                        {
                            result = Err(failed(
                                "Cannot verify the same foreground app and display while recording",
                            ));
                            break;
                        }
                        if !ready
                            && !cancel.load(Ordering::Acquire)
                            && !stop.load(Ordering::Acquire)
                        {
                            ready = true;
                            started();
                        }
                    }
                    Ok("ODE_WAIT") if !ready => {}
                    _ => {
                        result = Err(failed("Lost contact with UI recorder"));
                        break;
                    }
                }
                next = Instant::now()
                    + if ready {
                        Duration::from_secs(3)
                    } else {
                        Duration::from_millis(150)
                    };
            }
            thread::sleep(Duration::from_millis(40));
        }
        // Never cancel the owning HDC first. Give the remote script a chance
        // to stop exactly its own process and verify file cleanup.
        let deadline = Instant::now() + Duration::from_secs(22);
        let mut sent = false;
        while !active.is_finished() && Instant::now() < deadline {
            if !sent {
                let ack = device.shell(&[&monitor(&key, true)], PROBE, &abort);
                match ack.as_deref().map(str::trim) {
                    Ok("ODE_SENT") => sent = true,
                    Ok("ODE_WAIT") => {}
                    _ => {
                        result = Err(failed("Cannot signal UI recorder"));
                        sent = true;
                    }
                }
            }
            thread::sleep(Duration::from_millis(50));
        }
        if !active.is_finished() {
            abort.store(true, Ordering::Release);
        }
        let raw = active
            .join()
            .map_err(|_| failed(CLEANUP))?
            .map_err(|_| failed(CLEANUP))?;
        // A failed cleanup is always visible, including after cancellation.
        let data = payload(&raw)?;
        check(cancel, now)?;
        result?;
        if !ready || !stop.load(Ordering::Acquire) {
            return Err(failed(
                "UI recorder stopped before a recording was completed",
            ));
        }
        Ok(data)
    })
}
