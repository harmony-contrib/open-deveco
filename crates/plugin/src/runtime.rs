//! Wasm component execution. Stores are disposable by default. Opt-in cached
//! instances belong to a single generation and never retain a host capability.
use crate::host_api::HostContext;

use std::sync::{
    Arc, Condvar, Mutex, MutexGuard, TryLockError,
    atomic::{AtomicBool, AtomicUsize, Ordering},
    mpsc::{SyncSender, TrySendError, sync_channel},
};
use std::thread;
use std::time::{Duration, Instant};

use wasmtime::component::{
    Component, Instance, InstancePre, Linker, WasmStr, types::ComponentItem,
};
use wasmtime::{
    Config, Engine, Store, StoreContextMut, StoreLimits, StoreLimitsBuilder, UpdateDeadline,
};

// Matches plugin-sdk/wit/extension.wit. Hosts do not depend on the guest SDK.
const ENTRY: &str = "invoke-v1";
const HOST_CALL: &str = "host-call-v1";
// Lift owned strings before the component's canonical post-return hook frees
// the guest buffers. In particular, a cached instance may immediately reuse them.
type Reply = (Result<String, String>,);

const MAX_BYTES: usize = 4 << 20;
const MEMORY: usize = 64 << 20;
const FUEL: u64 = 100_000_000;
const TIMEOUT: Duration = Duration::from_secs(2);
// Background commands run on a separate cancellable channel. Quick UI calls
// keep the two-second budget and never wait behind background work.
const TASK_TIMEOUT: Duration = Duration::from_secs(30);
const TASK_FUEL: u64 = 5_000_000_000;
const TASK_CONCURRENCY: usize = 4;

/// One clock per engine. Sleep indefinitely while there are no calls. The
/// last sender disappearing shuts it down, even if the runtime is dropped
/// before its last compiled component.
#[derive(Clone)]
pub(crate) struct Clock {
    active: Arc<AtomicUsize>,
    wake: SyncSender<()>,
}

impl Clock {
    fn new(engine: Engine) -> Result<Self, String> {
        let (wake, idle) = sync_channel(1);
        let active = Arc::new(AtomicUsize::new(0));
        let count = active.clone();
        thread::Builder::new()
            .name("plugin-clock".into())
            .spawn(move || {
                while idle.recv().is_ok() {
                    while count.load(Ordering::Acquire) != 0 {
                        thread::sleep(Duration::from_millis(25));
                        engine.increment_epoch();
                    }
                }
            })
            .map_err(|error| error.to_string())?;
        Ok(Self { active, wake })
    }

    pub(crate) fn start(&self) -> Result<Running<'_>, String> {
        let was_idle = self.active.fetch_add(1, Ordering::AcqRel) == 0;
        let guard = Running(self.active.as_ref());
        // A full queue already contains a notification for the shared clock.
        if was_idle && let Err(TrySendError::Disconnected(())) = self.wake.try_send(()) {
            return Err("Plugin clock stopped".into());
        }
        Ok(guard)
    }
}

pub(crate) struct Running<'a>(&'a AtomicUsize);

impl Drop for Running<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

pub(crate) struct Runtime {
    engine: Engine,
    clock: Clock,
}

impl Runtime {
    pub(crate) fn new() -> Result<Self, String> {
        let mut config = Config::new();
        config
            .wasm_component_model(true)
            .consume_fuel(true)
            .epoch_interruption(true)
            .memory_reservation(MEMORY as u64)
            .wasm_memory64(false);
        let engine = Engine::new(&config).map_err(|e| e.to_string())?;
        let clock = Clock::new(engine.clone())?;
        Ok(Self { engine, clock })
    }

