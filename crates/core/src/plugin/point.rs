//! Define a versioned extension point in any Rust host.
//!
//! The host chooses the request and response types, the plugin supplies a
//! contribution ID and configuration in `[[extensions]]`. Binding reads one
//! catalog snapshot and executes no plugin code. Run calls off the UI thread.
//!
//! ```
//! use open_deveco_core::plugin::{PluginService, point::{ExtensionPoint, PointError}};
//! use serde::Deserialize;
//!
//! #[derive(Deserialize)]
//! struct MetricsConfig { units: String }
//!
//! struct Metrics;
//! impl ExtensionPoint for Metrics {
//!     const ID: &'static str = "example.text-metrics";
//!     const VERSION: u32 = 1;
//!     type Config = MetricsConfig;
//!     type Input = str;
//!     type Output = u64;
//! }
//!
//! fn count(host: &dyn PluginService, text: &str) -> Result<u64, PointError> {
//!     let metrics = Metrics::bind(host);
//!     metrics.invoke("example.demo-tools.word-count", text)
//! }
//! ```
//!
//! A guest implementing `Extension::provider` receives the contribution ID
//! as `request.command` and only the supplied input as `request.data`. No
//! editor state or configuration is implicitly included in the payload.

use std::fmt;

use serde::{Deserialize, Serialize, de::DeserializeOwned};

use crate::plugin::{PluginService, Request};

/// The version matches the contribution schema, independently of the plugin
/// version or SDK ABI. Use `()` for an omitted configuration or empty input.
pub trait ExtensionPoint: Sized {
    const ID: &'static str;
    const VERSION: u32;
    /// Additional schema versions that have the same input and output contract.
    /// Config decoding may be customized with [`Self::parse_config`].
    const COMPATIBLE_VERSIONS: &'static [u32] = &[];
    /// Require the user to grant `extension.<ID>` before exposing a provider.
    /// Hosts must opt in for points that disclose sensitive inputs or provide
    /// privileged functionality. This never grants Wasm direct access to the OS.
    const REQUIRES_APPROVAL: bool = false;
    type Config: DeserializeOwned;
    type Input: Serialize + ?Sized;
    type Output: DeserializeOwned;

    /// Normalize older schemas into one host DTO. The default requires a common shape.
    fn parse_config(_version: u32, config: &serde_json::Value) -> Result<Self::Config, String> {
        Self::Config::deserialize(config).map_err(|e| e.to_string())
    }

    /// Bind enabled providers for the declared ID, compatible versions and grants.
    fn bind(service: &dyn PluginService) -> Binding<'_, Self> {
        let catalog = service.catalog();
        let grant = Self::REQUIRES_APPROVAL.then(|| format!("extension.{}", Self::ID));
        let providers = catalog
            .extensions
            .iter()
            .filter(|entry| {
                entry.point == Self::ID
                    && (entry.version == Self::VERSION
                        || Self::COMPATIBLE_VERSIONS.contains(&entry.version))
                    && grant
                        .as_ref()
                        .is_none_or(|name| catalog.has_permission(&entry.plugin_id, name))
            })
            .map(|declaration| Provider {
                id: declaration.id.clone(),
                plugin_id: declaration.plugin_id.clone(),
                executable: declaration.executable,
                version: declaration.version,
                config: Self::parse_config(declaration.version, &declaration.config)
                    .map_err(PointError::InvalidConfig),
            })
            .collect();
        Binding {
            service,
            generation: catalog.generation,
            providers,
        }
    }
}

/// A matching contribution. Keep malformed configurations visible to the
/// host so it can diagnose one provider without hiding the others.
#[derive(Debug)]
pub struct Provider<C> {
    pub id: String,
    pub plugin_id: String,
    pub executable: bool,
    pub version: u32,
    pub config: Result<C, PointError>,
}

/// Snapshot of one extension point. Bind again after a registry change.
pub struct Binding<'a, P: ExtensionPoint> {
    service: &'a dyn PluginService,
    generation: u64,
    providers: Vec<Provider<P::Config>>,
}

/// Contribution ID and its independent result, in catalog order.
pub type Outcome<'a, T> = (&'a str, Result<T, PointError>);

