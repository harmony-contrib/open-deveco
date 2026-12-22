use super::*;
use serde_json::{Value, to_value};
use std::sync::atomic::AtomicU64;

#[derive(Default)]
pub(crate) struct Jobs {
    serial: AtomicU64,
    active: Mutex<Option<(u64, Arc<Job>)>>,
}
#[derive(Default)]
struct Job {
    cancel: AtomicBool,
    events: Mutex<Vec<TestEvent>>,
}

impl Job {
    fn emit(&self, event: TestEvent) {
        let mut queue = self.events.lock().unwrap_or_else(|e| e.into_inner());
        if queue.len() >= 10_000 {
            self.cancel.store(true, Ordering::Release);
        } else {
            queue.push(event);
        }
    }
}

impl Jobs {
    fn reserve(&self) -> CoreResult<u64> {
        let mut slot = self.active.lock().unwrap_or_else(|e| e.into_inner());
        if slot.is_some() {
            return Err(failed("A test or native build is already active"));
        }
        let id = self.serial.fetch_add(1, Ordering::Relaxed);
        *slot = Some((id, Arc::new(Job::default())));
        Ok(id)
    }
    fn get(&self, id: u64) -> CoreResult<Arc<Job>> {
        self.active
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .filter(|(current, _)| *current == id)
            .map(|(_, job)| job.clone())
            .ok_or_else(|| invalid("Unknown test or native build job"))
    }
    pub(crate) fn cancel_all(&self) {
        if let Some((_, job)) = self.active.lock().unwrap_or_else(|e| e.into_inner()).take() {
            job.cancel.store(true, Ordering::Release);
        }
    }
}
fn native(node: &Node, language: LanguageId) -> CoreResult<&dyn LanguageToolchainService> {
    match language {
        LanguageId::Rust => Ok(node.services.rs.as_ref()),
        LanguageId::Cangjie => Ok(node.services.cj.as_ref()),
        LanguageId::Cpp => Ok(node.services.cpp.as_ref()),
        _ => Err(invalid("Expected C++, Rust or Cangjie")),
    }
}

fn files(node: &Node, paths: &mut [PathBuf]) -> CoreResult<()> {
    for path in paths {
        *path = relative(&node.root, &node.root.join(&*path))?.into();
    }
    Ok(())
}

pub(crate) fn handle(node: &Node, args: Value) -> CoreResult<Value> {
    let profiler = &node.services.profiler;
    let tests = &node.services.tests;
    let jobs = &node.jobs;
    let response = match serde_json::from_value(args).map_err(invalid)? {
        Request::Reserve => to_value(jobs.reserve()?),
        Request::Events(id, cancel) => {
            let job = jobs.get(id)?;
            if cancel {
                job.cancel.store(true, Ordering::Release);
            }
            let mut events = job.events.lock().unwrap_or_else(|e| e.into_inner());
            to_value(std::mem::take(&mut *events))
        }
        Request::Release(id) => {
            jobs.get(id)?;
            jobs.cancel_all();
            Ok(Value::Null)
        }
        Request::Discover => {
            to_value(tests.discover(&node.services.project.detect_project(&node.root)?)?)
        }
        Request::Test(id, r) => {
            let job = jobs.get(id)?;
            let req = TestRunRequest {
                project: node.services.project.detect_project(&node.root)?,
                toolchain: node.toolchain(),
                options: r.options,
                product: r.product,
                device_id: r.device_id,
                group: r.group,
                targets: r.targets,
                coverage: r.coverage,
                debug: None,
            };
            to_value(tests.run(&req, &job.cancel, &mut |event| job.emit(event))?)
        }
        Request::Detect(language, path) => {
            let mut report = native(node, language)?
                .detect_toolchain(Some(&node.resolve(&path)?), &node.toolchain());
            files(node, &mut report.project_files)?;
            to_value(report)
        }
        Request::Preview(language, path) => to_value(
            native(node, language)?
                .build_command_preview(&node.resolve(&path)?, &node.toolchain())?,
        ),
        Request::Bindings(language, path) => {
            let mut paths = native(node, language)?.detect_bindings(&node.resolve(&path)?)?;
            files(node, &mut paths)?;
            to_value(paths)
        }
        Request::Native(id, language, path, action) => {
            let job = jobs.get(id)?;
            let mut report = native(node, language)?.run(
                action,
                &mut LanguageBuildRequest {
                    root: &node.resolve(&path)?,
                    toolchain: &node.toolchain(),
                    cancel: &job.cancel,
                    output: &mut |line| job.emit(TestEvent::Output(line)),
                },
            )?;
            files(node, &mut report.artifacts)?;
            for d in &mut report.diagnostics {
                d.file = relative(&node.root, &node.root.join(&d.file))
                    .unwrap_or_default()
                    .into();
            }
            to_value(report)
        }
        Request::Profile(device, kind) => {
            profiler.start_capture(&device, kind)?;
            Ok(Value::Null)
        }
        Request::Target(target) => {
            profiler.start_target(target)?;
            Ok(Value::Null)
        }
        Request::Stop(device) => {
            profiler.stop_capture(&device)?;
            to_value(profiler.latest_report())
        }
        Request::CancelCapture => {
            profiler.cancel_capture();
            Ok(Value::Null)
        }
        Request::Live => to_value((profiler.live_timeline(), profiler.live_energy())),
        Request::Parse(text) => to_value(profiler.parse_cpuprofile(&text)?),
    };
    response.map_err(failed)
}
