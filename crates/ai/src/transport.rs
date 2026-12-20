//! ureq is blocking. A worker can finish a single in-flight HTTP exchange
//! under the agent's timeouts, but never invokes tools or schedules followups.
//! Dropping the bounded channel prevents late tokens reaching a new chat.
use super::*;
use std::{
    sync::{Arc, atomic::AtomicUsize, mpsc},
    thread,
};

enum Event<T> {
    Text(String),
    Finished(CoreResult<T>),
}

struct Permit;
static ACTIVE: AtomicUsize = AtomicUsize::new(0);

impl Drop for Permit {
    fn drop(&mut self) {
        ACTIVE.fetch_sub(1, Ordering::Relaxed);
    }
}

pub(super) fn exchange<T: Send + 'static>(
    cancel: &AtomicBool,
    emit: &mut dyn FnMut(&str),
    run: impl FnOnce(&AtomicBool, &mut dyn FnMut(&str)) -> CoreResult<T> + Send + 'static,
) -> CoreResult<T> {
    check(cancel)?;
    // Bound outstanding sockets even if an endpoint ignores cancellation.
    ACTIVE
        .try_update(Ordering::Relaxed, Ordering::Relaxed, |n| {
            (n < 16).then_some(n + 1)
        })
        .map_err(|_| failed("Too many pending assistant requests"))?;
    let permit = Permit;
    let (tx, rx) = mpsc::sync_channel(16);
    let closed = Arc::new(AtomicBool::new(false));
    let stop = closed.clone();
    thread::Builder::new()
        .name("ai-http".into())
        .spawn(move || {
            let _permit = permit;
            let result = run(&stop, &mut |chunk| {
                if tx.send(Event::Text(chunk.to_owned())).is_err() {
                    stop.store(true, Ordering::Release);
                }
            });
            let _ = tx.send(Event::Finished(result));
        })
        .map_err(failed)?;
    loop {
        let event = rx.recv_timeout(Duration::from_millis(35));
        if cancel.load(Ordering::Acquire) {
            closed.store(true, Ordering::Release);
            return Err(failed("Cancelled"));
        }
        match event {
            Ok(Event::Text(text)) => emit(&text),
            Ok(Event::Finished(result)) => return result,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                return Err(failed("Assistant worker stopped"));
            }
        }
    }
}