impl<P: ExtensionPoint> Binding<'_, P> {
    pub fn providers(&self) -> &[Provider<P::Config>] {
        &self.providers
    }

    /// Invoke an exact contribution ID. IDs belonging to other points or
    /// versions cannot be called via this binding.
    pub fn invoke(&self, id: &str, input: &P::Input) -> Result<P::Output, PointError> {
        let provider = self
            .providers
            .iter()
            .find(|p| p.id == id)
            .ok_or(PointError::UnknownProvider)?;
        let payload =
            serde_json::to_value(input).map_err(|e| PointError::InvalidInput(e.to_string()))?;
        self.call(provider, payload)
    }

    /// Send the same explicit input to every matching provider, sequentially.
    /// Declarative contributions report `NotExecutable` without running code.
    pub fn broadcast(&self, input: &P::Input) -> Vec<Outcome<'_, P::Output>> {
        let payload =
            serde_json::to_value(input).map_err(|e| PointError::InvalidInput(e.to_string()));
        self.providers
            .iter()
            .map(|provider| {
                let result = payload.clone().and_then(|data| self.call(provider, data));
                (provider.id.as_str(), result)
            })
            .collect()
    }

    fn call(
        &self,
        provider: &Provider<P::Config>,
        data: serde_json::Value,
    ) -> Result<P::Output, PointError> {
        provider.config.as_ref().map_err(Clone::clone)?;
        if !provider.executable {
            return Err(PointError::NotExecutable);
        }
        if self.service.catalog().generation != self.generation {
            return Err(PointError::StaleCatalog);
        }
        let reply = self.service.invoke(Request {
            generation: self.generation,
            kind: "extension".into(),
            command: provider.id.clone(),
            data,
            ..Request::default()
        });
        if self.service.catalog().generation != self.generation {
            return Err(PointError::StaleCatalog);
        }
        serde_json::from_value(reply.map_err(PointError::Invocation)?.data)
            .map_err(|e| PointError::InvalidOutput(e.to_string()))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PointError {
    UnknownProvider,
    NotExecutable,
    StaleCatalog,
    InvalidConfig(String),
    InvalidInput(String),
    Invocation(String),
    InvalidOutput(String),
}

impl fmt::Display for PointError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownProvider => f.write_str("Unknown extension provider"),
            Self::NotExecutable => f.write_str("Declarative provider has no executable handler"),
            Self::StaleCatalog => f.write_str("Extension catalog changed, bind the point again"),
            Self::InvalidConfig(e) => write!(f, "Invalid provider configuration: {e}"),
            Self::InvalidInput(e) => write!(f, "Invalid provider input: {e}"),
            Self::Invocation(e) => write!(f, "Provider failed: {e}"),
            Self::InvalidOutput(e) => write!(f, "Invalid provider output: {e}"),
        }
    }
}

impl std::error::Error for PointError {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugin::{Catalog, Extension, Response};
    use serde_json::json;
    use std::sync::{Arc, RwLock};

    #[derive(Deserialize)]
    struct Config {
        units: String,
    }

    struct Metrics;
    impl ExtensionPoint for Metrics {
        const ID: &'static str = "example.metrics";
        const VERSION: u32 = 1;
        type Config = Config;
        type Input = str;
        type Output = u64;
    }

    struct Mock(RwLock<Arc<Catalog>>);

    impl Mock {
        fn new(ids: &[&str]) -> Self {
            let extensions = ids
                .iter()
                .map(|id| Extension {
                    id: format!("demo.{id}"),
                    plugin_id: "demo".into(),
                    point: if *id == "foreign" {
                        "other"
                    } else {
                        Metrics::ID
                    }
                    .into(),
                    version: if *id == "future" { 2 } else { Metrics::VERSION },
                    executable: *id != "static",
                    config: if *id == "malformed" {
                        json!(42)
                    } else {
                        json!({"units":"words"})
                    },
                })
                .collect();
            Self(RwLock::new(Arc::new(Catalog {
                generation: 5,
                extensions,
                ..Catalog::default()
            })))
        }
    }

    impl PluginService for Mock {
        fn catalog(&self) -> Arc<Catalog> {
            self.0.read().unwrap().clone()
        }