    pub(crate) fn compile(&self, bytes: &[u8]) -> Result<Compiled, String> {
        // Always validate and compile the portable component. Deserializing a
        // native cache supplied by a plugin would skip this trust boundary.
        let component =
            Component::from_binary(&self.engine, bytes).map_err(|e| format!("{e:#}"))?;
        let ty = component.component_type();
        for (name, import) in ty.imports(&self.engine) {
            if name == HOST_CALL && matches!(import.ty, ComponentItem::ComponentFunc(_)) {
                continue;
            }
            // Rust's wasm32-wasip2 adapter declares interfaces even for guests
            // that never call WASI. No real WASI functions or handles are linked.
            if !matches!(import.ty, ComponentItem::ComponentInstance(_))
                || !name.starts_with("wasi:")
                || !name.contains("@0.2.")
            {
                return Err(format!("Unsupported plugin import: {name}"));
            }
        }
        let Some(ComponentItem::ComponentFunc(entry)) =
            ty.get_export(&self.engine, ENTRY).map(|item| item.ty)
        else {
            return Err(format!("Component must export {ENTRY}"));
        };
        let mut linker = Linker::new(&self.engine);
        linker
            .root()
            .func_wrap(HOST_CALL, host_call)
            .map_err(|e| format!("{e:#}"))?;
        linker
            .define_unknown_imports_as_traps(&component)
            .map_err(|e| format!("{e:#}"))?;
        let pre = linker
            .instantiate_pre(&component)
            .map_err(|e| format!("{e:#}"))?;
        entry
            .typecheck::<(&str,), Reply>(&pre.instance_type())
            .map_err(|e| format!("Invalid {ENTRY} signature: {e:#}"))?;
        Ok(Compiled::Native(Box::new(NativeCompiled {
            pre,
            clock: self.clock.clone(),
            cached: Mutex::new(None),
            cancelled: Arc::new(AtomicBool::new(false)),
            gate: Gate::default(),
        })))
    }

    pub(crate) fn compile_zed(
        &self,
        plugin_dir: &std::path::Path,
        extension_id: &str,
        bytes: &[u8],
        callbacks: crate::zed_runtime::ZedHostCallbacks,
    ) -> Result<Arc<crate::zed_runtime::ZedExtensionInstance>, String> {
        Ok(Arc::new(crate::zed_runtime::ZedExtensionInstance::compile(
            self.engine.clone(),
            self.clock.clone(),
            plugin_dir,
            extension_id,
            bytes,
            callbacks,
        )?))
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum RuntimeFailure {
    Timeout,
    Trap,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Quick,
    Background,
}

impl Mode {
    fn timeout(self) -> Duration {
        match self {
            Self::Quick => TIMEOUT,
            Self::Background => TASK_TIMEOUT,
        }
    }

    fn fuel(self) -> u64 {
        match self {
            Self::Quick => FUEL,
            Self::Background => TASK_FUEL,
        }
    }
}

/// Per-invocation deadline shared with the epoch callback. A plugin that
/// reports progress promotes its quick invocation to the background budget.
#[derive(Clone)]
struct Deadline(Arc<Mutex<Instant>>);

impl Deadline {
    fn new(at: Instant) -> Self {
        Self(Arc::new(Mutex::new(at)))
    }

    fn get(&self) -> Instant {
        *self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn set(&self, at: Instant) {
        *self.0.lock().unwrap_or_else(|e| e.into_inner()) = at;
    }
}

/// Bounded admission for background executions of one component.
#[derive(Default)]
struct Gate {
    active: Mutex<usize>,
    ready: Condvar,
}

struct GatePermit<'a>(&'a Gate);

impl Drop for GatePermit<'_> {
    fn drop(&mut self) {
        let mut active = self.0.active.lock().unwrap_or_else(|e| e.into_inner());
        *active = active.saturating_sub(1);
        self.0.ready.notify_one();
    }
}

impl Gate {
    fn enter<'a>(
        &'a self,
        limit: usize,
        cancel: &AtomicBool,
        generation_cancel: &AtomicBool,
        deadline: Instant,
    ) -> Result<GatePermit<'a>, String> {
        let mut active = self.active.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            if generation_cancel.load(Ordering::Acquire) {
                return Err("Plugin cancelled".into());
            }
            if cancel.load(Ordering::Acquire) {
                return Err("Plugin task cancelled".into());
            }
            if *active < limit {
                *active += 1;
                return Ok(GatePermit(self));
            }
            let remaining = deadline
                .checked_duration_since(Instant::now())
                .ok_or("Plugin task timed out")?;
            if remaining.is_zero() {
                return Err("Plugin task timed out".into());
            }
            let (guard, _) = self
                .ready
                .wait_timeout(active, remaining.min(Duration::from_millis(25)))
                .unwrap_or_else(|e| e.into_inner());
            active = guard;
        }
    }
}

