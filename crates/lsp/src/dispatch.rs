//! Invoke a single immutable routing plan per request. No catalog, workspace
//! or process lock is held while calling a guest or waiting for a server.
use std::collections::HashSet;
use std::hash::Hash;
use std::path::Path;
use std::sync::Arc;

use open_deveco_core::{CoreError, CoreResult, LanguageId};

use crate::jsonrpc::LspClient;
use crate::manager::LspManager;
use crate::plugin::Document;
use crate::registry::{Adapter, Method, Registry, Source};

const MAX_RESULTS: usize = 8192;

pub(crate) struct Dispatch<'a> {
    manager: &'a LspManager,
    path: &'a Path,
    text: &'a str,
    pub kind: LanguageId,
    pub registry: Arc<Registry>,
}

impl LspManager {
    pub(crate) fn dispatch<'a>(&'a self, path: &'a Path, text: &'a str) -> Dispatch<'a> {
        Dispatch {
            manager: self,
            path,
            text,
            kind: self.infer_language(path),
            registry: self.registry(),
        }
    }
}

impl Dispatch<'_> {
    pub fn local_enabled(&self) -> bool {
        // Disabling a built-in also turns off its in-process recovery path.
        let native = match self.kind {
            LanguageId::ArkTs | LanguageId::TypeScript | LanguageId::Json5 => Adapter::Arkts,
            LanguageId::Cpp => Adapter::Clangd,
            LanguageId::Rust => Adapter::Rust,
            LanguageId::Cangjie => Adapter::Cangjie,
            _ => return true,
        };
        self.registry.native(self.path, self.kind).contains(&native)
    }

    pub fn script(&self) -> bool {
        matches!(self.kind, LanguageId::ArkTs | LanguageId::TypeScript) && self.local_enabled()
    }

    fn current(&self) -> CoreResult<()> {
        if self
            .manager
            .plugins
            .service
            .as_ref()
            .is_some_and(|service| service.catalog().generation != self.registry.catalog.generation)
        {
            return Err(CoreError::InvalidInput("language providers changed".into()));
        }
        Ok(())
    }

    /// A single-value request stops on its first answer. For additive
    /// requests only a non-empty exclusive answer terminates the chain.
    fn visit<T>(
        &self,
        method: Method,
        mut native: impl FnMut(Adapter, &LspClient) -> CoreResult<T>,
        mut extension: impl FnMut(&Document<'_>) -> CoreResult<T>,
        mut accept: impl FnMut(T, bool, bool) -> bool,
    ) -> CoreResult<()> {
        let mut failed = None;
        let mut answered = false;
        for binding in self.registry.chain(self.path, self.kind, method) {
            self.current()?;
            let result = match binding.source {
                Source::Native(adapter) => {
                    let Some(client) = self.manager.client(adapter, Some((self.path, self.kind)))
                    else {
                        continue;
                    };
                    native(adapter, &client)
                }
                Source::Extension(index) => {
                    let document = self.manager.provider_document(
                        self.path,
                        self.text,
                        self.registry.catalog.clone(),
                        index,
                    )?;
                    extension(&document)
                }
                Source::PluginServer(spec_idx) => {
                    let document = self.manager.plugin_server_document(
                        self.path,
                        self.text,
                        &self.registry,
                        spec_idx,
                    )?;
                    extension(&document)
                }
            };
            self.current()?;
            match result {
                Ok(value) => {
                    answered = true;
                    if accept(
                        value,
                        binding.exclusive,
                        matches!(binding.source, Source::Native(_)),
                    ) {
                        return Ok(());
                    }
                }
                Err(err) => {
                    log::warn!(
                        "Language provider {:?} failed {}: {err}",
                        binding.source,
                        method.name()
                    );
                    if method == Method::CodeAction && matches!(err, CoreError::InvalidInput(_)) {
                        return Err(err);
                    }
                    if matches!(
                        binding.source,
                        Source::Extension(_) | Source::PluginServer(_)
                    ) {
                        // Never replace a rejected guest edit with another edit.
                        if matches!(method, Method::Rename | Method::CodeAction | Method::Format) {
                            return Err(err);
                        }
                        failed = Some(err);
                    }
                }
            }
        }
        if !answered && let Some(err) = failed {
            return Err(err);
        }
        Ok(())
    }

    pub fn first<T>(
        &self,
        method: Method,
        native: impl Fn(&LspClient) -> CoreResult<Option<T>>,
        extension: impl Fn(&Document<'_>) -> CoreResult<Option<T>>,
    ) -> CoreResult<Option<T>> {
        let mut result = None;
        self.visit(
            method,
            |_, client| native(client),
            extension,
            |value, _, _| {
                result = value;
                result.is_some()
            },
        )?;
        Ok(result)
    }

    pub fn merge<T, K: Eq + Hash>(
        &self,
        method: Method,
        native: impl FnMut(Adapter, &LspClient) -> CoreResult<Vec<T>>,
        extension: impl FnMut(&Document<'_>) -> CoreResult<Vec<T>>,
        fallback: impl FnOnce(bool) -> Vec<T>,
        key: impl Fn(&T) -> K,
    ) -> CoreResult<Vec<T>> {
        let mut items = Vec::new();
        let mut exclusive = false;
        let mut from_native = false;
        let mut sources = 0;
        self.visit(method, native, extension, |batch, stop, native| {
            if batch.is_empty() {
                return false;
            }
            sources += 1;
            exclusive = stop;
            from_native |= native;
            items.extend(batch.into_iter().take(MAX_RESULTS - items.len()));
            stop || items.len() == MAX_RESULTS
        })?;
        if !exclusive && items.len() < MAX_RESULTS && self.local_enabled() {
            let local = fallback(from_native);
            sources += usize::from(!local.is_empty());
            items.extend(local.into_iter().take(MAX_RESULTS - items.len()));
        }
        if sources > 1 {
            let mut seen = HashSet::new();
            items.retain(|item| seen.insert(key(item)));
        }
        Ok(items)
    }
}
