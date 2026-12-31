//! Layered Escape handling for the settings window: active local filters
//! clear before the global search and before the window closes.
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use nsh_core::prelude::*;

type Predicate = Rc<dyn Fn() -> bool>;
type Action = Rc<dyn Fn()>;

struct Layer {
    id: u64,
    active: Predicate,
    clear: Action,
}

/// Local search fields mounted by the visible settings page, in mount order.
#[derive(Clone)]
pub(super) struct EscapeLayers {
    layers: Rc<RefCell<Vec<Layer>>>,
    next_id: Rc<Cell<u64>>,
}

impl EscapeLayers {
    pub(super) fn new() -> Self {
        Self {
            layers: Rc::new(RefCell::new(Vec::new())),
            next_id: Rc::new(Cell::new(0)),
        }
    }

    pub(super) fn register(&self, active: impl Fn() -> bool + 'static, clear: impl Fn() + 'static) {
        let id = self.next_id.get();
        self.next_id.set(id + 1);
        self.layers.borrow_mut().push(Layer {
            id,
            active: Rc::new(active),
            clear: Rc::new(clear),
        });
        let layers = self.layers.clone();
        cleanup(move || {
            layers.borrow_mut().retain(|layer| layer.id != id);
        });
    }

    /// Clears the newest local filter with content, if any.
    pub(super) fn clear_innermost(&self) -> bool {
        let clear = {
            let layers = self.layers.borrow();
            layers
                .iter()
                .rev()
                .find(|layer| (layer.active)())
                .map(|layer| layer.clear.clone())
        };
        if let Some(clear) = clear {
            clear();
            true
        } else {
            false
        }
    }
}

/// Registers one settings page's local search/filter with Escape. Outside the
/// settings window (for example the Welcome plugin page) this is a no-op.
pub(crate) fn register_local_search(
    active: impl Fn() -> bool + 'static,
    clear: impl Fn() + 'static,
) {
    if let Some(layers) = use_context::<EscapeLayers>() {
        layers.register(active, clear);
    }
}