pub(crate) enum Compiled {
    Native(Box<NativeCompiled>),
    Zed(Arc<crate::zed_runtime::ZedExtensionInstance>),
}

pub(crate) struct NativeCompiled {
    pre: InstancePre<State>,
    cached: Mutex<Option<Session>>,
    clock: Clock,
    cancelled: Arc<AtomicBool>,
    gate: Gate,
}

impl Compiled {
    /// Revoke this generation on disable or hot reload. Sibling components
    /// share the engine but have independent deadlines and cancellation flags.
    pub(crate) fn cancel(&self) {
        match self {
            Self::Native(native) => native.cancel(),
            Self::Zed(zed) => zed.cancel(),
        }
    }

    pub(crate) fn zed(&self) -> Result<&Arc<crate::zed_runtime::ZedExtensionInstance>, String> {
        match self {
            Self::Zed(zed) => Ok(zed),
            Self::Native(_) => Err("Native Open-DevEco plugin does not use Zed ABI".into()),
        }
    }

    /// Fresh instance with no host access for retired lifecycle notifications.
    pub(crate) fn invoke(&self, request: &str) -> Result<String, String> {
        match self {
            Self::Native(native) => native.run(request, None, None, |_| {}),
            Self::Zed(_) => Err("Zed extensions use typed zed_runtime calls".into()),
        }
    }

    pub(crate) fn invoke_with_host_mode(
        &self,
        request: &str,
        host: HostContext,
        notify: impl FnOnce(RuntimeFailure),
        background: bool,
    ) -> Result<String, String> {
        match self {
            Self::Native(native) => {
                let generation = host.persistent_generation();
                let mode = if background {
                    Mode::Background
                } else {
                    Mode::Quick
                };
                native.run_mode(request, Some(host), generation, notify, mode)
            }
            Self::Zed(_) => Err("Zed extensions use typed zed_runtime calls".into()),
        }
    }
}

