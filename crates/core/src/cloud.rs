//! Cloud workspace and host adapter contracts. Credentials never enter a project
//! or a view. Only the signed-in account label crosses the adapter boundary.
use crate::{CoreResult, ToolchainSettings};
use serde::{Deserialize, Serialize};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, atomic::AtomicBool},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Kind {
    Program,
    Function,
    ObjectType,
    DataEntry,
    InvokeInterface,
    ArkDataUtd,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resource {
    pub kind: Kind,
    pub name: String,
    pub path: PathBuf,
}
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Inventory {
    pub resources: Vec<Resource>,
    pub archives: Vec<PathBuf>,
    pub packages: Vec<PathBuf>,
}
#[derive(Debug, Clone)]
pub struct Scaffold {
    pub kind: Kind,
    pub name: String,
    pub module: String,
    pub definition: String,
}
pub trait CloudProject: Send + Sync {
    fn inventory(&self, root: &Path) -> CoreResult<Inventory>;
    fn create(&self, root: &Path, request: &Scaffold) -> CoreResult<Vec<PathBuf>>;
}

#[derive(Debug, Clone)]
pub struct Invocation {
    pub root: PathBuf,
    pub function: String,
    pub body: String,
    pub toolchain: ToolchainSettings,
    pub debug: bool,
}
#[derive(Debug, Clone)]
pub struct Inspector {
    pub port: u16,
    pub target: String,
}
pub trait CloudRuntime: Send + Sync {
    fn invoke(
        &self,
        request: &Invocation,
        cancel: Arc<AtomicBool>,
        on_inspector: &mut dyn FnMut(Inspector) -> CoreResult<()>,
    ) -> CoreResult<String>;
    fn provider(&self) -> Option<&dyn Agc>;
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct App {
    pub id: String,
    pub name: String,
    pub bundle: String,
}
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Fault {
    pub fingerprint: String,
    pub kind: String,
    pub title: String,
    pub timestamp: String,
    pub stack: String,
    pub app_version: String,
    pub system_version: String,
    pub model: String,
    pub phone_version: String,
    pub release_type: String,
}
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Metric {
    pub name: String,
    pub value: f64,
    pub unit: String,
    pub timestamp: String,
}
/// The adapter owns OS credential storage, browser login and revocation.
pub trait CredentialStore: Send + Sync {
    fn account(&self, cancel: &AtomicBool) -> CoreResult<Option<String>>;
    fn sign_in(&self, cancel: &AtomicBool) -> CoreResult<String>;
    fn sign_out(&self, cancel: &AtomicBool) -> CoreResult<()>;
}
pub trait CloudProvider: Send + Sync {
    fn projects(&self, cancel: &AtomicBool) -> CoreResult<Vec<App>>;
    fn deploy(
        &self,
        app: &App,
        root: &Path,
        resource: &Resource,
        cancel: &AtomicBool,
    ) -> CoreResult<()>;
    fn sync_schema(&self, app: &App, root: &Path, cancel: &AtomicBool) -> CoreResult<()>;
}
pub trait ApmProvider: Send + Sync {
    fn faults(&self, app: &App, days: u16, cancel: &AtomicBool) -> CoreResult<Vec<Fault>>;
    fn metrics(&self, app: &App, days: u16, cancel: &AtomicBool) -> CoreResult<Vec<Metric>>;
    fn upload_mapping(&self, app: &App, archive: &Path, cancel: &AtomicBool) -> CoreResult<()>;
}
pub trait AppDistributionProvider: Send + Sync {
    fn upload(
        &self,
        team: &str,
        package: &Path,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(u8),
    ) -> CoreResult<()>;
    fn review_status(&self, app: &App, cancel: &AtomicBool) -> CoreResult<String>;
}
pub trait Agc: CloudProvider + CredentialStore + ApmProvider + AppDistributionProvider {}
impl<T: CloudProvider + CredentialStore + ApmProvider + AppDistributionProvider> Agc for T {}
