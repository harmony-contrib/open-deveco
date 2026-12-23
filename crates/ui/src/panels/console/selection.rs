//! A single selectable area owns the native selection across all of its rows.
//! Copy the selection before opening a menu can move focus to another control.
use super::copy;
use crate::{
    controls::{FloatingMenuItem, show_floating_context_menu},
    icons::Lucide,
};
use nsh_core::{element::TextSelectionEvent, prelude::*};

#[derive(Clone, Copy)]
pub(crate) struct Selection(pub(crate) Signal<String>);

impl Selection {
    pub fn new() -> Self {
        Self(signal(String::new()))
    }

    pub fn area(self, view: View) -> View {
        view.selectable(true)
            .on_text_selection_change(move |event: &TextSelectionEvent| {
                self.0.set(event.text.clone())
            })
    }

    pub fn menu(
        self,
        key: &'static str,
        content: impl Fn() -> String + 'static,
    ) -> impl Fn(&ContextMenuEvent) {
        move |event| {
            let mut items: Vec<_> = self.action().into_iter().collect();
            let value = content();
            if !value.is_empty() {
                items.push(FloatingMenuItem::action(
                    Some(Lucide::Copy),
                    nsh_core::t!(key),
                    None,
                    false,
                    move || copy(value.clone()),
                ));
            }
            if !items.is_empty() {
                show_floating_context_menu(event.page_position, items);
            }
        }
    }

    pub fn action(self) -> Option<FloatingMenuItem> {
        let selected = self.0.get_untracked();
        (!selected.is_empty()).then(|| {
            FloatingMenuItem::action(
                Some(Lucide::Copy),
                nsh_core::t!("menu.copy"),
                None,
                false,
                move || copy(selected.clone()),
            )
        })
    }
}