impl NativeCompiled {
    fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
        self.pre.engine().increment_epoch();
        // Never wait for a guest (or its synchronous import) on revocation.
        // An in-flight invocation also observes cancelled before publication.
        if let Ok(mut cached) = self.cached.try_lock() {
            cached.take();
        }
    }

    fn run(
        &self,
        request: &str,
        host: Option<HostContext>,
        generation: Option<u64>,
        notify: impl FnOnce(RuntimeFailure),
    ) -> Result<String, String> {
        self.run_mode(request, host, generation, notify, Mode::Quick)
    }

    fn lock_cached(
        &self,
        cancel: &AtomicBool,
        deadline: Instant,
    ) -> Result<MutexGuard<'_, Option<Session>>, String> {
        loop {
            if self.cancelled.load(Ordering::Acquire) {
                return Err("Plugin cancelled".into());
            }
            if cancel.load(Ordering::Acquire) {
                return Err("Plugin task cancelled".into());
            }
            match self.cached.try_lock() {
                Ok(guard) => return Ok(guard),
                Err(TryLockError::Poisoned(_)) => return Err("Plugin host interrupted".into()),
                Err(TryLockError::WouldBlock) => {
                    if Instant::now() >= deadline {
                        return Err("Plugin task timed out".into());
                    }
                    thread::sleep(Duration::from_millis(10));
                }
            }
        }
    }

    fn run_mode(
        &self,
        request: &str,
        host: Option<HostContext>,
        generation: Option<u64>,
        notify: impl FnOnce(RuntimeFailure),
        mode: Mode,
    ) -> Result<String, String> {
        if request.len() > MAX_BYTES {
            return Err("Plugin request exceeds 4 MiB".into());
        }
        let cancel = Arc::new(AtomicBool::new(false));
        let mut host = host;
        if let Some(host) = host.as_mut() {
            host.set_cancel_token(cancel.clone());
        }
        if self.cancelled.load(Ordering::Acquire) {
            return Err("Plugin cancelled".into());
        }
        let deadline_at = Instant::now() + mode.timeout();
        let _permit = if mode == Mode::Background {
            let limit = if generation.is_some() {
                1
            } else {
                TASK_CONCURRENCY
            };
            Some(
                self.gate
                    .enter(limit, &cancel, &self.cancelled, deadline_at)?,
            )
        } else {
            None
        };
        let mut cache = if generation.is_some() {
            if mode == Mode::Quick {
                Some(
                    self.cached
                        .try_lock()
                        .map_err(|_| "Persistent plugin is busy")?,
                )
            } else {
                Some(self.lock_cached(&cancel, deadline_at)?)
            }
        } else {
            None
        };
        if self.cancelled.load(Ordering::Acquire) {
            return Err("Plugin cancelled".into());
        }
        if cancel.load(Ordering::Acquire) {
            return Err("Plugin task cancelled".into());
        }
        let _running = self.clock.start()?;
        let deadline = Deadline::new(deadline_at);
        let mut session = cache
            .as_mut()
            .and_then(|slot| slot.take())
            .filter(|s| s.generation == generation)
            .unwrap_or_else(|| Session::new(self.pre.engine(), generation));
        let result = session.execute(self, request, host, deadline.clone(), mode, cancel.clone());
        let final_deadline = deadline.get();
        if self.cancelled.load(Ordering::Acquire) {
            return Err("Plugin cancelled".into());
        }
        if cancel.load(Ordering::Acquire) {
            return Err("Plugin task cancelled".into());
        }
        let failure = std::cell::Cell::new(Some(notify));
        let report = |kind| {
            if let Some(callback) = failure.take() {
                callback(kind);
            }
        };
        if Instant::now() >= final_deadline {
            report(RuntimeFailure::Timeout);
            return Err("Plugin timed out".into());
        }
        let body = result.map_err(|e| {
            if e.downcast_ref::<wasmtime::Trap>().is_some() {
                report(RuntimeFailure::Trap);
            }
            format!("Plugin execution failed: {e:#}")
        })??;
        if body.len() > MAX_BYTES {
            return Err("Plugin response exceeds 4 MiB".into());
        }
        if let Some(mut slot) = cache {
            session.store.data_mut().host = None;
            *slot = Some(session);
            drop(slot);
            // Close a race with cancel() failing to take the busy slot.
            if self.cancelled.load(Ordering::Acquire) {
                self.cancel();
                return Err("Plugin cancelled".into());
            }
            if cancel.load(Ordering::Acquire) {
                return Err("Plugin task cancelled".into());
            }
        }
        Ok(body)
    }
}

struct State {
    limits: StoreLimits,
    host: Option<HostContext>,
    deadline: Deadline,
    cancel: Arc<AtomicBool>,
    background: bool,
}

fn host_call(
    mut context: StoreContextMut<'_, State>,
    (input,): (WasmStr,),
) -> wasmtime::Result<Reply> {
    let (request, bytes) = {
        let input = input.to_str(&context)?;
        (HostContext::parse(&input), input.len())
    };
    let mut promote = false;
    let result = {
        let state = context.data_mut();
        let deadline = state.deadline.get();
        match request {
            Err(error) => Err(error),
            Ok(call) => match state.host.as_mut() {
                Some(host) => {
                    let output = host.call(call, bytes, deadline);
                    promote = host.take_promoted();
                    output
                }
                None => Err("No active host context".into()),
            },
        }
    };
    if promote {
        let extended = {
            let state = context.data_mut();
            if state.background {
                false
            } else {
                state.background = true;
                state.deadline.set(Instant::now() + TASK_TIMEOUT);
                true
            }
        };
        if extended {
            context.set_fuel(TASK_FUEL)?;
        }
    }
    Ok((result,))
}

