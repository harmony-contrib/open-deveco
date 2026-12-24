//! AppAnalyzer Cloud Testing contracts. A ready preflight scope issues a sealed
//! confirmation; hosts must not build or upload before receiving it.
use crate::{
    AppAnalyzerCategory, CoreError, CoreResult, ProjectInfo, ProjectSdkVersion, ToolchainSettings,
    cloud::App,
};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Cloud Testing accepts projects whose compatible SDK is at most this API level.
pub const CLOUD_TEST_MAX_COMPATIBLE_SDK: u32 = 23;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CloudTestRequest {
    pub project_root: PathBuf,
    pub module_root: PathBuf,
    pub module_name: String,
    pub product: String,
    pub target_name: String,
    pub build_mode: String,
    pub bundle_name: String,
    pub categories: Vec<AppAnalyzerCategory>,
    pub toolchain: ToolchainSettings,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CloudTestDevice {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub api: Option<u32>,
    #[serde(default)]
    pub device_type: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CloudTestTaskStatus {
    Queued,
    Running,
    Completed,
    Failed,
    Cancelled,
}

impl CloudTestTaskStatus {
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "queued" | "pending" => Some(Self::Queued),
            "running" | "in_progress" | "in-progress" => Some(Self::Running),
            "completed" | "passed" | "succeeded" | "success" => Some(Self::Completed),
            "failed" | "failure" | "error" => Some(Self::Failed),
            "cancelled" | "canceled" => Some(Self::Cancelled),
            _ => None,
        }
    }

    pub fn is_terminal(self) -> bool {
        matches!(self, Self::Completed | Self::Failed | Self::Cancelled)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CloudTestUnavailableReason {
    NotConfigured,
    AdapterUnsupported,
    CompatibleSdkTooNew { version: String, maximum: u32 },
    UnsupportedMode { mode: String },
    InvalidTarget,
    NoChecks,
    NoDevices,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CloudTestPermissionIssue {
    AppNotRegistered { bundle: String },
    MissingPermission { app_id: String },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CloudTestState {
    Unavailable(CloudTestUnavailableReason),
    SignedOut,
    PermissionDenied(CloudTestPermissionIssue),
    Ready {
        account: String,
        app: App,
        devices: Vec<CloudTestDevice>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CloudTestScope {
    pub bundle: String,
    pub product: String,
    pub module: String,
    pub target: String,
    pub build_mode: String,
    pub package: String,
    pub compatible_sdk: String,
    pub device_types: Vec<String>,
    pub categories: Vec<AppAnalyzerCategory>,
    pub devices: Vec<CloudTestDevice>,
}

fn clean_text(value: &str, what: &str) -> CoreResult<String> {
    let value = value.trim();
    if value.is_empty() || value.len() > 256 || value.chars().any(char::is_control) {
        return Err(CoreError::InvalidInput(format!("Invalid {what}")));
    }
    Ok(value.to_owned())
}

fn canonical_categories(values: &[AppAnalyzerCategory]) -> Vec<AppAnalyzerCategory> {
    AppAnalyzerCategory::ALL
        .into_iter()
        .filter(|category| values.contains(category))
        .collect()
}

fn validate_devices(devices: &[CloudTestDevice]) -> CoreResult<()> {
    for device in devices {
        clean_text(&device.id, "cloud test device id")?;
        clean_text(&device.name, "cloud test device name")?;
        if device.device_type.len() > 64 || device.device_type.chars().any(char::is_control) {
            return Err(CoreError::InvalidInput(
                "Invalid cloud test device type".into(),
            ));
        }
    }
    Ok(())
}

impl CloudTestScope {
    /// Validate the project selection and describe the package, devices and
    /// checks that Cloud Testing would use. No remote service is contacted.
    pub fn resolve(project: &ProjectInfo, request: &CloudTestRequest) -> CoreResult<Self> {
        let bundle = clean_text(&request.bundle_name, "cloud test bundle")?;
        let product = project
            .products
            .iter()
            .find(|product| product.name == request.product)
            .ok_or_else(|| CoreError::InvalidInput("Unknown product for cloud testing".into()))?;
        let module = project
            .modules
            .iter()
            .find(|module| module.name == request.module_name)
            .ok_or_else(|| CoreError::InvalidInput("Unknown module for cloud testing".into()))?;
        Ok(Self {
            bundle,
            product: product.name.clone(),
            module: module.name.clone(),
            target: request.target_name.trim().to_owned(),
            build_mode: request.build_mode.trim().to_owned(),
            package: "APP".into(),
            compatible_sdk: product.compatible_sdk_version.clone().unwrap_or_default(),
            device_types: module.device_types.clone(),
            categories: canonical_categories(&request.categories),
            devices: Vec::new(),
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CloudTestPreflight {
    pub scope: CloudTestScope,
    pub state: CloudTestState,
}

impl CloudTestPreflight {
    /// Combine project validation with the host's read-only AGC probe.
    /// `None` means the host has no cloud testing provider configured.
    pub fn evaluate(
        project: &ProjectInfo,
        request: &CloudTestRequest,
        access: Option<CloudTestState>,
    ) -> CoreResult<Self> {
        let mut scope = CloudTestScope::resolve(project, request)?;
        let state = if let Some(reason) = Self::static_unavailable(project, &scope, request) {
            CloudTestState::Unavailable(reason)
        } else {
            match access {
                None => CloudTestState::Unavailable(CloudTestUnavailableReason::NotConfigured),
                Some(CloudTestState::Ready {
                    account,
                    app,
                    devices,
                }) => {
                    validate_devices(&devices)?;
                    if app.bundle != scope.bundle {
                        return Err(CoreError::InvalidInput(
                            "Cloud test application bundle mismatch".into(),
                        ));
                    }
                    clean_text(&account, "cloud test account")?;
                    if devices.is_empty() {
                        CloudTestState::Unavailable(CloudTestUnavailableReason::NoDevices)
                    } else {
                        scope.devices = devices.clone();
                        CloudTestState::Ready {
                            account,
                            app,
                            devices,
                        }
                    }
                }
                Some(CloudTestState::Unavailable(reason)) => CloudTestState::Unavailable(reason),
                Some(state @ CloudTestState::SignedOut)
                | Some(state @ CloudTestState::PermissionDenied(_)) => state,
            }
        };
        Ok(Self { scope, state })
    }

    fn static_unavailable(
        project: &ProjectInfo,
        scope: &CloudTestScope,
        request: &CloudTestRequest,
    ) -> Option<CloudTestUnavailableReason> {
        let mode = request.build_mode.trim();
        let mode_supported = if project.build_modes.is_empty() {
            matches!(mode, "debug" | "release")
        } else {
            project.build_modes.iter().any(|defined| defined == mode)
        };
        if !mode_supported {
            return Some(CloudTestUnavailableReason::UnsupportedMode {
                mode: mode.to_owned(),
            });
        }
        if scope.categories.is_empty() {
            return Some(CloudTestUnavailableReason::NoChecks);
        }
        let target_supported = project
            .modules
            .iter()
            .find(|module| module.name == scope.module)
            .is_some_and(|module| {
                module.targets.is_empty()
                    || module.targets.iter().any(|target| {
                        target.name == scope.target && target.applies_to(&scope.product)
                    })
            });
        if !target_supported {
            return Some(CloudTestUnavailableReason::InvalidTarget);
        }
        if let Some(version) = project
            .products
            .iter()
            .find(|product| product.name == scope.product)
            .and_then(|product| product.compatible_sdk_version.as_deref())
            && !ProjectSdkVersion::parse_api(version)
                .is_some_and(|api| api <= CLOUD_TEST_MAX_COMPATIBLE_SDK)
        {
            return Some(CloudTestUnavailableReason::CompatibleSdkTooNew {
                version: version.to_owned(),
                maximum: CLOUD_TEST_MAX_COMPATIBLE_SDK,
            });
        }
        None
    }

    /// Only a Ready scope with cloud devices can authorize a submission.
    pub fn confirmation(&self) -> Option<CloudTestConfirmation> {
        let CloudTestState::Ready { devices, .. } = &self.state else {
            return None;
        };
        if devices.is_empty() || self.scope.devices.is_empty() {
            return None;
        }
        Some(CloudTestConfirmation {
            bundle: self.scope.bundle.clone(),
            product: self.scope.product.clone(),
            module: self.scope.module.clone(),
            target: self.scope.target.clone(),
            build_mode: self.scope.build_mode.clone(),
            categories: self.scope.categories.clone(),
            device_ids: self.scope.devices.iter().map(|d| d.id.clone()).collect(),
        })
    }
}

/// Issued only by [`CloudTestPreflight::confirmation`]; there is no public
/// constructor, so a start request cannot be formed without a ready review.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CloudTestConfirmation {
    bundle: String,
    product: String,
    module: String,
    target: String,
    build_mode: String,
    categories: Vec<AppAnalyzerCategory>,
    device_ids: Vec<String>,
}

impl CloudTestConfirmation {
    pub fn authorizes(&self, request: &CloudTestRequest, scope: &CloudTestScope) -> bool {
        self.bundle == scope.bundle
            && request.bundle_name.trim() == self.bundle
            && self.product == scope.product
            && request.product == self.product
            && self.module == scope.module
            && request.module_name == self.module
            && self.target == scope.target
            && request.target_name.trim() == self.target
            && self.build_mode == scope.build_mode
            && request.build_mode.trim() == self.build_mode
            && self.categories == scope.categories
            && canonical_categories(&request.categories) == self.categories
            && self.device_ids
                == scope
                    .devices
                    .iter()
                    .map(|device| device.id.clone())
                    .collect::<Vec<_>>()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CloudTestSubmission {
    pub bundle: String,
    pub product: String,
    pub module: String,
    pub build_mode: String,
    pub package: PathBuf,
    pub categories: Vec<AppAnalyzerCategory>,
    pub device_ids: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CloudTestProviderTask {
    pub id: String,
    pub status: CloudTestTaskStatus,
    pub message: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CloudTestTask {
    pub id: String,
    pub app_id: String,
    pub app_name: String,
    pub bundle: String,
    pub product: String,
    pub module: String,
    pub build_mode: String,
    pub package: PathBuf,
    pub categories: Vec<AppAnalyzerCategory>,
    pub devices: Vec<CloudTestDevice>,
    pub status: CloudTestTaskStatus,
    pub message: String,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ModuleInfo, ModuleKind, ModuleTargetInfo, ProductInfo};

    fn fixture_project(compatible_sdk: Option<&str>) -> ProjectInfo {
        ProjectInfo {
            arkui_x: None,
            name: "Demo".into(),
            root: PathBuf::from("demo"),
            bundle_name: Some("org.demo".into()),
            modules: vec![ModuleInfo {
                name: "entry".into(),
                kind: ModuleKind::Entry,
                root: PathBuf::from("demo/entry"),
                targets: vec![ModuleTargetInfo {
                    name: "default".into(),
                    apply_to_products: vec![],
                }],
                abilities: vec!["EntryAbility".into()],
                device_types: vec!["phone".into()],
            }],
            products: vec![ProductInfo {
                name: "default".into(),
                bundle_name: Some("org.demo".into()),
                compatible_sdk_version: compatible_sdk.map(str::to_owned),
                ..Default::default()
            }],
            build_modes: vec!["debug".into(), "release".into()],
        }
    }

    fn request() -> CloudTestRequest {
        CloudTestRequest {
            project_root: PathBuf::from("demo"),
            module_root: PathBuf::from("demo/entry"),
            module_name: "entry".into(),
            product: "default".into(),
            target_name: "default".into(),
            build_mode: "debug".into(),
            bundle_name: "org.demo".into(),
            categories: vec![
                AppAnalyzerCategory::Security,
                AppAnalyzerCategory::Ux,
                AppAnalyzerCategory::Ux,
            ],
            toolchain: ToolchainSettings::default(),
        }
    }

    fn device() -> CloudTestDevice {
        CloudTestDevice {
            id: "cloud-1".into(),
            name: "Cloud Mate".into(),
            api: Some(23),
            device_type: "phone".into(),
        }
    }

    fn ready() -> CloudTestState {
        CloudTestState::Ready {
            account: "Dev".into(),
            app: App {
                id: "app-1".into(),
                name: "Demo".into(),
                bundle: "org.demo".into(),
            },
            devices: vec![device()],
        }
    }

    #[test]
    fn scope_normalizes_categories_and_validates_project() {
        let project = fixture_project(Some("6.1.0(23)"));
        let scope = CloudTestScope::resolve(&project, &request()).unwrap();
        assert_eq!(
            scope.categories,
            vec![AppAnalyzerCategory::Ux, AppAnalyzerCategory::Security]
        );
        assert_eq!(scope.package, "APP");
        assert_eq!(scope.device_types, vec!["phone".to_owned()]);
        let mut unknown = request();
        unknown.product = "missing".into();
        assert!(CloudTestScope::resolve(&project, &unknown).is_err());
        let mut bundle = request();
        bundle.bundle_name.clear();
        assert!(CloudTestScope::resolve(&project, &bundle).is_err());
    }

    #[test]
    fn preflight_reports_each_state_and_blocks_unsupported_scopes() {
        let project = fixture_project(Some("6.1.0(23)"));
        let preflight = CloudTestPreflight::evaluate(&project, &request(), None).unwrap();
        assert_eq!(
            preflight.state,
            CloudTestState::Unavailable(CloudTestUnavailableReason::NotConfigured)
        );
        let preflight =
            CloudTestPreflight::evaluate(&project, &request(), Some(CloudTestState::SignedOut))
                .unwrap();
        assert_eq!(preflight.state, CloudTestState::SignedOut);
        let denied = CloudTestState::PermissionDenied(CloudTestPermissionIssue::AppNotRegistered {
            bundle: "org.demo".into(),
        });
        let preflight =
            CloudTestPreflight::evaluate(&project, &request(), Some(denied.clone())).unwrap();
        assert_eq!(preflight.state, denied);
        let preflight = CloudTestPreflight::evaluate(&project, &request(), Some(ready())).unwrap();
        assert!(matches!(preflight.state, CloudTestState::Ready { .. }));
        assert_eq!(preflight.scope.devices, vec![device()]);

        let new_sdk = fixture_project(Some("6.1.0(24)"));
        let preflight = CloudTestPreflight::evaluate(&new_sdk, &request(), Some(ready())).unwrap();
        assert_eq!(
            preflight.state,
            CloudTestState::Unavailable(CloudTestUnavailableReason::CompatibleSdkTooNew {
                version: "6.1.0(24)".into(),
                maximum: 23,
            })
        );
        assert!(preflight.confirmation().is_none());

        let mut no_checks = request();
        no_checks.categories.clear();
        let preflight = CloudTestPreflight::evaluate(&project, &no_checks, Some(ready())).unwrap();
        assert_eq!(
            preflight.state,
            CloudTestState::Unavailable(CloudTestUnavailableReason::NoChecks)
        );

        let mut mode = request();
        mode.build_mode = "preview".into();
        let preflight = CloudTestPreflight::evaluate(&project, &mode, Some(ready())).unwrap();
        assert_eq!(
            preflight.state,
            CloudTestState::Unavailable(CloudTestUnavailableReason::UnsupportedMode {
                mode: "preview".into(),
            })
        );

        let mut target = request();
        target.target_name = "missing".into();
        let preflight = CloudTestPreflight::evaluate(&project, &target, Some(ready())).unwrap();
        assert_eq!(
            preflight.state,
            CloudTestState::Unavailable(CloudTestUnavailableReason::InvalidTarget)
        );

        let empty = CloudTestState::Ready {
            account: "Dev".into(),
            app: App {
                id: "app-1".into(),
                name: "Demo".into(),
                bundle: "org.demo".into(),
            },
            devices: vec![],
        };
        let preflight = CloudTestPreflight::evaluate(&project, &request(), Some(empty)).unwrap();
        assert_eq!(
            preflight.state,
            CloudTestState::Unavailable(CloudTestUnavailableReason::NoDevices)
        );
    }

    #[test]
    fn confirmation_is_issued_only_for_ready_scopes_and_binds_the_request() {
        let project = fixture_project(Some("6.1.0(23)"));
        let preflight = CloudTestPreflight::evaluate(&project, &request(), Some(ready())).unwrap();
        let confirmation = preflight.confirmation().unwrap();
        assert!(confirmation.authorizes(&request(), &preflight.scope));
        let mut changed = request();
        changed.categories = vec![AppAnalyzerCategory::Ux];
        assert!(!confirmation.authorizes(&changed, &preflight.scope));
        let mut changed = request();
        changed.build_mode = "release".into();
        assert!(!confirmation.authorizes(&changed, &preflight.scope));

        let signed_out =
            CloudTestPreflight::evaluate(&project, &request(), Some(CloudTestState::SignedOut))
                .unwrap();
        assert!(signed_out.confirmation().is_none());
    }

    #[test]
    fn task_status_parses_wire_names_and_reports_terminal_states() {
        assert_eq!(
            CloudTestTaskStatus::parse("QUEUED"),
            Some(CloudTestTaskStatus::Queued)
        );
        assert_eq!(
            CloudTestTaskStatus::parse("in_progress"),
            Some(CloudTestTaskStatus::Running)
        );
        assert_eq!(
            CloudTestTaskStatus::parse("passed"),
            Some(CloudTestTaskStatus::Completed)
        );
        assert_eq!(
            CloudTestTaskStatus::parse("canceled"),
            Some(CloudTestTaskStatus::Cancelled)
        );
        assert_eq!(CloudTestTaskStatus::parse("mystery"), None);
        assert!(CloudTestTaskStatus::Completed.is_terminal());
        assert!(!CloudTestTaskStatus::Running.is_terminal());
    }
}