        fn invoke(&self, request: Request) -> Result<Response, String> {
            assert_eq!(request.kind, "extension");
            assert_eq!(request.generation, 5);
            assert_eq!(request.data, "two words");
            assert!(
                request.target.is_empty()
                    && request.text.is_empty()
                    && request.selection.is_empty()
            );
            let data = match request.command.as_str() {
                "demo.fail" => return Err("Denied".into()),
                "demo.invalid" => json!("unknown"),
                "demo.ok" => json!(2),
                "demo.reload" => {
                    *self.0.write().unwrap() = Arc::new(Catalog {
                        generation: 6,
                        ..Catalog::default()
                    });
                    json!(2)
                }
                _ => panic!("unexpected provider call"),
            };
            Ok(Response {
                data,
                ..Response::default()
            })
        }
    }

    #[test]
    fn scopes_by_point_and_version_and_checks_configuration() {
        let mock = Mock::new(&["future", "foreign", "ok"]);
        let metrics = Metrics::bind(&mock);
        let [provider] = metrics.providers() else {
            panic!("expected one matching provider")
        };
        assert_eq!(provider.config.as_ref().unwrap().units, "words");
        assert_eq!(provider.plugin_id, "demo");
        assert_eq!(metrics.invoke(&provider.id, "two words"), Ok(2));
        for id in ["demo.foreign", "demo.future"] {
            assert_eq!(
                metrics.invoke(id, "two words"),
                Err(PointError::UnknownProvider)
            );
        }
    }

    #[test]
    fn sensitive_point_requires_approval_and_can_migrate_explicit_versions() {
        struct Private;
        impl ExtensionPoint for Private {
            const ID: &'static str = Metrics::ID;
            const VERSION: u32 = 2;
            const COMPATIBLE_VERSIONS: &'static [u32] = &[1];
            const REQUIRES_APPROVAL: bool = true;
            type Config = String;
            type Input = str;
            type Output = u64;
            fn parse_config(version: u32, config: &serde_json::Value) -> Result<String, String> {
                Ok(format!(
                    "{version}:{}",
                    config["units"].as_str().ok_or("missing units")?
                ))
            }
        }
        let mock = Mock::new(&["ok", "future"]);
        assert!(Private::bind(&mock).providers().is_empty());
        let mut snapshot = (*mock.catalog()).clone();
        snapshot.plugins.push(crate::plugin::PluginInfo {
            id: "demo".into(),
            permissions: vec!["extension.example.metrics".into()],
            ..Default::default()
        });
        *mock.0.write().unwrap() = Arc::new(snapshot.clone());
        assert!(Private::bind(&mock).providers().is_empty());
        snapshot.plugins[0].enabled = true;
        *mock.0.write().unwrap() = Arc::new(snapshot);
        let bound = Private::bind(&mock);
        assert_eq!(bound.providers().len(), 2);
        assert_eq!(bound.providers()[0].config.as_deref(), Ok("1:words"));
        assert_eq!(bound.providers()[1].config.as_deref(), Ok("2:words"));
    }

    #[test]
    fn broadcast_preserves_order_and_isolates_failures() {
        let mock = Mock::new(&["malformed", "static", "fail", "invalid", "ok"]);
        let metrics = Metrics::bind(&mock);
        let results = metrics.broadcast("two words");
        assert!(matches!(
            results.as_slice(),
            [
                ("demo.malformed", Err(PointError::InvalidConfig(_))),
                ("demo.static", Err(PointError::NotExecutable)),
                ("demo.fail", Err(PointError::Invocation(_))),
                ("demo.invalid", Err(PointError::InvalidOutput(_))),
                ("demo.ok", Ok(2))
            ]
        ));
    }

    #[test]
    fn old_binding_cannot_dispatch_or_publish_results_after_reload() {
        let mock = Mock::new(&["reload", "ok"]);
        let metrics = Metrics::bind(&mock);
        assert_eq!(
            metrics.invoke("demo.reload", "two words"),
            Err(PointError::StaleCatalog)
        );
        assert_eq!(
            metrics.invoke("demo.ok", "two words"),
            Err(PointError::StaleCatalog)
        );
        assert!(Metrics::bind(&mock).providers().is_empty());
    }
}