struct Session {
    generation: Option<u64>,
    store: Store<State>,
    instance: Option<Instance>,
}

impl Session {
    fn new(engine: &Engine, generation: Option<u64>) -> Self {
        let limits = StoreLimitsBuilder::new()
            .memories(1)
            .memory_size(MEMORY)
            .tables(8)
            .table_elements(65_536)
            .instances(16)
            .trap_on_grow_failure(true)
            .build();
        let mut store = Store::new(
            engine,
            State {
                limits,
                host: None,
                deadline: Deadline::new(Instant::now()),
                cancel: Arc::new(AtomicBool::new(false)),
                background: false,
            },
        );
        store.limiter(|state| &mut state.limits);
        Self {
            generation,
            store,
            instance: None,
        }
    }

    fn execute(
        &mut self,
        compiled: &NativeCompiled,
        request: &str,
        host: Option<HostContext>,
        deadline: Deadline,
        mode: Mode,
        cancel: Arc<AtomicBool>,
    ) -> wasmtime::Result<Result<String, String>> {
        let store = &mut self.store;
        store.data_mut().deadline = deadline.clone();
        store.data_mut().cancel = cancel.clone();
        store.data_mut().background = mode == Mode::Background;
        store.set_fuel(mode.fuel())?;
        store.set_epoch_deadline(1);
        let cancelled = compiled.cancelled.clone();
        store.epoch_deadline_callback(move |_| {
            if cancelled.load(Ordering::Acquire)
                || cancel.load(Ordering::Acquire)
                || Instant::now() >= deadline.get()
            {
                Ok(UpdateDeadline::Interrupt)
            } else {
                Ok(UpdateDeadline::Continue(1))
            }
        });
        // Component initialization has no ambient authority. Supply the
        // ephemeral capability only once the expected export is ready.
        let instance = match self.instance {
            Some(instance) => instance,
            None => {
                let instance = compiled.pre.instantiate(&mut *store)?;
                self.instance = Some(instance);
                instance
            }
        };
        let invoke = instance.get_typed_func::<(&str,), Reply>(&mut *store, ENTRY)?;
        store.data_mut().host = host;
        let (reply,) = invoke.call(store, (request,))?;
        Ok(reply)
    }
}

#[cfg(test)]
impl Compiled {
    fn run(
        &self,
        request: &str,
        host: Option<HostContext>,
        generation: Option<u64>,
        notify: impl FnOnce(RuntimeFailure),
    ) -> Result<String, String> {
        match self {
            Self::Native(native) => native.run(request, host, generation, notify),
            Self::Zed(_) => Err("Zed extensions use typed zed_runtime calls".into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // A component with a valid host signature. The result area at offset 0
    // contains the discriminant, pointer and length for Ok("{}").
    fn fixture(body: &str) -> Vec<u8> {
        wat::parse_str(format!(
            r#"(component
                (import "wasi:cli/environment@0.2.0" (instance $w (export "probe" (func))))
                (core func $probe (canon lower (func $w "probe")))
                (core module $m
                    (import "wasi" "probe" (func $probe))
                    (memory (export "memory") 1)
                    (data (i32.const 0) "\00\00\00\00\10\00\00\00\02\00\00\00")
                    (data (i32.const 16) "{{}}")
                    (func (export "realloc") (param i32 i32 i32 i32) (result i32)
                        i32.const 256)
                    (func (export "call") (param i32 i32) (result i32)
                        {body}
                        i32.const 0))
                (core instance $i (instantiate $m (with "wasi" (instance (export "probe" (func $probe))))))
                (func (export "invoke-v1") (param "request" string)
                    (result (result string (error string)))
                    (canon lift (core func $i "call") (memory (core memory $i "memory")) (realloc (core func $i "realloc")))))"#
        ))
        .unwrap()
    }

    #[test]
    fn rejects_malformed_components_unknown_imports_and_missing_exports() {
        let runtime = Runtime::new().unwrap();
        for bytes in [
            vec![0x00, 0x01],
            wat::parse_str("(component)").unwrap(),
            wat::parse_str(r#"(component (import "vendor:host/files@0.2.0" (instance)))"#).unwrap(),
        ] {
            assert!(runtime.compile(&bytes).is_err());
        }
    }

    #[test]
    fn rejects_invalid_abi_before_instantiation() {
        let runtime = Runtime::new().unwrap();
        let bytes = wat::parse_str(
            r#"(component
            (core module $m (func (export "call")))
            (core instance $i (instantiate $m))
            (func (export "invoke-v1") (canon lift (core func $i "call"))))"#,
        )
        .unwrap();
        assert!(matches!(runtime.compile(&bytes), Err(err) if err.contains("signature")));

        let bytes = wat::parse_str(r#"(component (import "read-files" (func)))"#).unwrap();
        assert!(
            matches!(runtime.compile(&bytes), Err(err) if err.contains("Unsupported plugin import"))
        );
    }

    #[test]
    fn fuel_memory_and_io_failures_are_isolated() {
        let runtime = Runtime::new().unwrap();
        let healthy = runtime.compile(&fixture("")).unwrap();
        for body in [
            "unreachable",
            "(loop (br 0))",
            "i32.const 1024 memory.grow drop",
            "call $probe",
            "i32.const 8 i32.const 65536 i32.store", // out-of-bounds result
            // In-bounds but over the host response limit.
            "i32.const 64 memory.grow drop i32.const 8 i32.const 4194305 i32.store",
        ] {
            let bad = runtime.compile(&fixture(body)).unwrap();
            let mut failure = None;
            assert!(
                bad.run("{}", None, None, |error| failure = Some(error))
                    .is_err(),
                "expected trap for {body}"
            );
            if body == "unreachable" {
                assert_eq!(failure, Some(RuntimeFailure::Trap));
            }
            assert_eq!(healthy.invoke("{}").unwrap(), "{}");
        }
    }

    #[test]
    fn fresh_memory_for_every_call_and_cancellation_is_scoped() {
        let runtime = Runtime::new().unwrap();
        let once = runtime
            .compile(&fixture(
                "i32.const 100 i32.load if unreachable end i32.const 100 i32.const 1 i32.store",
            ))
            .unwrap();
        let other = runtime.compile(&fixture("")).unwrap();
        assert!(once.invoke(&"x".repeat(MAX_BYTES + 1)).is_err());
        assert_eq!(once.invoke("{}").unwrap(), "{}");
        assert_eq!(once.invoke("{}").unwrap(), "{}");
        once.cancel();
        assert_eq!(once.invoke("{}").unwrap_err(), "Plugin cancelled");
        assert_eq!(other.invoke("{}").unwrap(), "{}");
    }

    #[test]
    fn persistent_instances_are_exclusive_and_retired_after_errors() {
        let runtime = Runtime::new().unwrap();
        let once = runtime
            .compile(&fixture(
                "i32.const 100 i32.load if unreachable end i32.const 100 i32.const 1 i32.store",
            ))
            .unwrap();
        let invoke = |generation| once.run("{}", None, Some(generation), |_| {});
        assert_eq!(invoke(1).unwrap(), "{}");
        assert!(invoke(1).is_err(), "the second call must see prior memory");
        assert_eq!(invoke(1).unwrap(), "{}", "a trap discards the instance");
        assert_eq!(invoke(2).unwrap(), "{}", "new generation, new memory");
        let Compiled::Native(native) = &once else {
            unreachable!();
        };
        let lock = native.cached.lock().unwrap();
        assert!(invoke(2).unwrap_err().contains("busy"));
        drop(lock);
        once.cancel();
        assert!(native.cached.lock().unwrap().is_none());
        assert!(invoke(2).unwrap_err().contains("cancelled"));
    }
}
