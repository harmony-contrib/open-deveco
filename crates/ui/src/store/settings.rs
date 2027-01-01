use crate::i18n::{self, LanguageOption};
use crate::services::app_services;
use std::collections::{BTreeMap, BTreeSet};

use super::*;

pub(crate) mod assistant_draft {
    use super::*;
    use open_deveco_core::ai::{AiSettings, CredentialState, CredentialStatus, Provider};

    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub(crate) enum AssistantTransport {
        #[default]
        Off,
        Http,
        Stdio,
    }

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub(crate) enum HttpEndpointError {
        MissingUrl,
    }

    pub(crate) fn transport_of(config: &AiSettings) -> AssistantTransport {
        if !config.mcp_command.is_empty() {
            AssistantTransport::Stdio
        } else if !config.mcp_endpoint.is_empty() {
            AssistantTransport::Http
        } else {
            AssistantTransport::Off
        }
    }

    pub(crate) fn http_endpoint_value(
        transport: AssistantTransport,
        raw: &str,
    ) -> Result<String, HttpEndpointError> {
        if transport != AssistantTransport::Http {
            return Ok(String::new());
        }
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Err(HttpEndpointError::MissingUrl);
        }
        Ok(trimmed.to_owned())
    }

    pub(crate) fn rounds_text(config: &AiSettings) -> String {
        if config.max_turns == 0 {
            8
        } else {
            config.max_turns
        }
        .to_string()
    }

    pub(crate) fn credential_label(status: CredentialStatus) -> &'static str {
        match status {
            CredentialStatus::Empty => "ai.key_hint",
            CredentialStatus::Stored => "ai.key_stored",
            CredentialStatus::SessionOnly => "ai.key_session",
            CredentialStatus::Unavailable => "ai.key_unavailable",
        }
    }

    pub(crate) fn credential_notice(state: CredentialState) -> Option<String> {
        let mut warnings = Vec::new();
        for (name, status) in [("ai.key", state.api), ("ai.mcp_key", state.mcp)] {
            if matches!(
                status,
                CredentialStatus::SessionOnly | CredentialStatus::Unavailable
            ) {
                warnings.push(format!(
                    "{} · {}",
                    nsh_core::t!(name),
                    nsh_core::t!(credential_label(status))
                ));
            }
        }
        if state.cleanup_failed {
            warnings.push(nsh_core::t!("ai.key_cleanup"));
        }
        (!warnings.is_empty()).then(|| warnings.join(" · "))
    }

    #[derive(Clone, Debug, Default, PartialEq)]
    pub(crate) struct AssistantFormDraft {
        pub saved: AiSettings,
        pub credentials: CredentialState,
        pub base_rev: u64,
        pub synced_rev: u64,
        pub conflict: bool,
        pub enabled: bool,
        pub inline: bool,
        pub inline_saved: bool,
        pub provider: Provider,
        pub endpoint: String,
        pub model: String,
        pub completion: String,
        pub imports: bool,
        pub rounds: String,
        pub environment: String,
        pub servers: Vec<usize>,
        pub slots: [String; 8],
        pub key: String,
        pub rules: String,
        pub transport: AssistantTransport,
        pub mcp: String,
        pub header: String,
        pub mcp_key: String,
        pub command: String,
        pub arguments: String,
        pub status: String,
    }

    pub(crate) struct AssistantSubmission {
        pub previous: AiSettings,
        pub settings: AiSettings,
        pub secret: String,
        pub mcp_secret: String,
        pub suggestions: bool,
        pub expected_rev: u64,
    }

    impl AssistantFormDraft {
        pub(crate) fn new(config: &AiSettings, creds: CredentialState, rev: u64) -> Self {
            let inline_now =
                super::super::ai::chat().with_untracked(|c| c.inline) && config.enabled;
            let mut draft = Self {
                saved: config.clone(),
                credentials: creds,
                base_rev: rev,
                synced_rev: rev,
                conflict: false,
                inline: inline_now,
                inline_saved: inline_now,
                status: String::new(),
                ..Self::default()
            };
            draft.sync_config_fields(config);
            draft
        }

        pub(crate) fn from_service() -> Self {
            let service = app_services().ai;
            let config = service.as_ref().map(|s| s.settings()).unwrap_or_default();
            let creds = service
                .as_ref()
                .map(|s| s.credential_state())
                .unwrap_or_default();
            let rev = service.as_ref().map_or(0, |s| s.revision());
            Self::new(&config, creds, rev)
        }

        pub(crate) fn matches_saved(&self, rules_only: bool) -> bool {
            if rules_only {
                return self.rules == self.saved.instructions;
            }
            if !self.key.is_empty() || !self.mcp_key.is_empty() || self.inline != self.inline_saved
            {
                return false;
            }
            let s = &self.saved;
            let json_eq = |raw: &str, value: serde_json::Value| {
                let expected = value.to_string();
                raw == expected
            };
            let count = s.mcp_servers.len().min(8);
            let servers_match = self.servers.len() == count
                && self.servers.iter().enumerate().all(|(idx, &slot_idx)| {
                    json_eq(&self.slots[slot_idx], serde_json::json!(s.mcp_servers[idx]))
                });
            servers_match
                && self.enabled == s.enabled
                && self.provider == s.provider
                && self.endpoint == s.endpoint
                && self.model == s.model
                && self.completion == s.completion_model
                && self.imports == s.completion_imports
                && self.rounds == rounds_text(s)
                && self.rules == s.instructions
                && self.transport == transport_of(s)
                && self.mcp == s.mcp_endpoint
                && self.header == s.mcp_header
                && self.command == s.mcp_command
                && json_eq(&self.arguments, serde_json::Value::from(s.mcp_args.clone()))
                && json_eq(
                    &self.environment,
                    serde_json::Value::from(s.mcp_env.clone()),
                )
        }

        pub(crate) fn sync_config_fields(&mut self, config: &AiSettings) {
            self.enabled = config.enabled;
            self.provider = config.provider;
            self.endpoint.clone_from(&config.endpoint);
            self.model.clone_from(&config.model);
            self.completion.clone_from(&config.completion_model);
            self.imports = config.completion_imports;
            self.rounds = rounds_text(config);
            self.environment = serde_json::Value::from(config.mcp_env.clone()).to_string();
            self.servers = (0..config.mcp_servers.len().min(8)).collect();
            for (i, slot) in self.slots.iter_mut().enumerate() {
                *slot = config
                    .mcp_servers
                    .get(i)
                    .map(|s| serde_json::json!(s).to_string())
                    .unwrap_or_default();
            }
            self.key.clear();
            self.rules.clone_from(&config.instructions);
            self.transport = transport_of(config);
            self.mcp.clone_from(&config.mcp_endpoint);
            self.header.clone_from(&config.mcp_header);
            self.mcp_key.clear();
            self.command.clone_from(&config.mcp_command);
            self.arguments = serde_json::Value::from(config.mcp_args.clone()).to_string();
        }

        pub(crate) fn apply_remote(
            &mut self,
            config: &AiSettings,
            creds: CredentialState,
            rev: u64,
        ) {
            self.saved = config.clone();
            self.credentials = creds;
            self.base_rev = rev;
            self.synced_rev = rev;
            self.conflict = false;
            let inline_now =
                super::super::ai::chat().with_untracked(|c| c.inline) && config.enabled;
            self.inline = inline_now;
            self.inline_saved = inline_now;
            self.sync_config_fields(config);
            self.status.clear();
        }

        pub(crate) fn apply_saved(
            &mut self,
            config: AiSettings,
            creds: CredentialState,
            rev: u64,
            effective_inline: bool,
        ) {
            self.sync_config_fields(&config);
            self.saved = config;
            self.credentials = creds;
            self.base_rev = rev;
            self.synced_rev = rev;
            self.conflict = false;
            self.inline = effective_inline;
            self.inline_saved = effective_inline;
        }

        pub(crate) fn apply_conflict(
            &mut self,
            config: AiSettings,
            creds: CredentialState,
            rev: u64,
        ) {
            self.saved = config;
            self.credentials = creds;
            self.synced_rev = rev;
            self.conflict = true;
        }

        pub(crate) fn revert(&mut self) {
            let config = self.saved.clone();
            self.sync_config_fields(&config);
            self.inline = self.inline_saved;
            self.status.clear();
        }

        pub(crate) fn reload_latest(&mut self) {
            let Some(service) = app_services().ai else {
                self.status = nsh_core::t!("ai.unavailable");
                return;
            };
            let rev = service.revision();
            let config = service.settings();
            let creds = service.credential_state();
            self.apply_remote(&config, creds, rev);
        }

        pub(crate) fn build_submission(&self) -> Result<AssistantSubmission, String> {
            let mode = self.transport;
            let http = mode == AssistantTransport::Http;
            let stdio = mode == AssistantTransport::Stdio;
            let mcp_endpoint = match http_endpoint_value(mode, &self.mcp) {
                Ok(value) => value,
                Err(HttpEndpointError::MissingUrl) => {
                    return Err(nsh_core::t!("ai.mcp_url_required"));
                }
            };
            let mut mcp_args = Vec::new();
            if stdio {
                if self.command.trim().is_empty() {
                    return Err(nsh_core::t!("ai.mcp_command"));
                }
                if !self.arguments.trim().is_empty() {
                    let Ok(args) = serde_json::from_str::<Vec<String>>(&self.arguments) else {
                        return Err(nsh_core::t!("ai.mcp_args_invalid"));
                    };
                    mcp_args = args;
                }
            }
            let Ok(max_turns @ 1..=32) = self.rounds.trim().parse::<usize>() else {
                return Err(nsh_core::t!("ai.max_turns"));
            };
            let Ok(mcp_servers) = self
                .servers
                .iter()
                .map(|&i| serde_json::from_str(&self.slots[i]))
                .collect::<Result<Vec<_>, _>>()
            else {
                return Err(nsh_core::t!("ai.mcp_servers_hint"));
            };
            let mcp_env = if stdio {
                let Ok(env) = serde_json::from_str(&self.environment) else {
                    return Err(nsh_core::t!("ai.mcp_env"));
                };
                env
            } else {
                Vec::new()
            };
            let settings = AiSettings {
                max_turns,
                completion_model: self.completion.clone(),
                completion_imports: self.imports,
                mcp_servers,
                mcp_env,
                enabled: self.enabled,
                provider: self.provider,
                endpoint: self.endpoint.clone(),
                model: self.model.clone(),
                mcp_endpoint,
                mcp_header: if http {
                    self.header.trim().to_owned()
                } else {
                    String::new()
                },
                mcp_command: if stdio {
                    self.command.trim().to_owned()
                } else {
                    String::new()
                },
                mcp_args,
                instructions: self.rules.clone(),
                prompt_templates: self.saved.prompt_templates.clone(),
                trusted_plugin_mcp: app_services()
                    .ai
                    .map(|service| service.settings().trusted_plugin_mcp)
                    .unwrap_or_else(|| self.saved.trusted_plugin_mcp.clone()),
            };
            let mcp_secret = if http {
                self.mcp_key.clone()
            } else {
                String::new()
            };
            let suggestions = settings.enabled && self.inline;
            Ok(AssistantSubmission {
                previous: self.saved.clone(),
                settings,
                secret: self.key.clone(),
                mcp_secret,
                suggestions,
                expected_rev: self.base_rev,
            })
        }
    }

    #[derive(Default)]
    struct Initialized(bool);

    fn initialized() -> Signal<Initialized> {
        crate::projects::local::<Initialized>()
    }

    pub(crate) fn draft_signal() -> Signal<AssistantFormDraft> {
        crate::projects::local::<AssistantFormDraft>()
    }

    pub(crate) fn begin() {
        draft_signal().set(AssistantFormDraft::from_service());
        initialized().set(Initialized(true));
    }

    pub(crate) fn ensure() -> Signal<AssistantFormDraft> {
        if !initialized().with_untracked(|state| state.0) {
            begin();
        }
        draft_signal()
    }

    pub(crate) fn discard() {
        initialized().set(Initialized(false));
        draft_signal().set(AssistantFormDraft::default());
    }

    pub(crate) fn revert() {
        if !initialized().with(|state| state.0) {
            return;
        }
        draft_signal().update(|draft| draft.revert());
    }

    pub(crate) fn changed() -> bool {
        if !initialized().with(|state| state.0) {
            return false;
        }
        draft_signal().with(|draft| !draft.matches_saved(false))
    }

    pub(super) fn prepare() -> open_deveco_core::CoreResult<Option<AssistantSubmission>> {
        if !changed() {
            return Ok(None);
        }
        if app_services().ai.is_none() {
            let msg = nsh_core::t!("ai.unavailable");
            draft_signal().update(|d| d.status.clone_from(&msg));
            return Err(open_deveco_core::CoreError::InvalidInput(msg));
        }
        let submission = draft_signal()
            .with_untracked(AssistantFormDraft::build_submission)
            .map_err(|msg| {
                draft_signal().update(|d| d.status.clone_from(&msg));
                open_deveco_core::CoreError::InvalidInput(msg)
            })?;
        Ok(Some(submission))
    }

    pub(super) fn commit(submission: AssistantSubmission) -> open_deveco_core::CoreResult<()> {
        let Some(service) = app_services().ai else {
            let msg = nsh_core::t!("ai.unavailable");
            draft_signal().update(|d| d.status.clone_from(&msg));
            return Err(open_deveco_core::CoreError::InvalidInput(msg));
        };
        let saved_ok = service
            .configure_checked(
                submission.expected_rev,
                submission.settings,
                submission.secret,
                submission.mcp_secret,
            )
            .inspect_err(|err| {
                let text = err.to_string();
                draft_signal().update(|d| d.status = text);
            })?;
        let revision = service.revision();
        let creds = service.credential_state();
        let config = service.settings();
        if !saved_ok {
            let msg = nsh_core::t!("ai.config_conflict");
            draft_signal().update(|d| {
                d.apply_conflict(config, creds, revision);
                d.status.clone_from(&msg);
            });
            super::super::ai::sync_settings_revision();
            return Err(open_deveco_core::CoreError::InvalidInput(msg));
        }
        let previous = submission.previous;
        let reset = (previous.enabled && !config.enabled)
            || previous.provider != config.provider
            || previous.endpoint.trim_end_matches('/')
                != config.endpoint.trim().trim_end_matches('/');
        let effective_inline = config.enabled && submission.suggestions;
        let warning = credential_notice(creds);
        let status_text = warning.clone().unwrap_or_else(|| nsh_core::t!("ai.saved"));
        draft_signal().update(|d| {
            d.apply_saved(config, creds, revision, effective_inline);
            d.status = status_text;
        });
        if reset {
            super::super::ai::history::save();
        }
        super::super::ai::configured(reset, effective_inline);
        if let Some(message) = warning {
            super::super::set_status_custom(message.clone());
            super::super::ai::error(&message);
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ToolchainField {
    ArkUiXSdkPath,
    ArkUiXAcePath,
    ArkUiXAndroidSdkPath,
    ArkUiXAdbPath,
    ArkUiXXcodePath,
    ArkUiXXcrunPath,
    SdkPath,
    ArkdownPath,
    OhpmPath,
    BuildBackend,
    HvigorwPath,
    DisableHvigorDaemon,
    DisableBuildCache,
    BuildJobs,
    HdcPath,
    NodePath,
    JavaHome,
    CargoHome,
    CangjieHome,
    NativeProfile,
    NativeWorkspace,
    Cmake,
    Clangd,
    NdkPath,
    PreviewerPath,
}

fn merge_toolchain_value<T: Clone + PartialEq>(
    draft: &mut T,
    base: &mut T,
    latest: &T,
    field: ToolchainField,
    conflicts: &mut Vec<ToolchainField>,
) {
    let local_changed = *draft != *base;
    let remote_changed = *latest != *base;
    if !local_changed {
        draft.clone_from(latest);
        base.clone_from(latest);
    } else if remote_changed && *draft == *latest {
        base.clone_from(latest);
    } else if remote_changed {
        conflicts.push(field);
    }
}

/// Merge saved toolchain fields into a draft per field. Clean fields follow
/// `latest`; locally edited fields stay in `draft` and conflicting fields are
/// reported without changing either side. `base` advances with clean fields.
pub(crate) fn merge_toolchain(
    draft: &mut ToolchainSettings,
    base: &mut ToolchainSettings,
    latest: &ToolchainSettings,
) -> Vec<ToolchainField> {
    let mut conflicts = Vec::new();
    // ArkUI-X paths are edited on their own page and must not erase each other.
    macro_rules! merge_arkui {
        ($field:ident, $variant:ident) => {
            merge_toolchain_value(
                &mut draft.arkui_x.$field,
                &mut base.arkui_x.$field,
                &latest.arkui_x.$field,
                ToolchainField::$variant,
                &mut conflicts,
            );
        };
    }
    merge_arkui!(sdk_path, ArkUiXSdkPath);
    merge_arkui!(ace_path, ArkUiXAcePath);
    merge_arkui!(android_sdk_path, ArkUiXAndroidSdkPath);
    merge_arkui!(adb_path, ArkUiXAdbPath);
    merge_arkui!(xcode_path, ArkUiXXcodePath);
    merge_arkui!(xcrun_path, ArkUiXXcrunPath);
    macro_rules! merge_flat {
        ($($field:ident => $variant:ident),+ $(,)?) => {
            $(
                merge_toolchain_value(
                    &mut draft.$field,
                    &mut base.$field,
                    &latest.$field,
                    ToolchainField::$variant,
                    &mut conflicts,
                );
            )+
        };
    }
    merge_flat!(
        sdk_path => SdkPath,
        arkdown_path => ArkdownPath,
        ohpm_path => OhpmPath,
        build_backend => BuildBackend,
        hvigorw_path => HvigorwPath,
        disable_hvigor_daemon => DisableHvigorDaemon,
        disable_build_cache => DisableBuildCache,
        build_jobs => BuildJobs,
        hdc_path => HdcPath,
        node_path => NodePath,
        java_home => JavaHome,
        cargo_home => CargoHome,
        cangjie_home => CangjieHome,
        native_profile => NativeProfile,
        native_workspace => NativeWorkspace,
        cmake => Cmake,
        clangd => Clangd,
        ndk_path => NdkPath,
        previewer_path => PreviewerPath,
    );
    conflicts
}

fn mark_toolchain_conflict<T: PartialEq>(
    draft: &T,
    base: &T,
    latest: &T,
    field: ToolchainField,
    conflicts: &mut Vec<ToolchainField>,
) {
    if draft != base && latest != base && draft != latest {
        conflicts.push(field);
    }
}

fn toolchain_conflicts(
    draft: &ToolchainSettings,
    base: &ToolchainSettings,
    latest: &ToolchainSettings,
) -> Vec<ToolchainField> {
    let mut conflicts = Vec::new();
    macro_rules! check_arkui {
        ($field:ident, $variant:ident) => {
            mark_toolchain_conflict(
                &draft.arkui_x.$field,
                &base.arkui_x.$field,
                &latest.arkui_x.$field,
                ToolchainField::$variant,
                &mut conflicts,
            );
        };
    }
    check_arkui!(sdk_path, ArkUiXSdkPath);
    check_arkui!(ace_path, ArkUiXAcePath);
    check_arkui!(android_sdk_path, ArkUiXAndroidSdkPath);
    check_arkui!(adb_path, ArkUiXAdbPath);
    check_arkui!(xcode_path, ArkUiXXcodePath);
    check_arkui!(xcrun_path, ArkUiXXcrunPath);
    macro_rules! check_flat {
        ($($field:ident => $variant:ident),+ $(,)?) => {
            $(
                mark_toolchain_conflict(
                    &draft.$field,
                    &base.$field,
                    &latest.$field,
                    ToolchainField::$variant,
                    &mut conflicts,
                );
            )+
        };
    }
    check_flat!(
        sdk_path => SdkPath,
        arkdown_path => ArkdownPath,
        ohpm_path => OhpmPath,
        build_backend => BuildBackend,
        hvigorw_path => HvigorwPath,
        disable_hvigor_daemon => DisableHvigorDaemon,
        disable_build_cache => DisableBuildCache,
        build_jobs => BuildJobs,
        hdc_path => HdcPath,
        node_path => NodePath,
        java_home => JavaHome,
        cargo_home => CargoHome,
        cangjie_home => CangjieHome,
        native_profile => NativeProfile,
        native_workspace => NativeWorkspace,
        cmake => Cmake,
        clangd => Clangd,
        ndk_path => NdkPath,
        previewer_path => PreviewerPath,
    );
    conflicts
}

fn copy_toolchain_field(
    source: &ToolchainSettings,
    target: &mut ToolchainSettings,
    field: ToolchainField,
) {
    match field {
        ToolchainField::ArkUiXSdkPath => {
            target.arkui_x.sdk_path.clone_from(&source.arkui_x.sdk_path)
        }
        ToolchainField::ArkUiXAcePath => {
            target.arkui_x.ace_path.clone_from(&source.arkui_x.ace_path)
        }
        ToolchainField::ArkUiXAndroidSdkPath => target
            .arkui_x
            .android_sdk_path
            .clone_from(&source.arkui_x.android_sdk_path),
        ToolchainField::ArkUiXAdbPath => {
            target.arkui_x.adb_path.clone_from(&source.arkui_x.adb_path)
        }
        ToolchainField::ArkUiXXcodePath => target
            .arkui_x
            .xcode_path
            .clone_from(&source.arkui_x.xcode_path),
        ToolchainField::ArkUiXXcrunPath => target
            .arkui_x
            .xcrun_path
            .clone_from(&source.arkui_x.xcrun_path),
        ToolchainField::SdkPath => target.sdk_path.clone_from(&source.sdk_path),
        ToolchainField::ArkdownPath => target.arkdown_path.clone_from(&source.arkdown_path),
        ToolchainField::OhpmPath => target.ohpm_path.clone_from(&source.ohpm_path),
        ToolchainField::BuildBackend => target.build_backend = source.build_backend,
        ToolchainField::HvigorwPath => target.hvigorw_path.clone_from(&source.hvigorw_path),
        ToolchainField::DisableHvigorDaemon => {
            target.disable_hvigor_daemon = source.disable_hvigor_daemon;
        }
        ToolchainField::DisableBuildCache => {
            target.disable_build_cache = source.disable_build_cache;
        }
        ToolchainField::BuildJobs => target.build_jobs = source.build_jobs,
        ToolchainField::HdcPath => target.hdc_path.clone_from(&source.hdc_path),
        ToolchainField::NodePath => target.node_path.clone_from(&source.node_path),
        ToolchainField::JavaHome => target.java_home.clone_from(&source.java_home),
        ToolchainField::CargoHome => target.cargo_home.clone_from(&source.cargo_home),
        ToolchainField::CangjieHome => target.cangjie_home.clone_from(&source.cangjie_home),
        ToolchainField::NativeProfile => {
            target.native_profile.clone_from(&source.native_profile);
        }
        ToolchainField::NativeWorkspace => {
            target.native_workspace.clone_from(&source.native_workspace);
        }
        ToolchainField::Cmake => target.cmake.clone_from(&source.cmake),
        ToolchainField::Clangd => target.clangd.clone_from(&source.clangd),
        ToolchainField::NdkPath => target.ndk_path.clone_from(&source.ndk_path),
        ToolchainField::PreviewerPath => {
            target.previewer_path.clone_from(&source.previewer_path);
        }
    }
}

/// Combine the latest persisted database snapshot with this window's
/// synchronized state. Fields that were never persisted (for example
/// auto-detected defaults) keep their in-memory value; real external writes
/// replace fields that differ from both the state and the last DB snapshot.
fn effective_latest_toolchain(
    db: &ToolchainSettings,
    saved: &ToolchainSettings,
    persisted: &ToolchainSettings,
) -> ToolchainSettings {
    let mut latest = saved.clone();
    macro_rules! pick_arkui {
        ($field:ident) => {
            if db.arkui_x.$field != persisted.arkui_x.$field
                && db.arkui_x.$field != saved.arkui_x.$field
            {
                latest.arkui_x.$field.clone_from(&db.arkui_x.$field);
            }
        };
    }
    pick_arkui!(sdk_path);
    pick_arkui!(ace_path);
    pick_arkui!(android_sdk_path);
    pick_arkui!(adb_path);
    pick_arkui!(xcode_path);
    pick_arkui!(xcrun_path);
    macro_rules! pick_flat {
        ($($field:ident),+ $(,)?) => {
            $(
                if db.$field != persisted.$field && db.$field != saved.$field {
                    latest.$field.clone_from(&db.$field);
                }
            )+
        };
    }
    pick_flat!(
        sdk_path,
        arkdown_path,
        ohpm_path,
        build_backend,
        hvigorw_path,
        disable_hvigor_daemon,
        disable_build_cache,
        build_jobs,
        hdc_path,
        node_path,
        java_home,
        cargo_home,
        cangjie_home,
        native_profile,
        native_workspace,
        cmake,
        clangd,
        ndk_path,
        previewer_path,
    );
    latest
}

fn update_remote_toolchain(s: &mut IdeState, incoming: &ToolchainSettings) {
    merge_toolchain(&mut s.toolchain_draft, &mut s.toolchain_base, incoming);
    s.toolchain = incoming.clone();
}

/// Whether local edits conflict with a toolchain value saved from another
/// window. The caller must resolve the conflict before applying.
pub(crate) fn toolchain_has_conflict() -> bool {
    state().with(|s| {
        !toolchain_conflicts(&s.toolchain_draft, &s.toolchain_base, &s.toolchain).is_empty()
    })
}

pub(crate) fn resolve_toolchain_conflict_keep_saved() {
    state().update(|s| {
        let latest = s.toolchain.clone();
        let conflicts = toolchain_conflicts(&s.toolchain_draft, &s.toolchain_base, &latest);
        for field in conflicts {
            copy_toolchain_field(&latest, &mut s.toolchain_draft, field);
            copy_toolchain_field(&latest, &mut s.toolchain_base, field);
        }
    });
}

pub(crate) fn resolve_toolchain_conflict_keep_local() {
    state().update(|s| {
        let latest = s.toolchain.clone();
        let conflicts = toolchain_conflicts(&s.toolchain_draft, &s.toolchain_base, &latest);
        for field in conflicts {
            copy_toolchain_field(&latest, &mut s.toolchain_base, field);
        }
    });
}

#[cfg(test)]
pub(crate) fn test_seed_toolchain(saved: ToolchainSettings) {
    state().update(|s| {
        s.show_settings_modal = false;
        s.preference_error = None;
        s.toolchain = saved.clone();
        s.toolchain_draft = saved.clone();
        s.toolchain_base = saved;
        s.toolchain_persisted = ToolchainSettings::default();
    });
}

#[cfg(test)]
pub(crate) fn seed_preferences_for_test(prefs: open_deveco_core::IdePreferences) {
    let _ = app_services().project.save_preferences(&prefs);
    state().update(|s| {
        s.preferences = prefs.clone();
        s.pref_draft = prefs.clone();
        s.pref_persisted = prefs;
        s.preference_error = None;
        s.show_settings_modal = false;
    });
}

#[cfg(test)]
pub(crate) fn test_sync_toolchain_merge(incoming: ToolchainSettings) {
    state().update(|s| update_remote_toolchain(s, &incoming));
}

#[cfg(test)]
fn test_sync_preferences_merge(incoming: IdePreferences) {
    let file_types_changed = state().with_untracked(|s| {
        s.preferences.editor_options.file_types != incoming.editor_options.file_types
    });
    state().update(|s| update_remote_preferences(s, &incoming));
    if file_types_changed {
        super::editor::refresh_file_type_languages();
    }
}

pub fn ui_language() -> LanguageOption {
    if nsh_core::element::try_os().is_none() {
        return LanguageOption::ZhCn;
    }
    state().with(|s| s.ui_language)
}

pub fn set_ui_language(lang: LanguageOption) {
    i18n::apply_locale(lang);
    let _ = app_services().project.save_ui_locale(Some(lang.tag()));
    log::info!("Switched UI language to {}", lang.tag());
    state().update(|s| {
        s.ui_language = lang;
        s.status_message = StatusText::Key("status.language_switched");
    });
    sync_settings();
}

pub fn log_level() -> LogRecordLevel {
    state().with(|s| s.log_level)
}

pub fn log_dir_summary() -> SharedString {
    let dir = app_services().log.log_dir();
    format!(
        "{}{}",
        nsh_core::t!("welcome.log_dir_prefix"),
        dir.display()
    )
    .into()
}

pub fn set_log_level(level: LogRecordLevel) {
    let services = app_services();
    services.log.set_level(level);
    if let Err(err) = services.project.save_log_level(level) {
        log::error!("Failed to persist log level '{}': {err}", level.as_str());
    } else {
        log::info!("Switched log level mode to {}", level.as_str());
    }
    state().update(|s| {
        s.log_level = level;
        s.status_message = StatusText::Key("status.log_level_switched");
        let label = match level {
            LogRecordLevel::Error => "welcome.log_error",
            LogRecordLevel::Warning => "welcome.log_warning",
            LogRecordLevel::Info => "welcome.log_info",
        };
        push_log(
            s,
            format!(
                "[log] {}: {}",
                s.status_message.resolve(),
                nsh_core::t!(label)
            ),
        );
    });
    sync_settings();
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingsPage {
    Tools,
    Mcp,
    Exposed,
    Assistant,
    ArkUiX,
    Appearance,
    Keymap,
    Plugins,
    PluginConfig,
    Toolchains,
    Sdk,
    Logging,
    System,
    Updates,
    Editor,
    EditorGeneral,
    AutoImport,
    Folding,
    SmartKeys,
    EditorTabs,
    ColorScheme,
    LiveTemplates,
    FileTemplates,
    Todo,
    Debugger,
    Ohpm,
    ExternalTools,
    GraphicsProfiler,
    Hvigor,
    AutoSync,
    Font,
    CodeStyle,
    Inspections,
    Languages,
    Git,
    Terminal,
    ActionsOnSave,
    Network,
    Build,
    FileTypes,
    FileEncodings,
    InlayHints,
    HotReload,
    Clangd,
    MemorySettings,
}

/// One entry in the settings window back/forward history, including the
/// dynamic plugin settings target (plugin ID and optional Configurable section)
/// and the global search query active when the page was recorded.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct SettingsLocation {
    page: SettingsPage,
    plugin: Option<String>,
    section: Option<String>,
    query: String,
    /// False for automatic search/filter selections that can be rolled back
    /// to the manually selected page when all filters are cleared.
    manual: bool,
}

impl SettingsLocation {
    pub(super) fn page(page: SettingsPage) -> Self {
        Self {
            page,
            plugin: None,
            section: None,
            query: String::new(),
            manual: true,
        }
    }
}

fn target_matches(a: &SettingsLocation, b: &SettingsLocation) -> bool {
    a.page == b.page && a.plugin == b.plugin && a.section == b.section
}

pub fn settings_page() -> SettingsPage {
    state().with(|s| s.settings_page)
}

/// Whether the settings sidebar is restricted to pages with draft changes.
pub fn settings_modified_only() -> bool {
    state().with(|s| s.settings_modified_only)
}

/// Toggle the modified-only filter. Turning it off restores the manually
/// selected page when no other filter remains active.
pub fn set_settings_modified_only(modified_only: bool) {
    state().update(|s| {
        s.settings_modified_only = modified_only;
        if !modified_only && s.settings_query.trim().is_empty() {
            restore_manual_page(s);
        }
    });
}

/// Turn off the modified-only filter without changing the selected page.
/// Used when history navigation restores a page this filter would hide.
pub fn clear_settings_modified_filter() {
    state().update(|s| s.settings_modified_only = false);
}

/// Clear both the search query and the modified-only filter, restoring the
/// page the user selected before filtering and its untouched drafts.
pub fn clear_settings_filters() {
    state().update(|s| {
        s.settings_query.clear();
        s.settings_modified_only = false;
        restore_manual_page(s);
    });
}

/// Current global search query of the Settings window. It lives in the store
/// so back/forward entries can restore or discard it together with their page.
pub fn settings_query() -> String {
    state().with(|s| s.settings_query.clone())
}

/// Whether the current history location was selected manually instead of by
/// filtering or automatic search.
pub fn settings_current_location_is_manual() -> bool {
    state().with(|s| {
        s.settings_history
            .get(s.settings_history_pos)
            .is_none_or(|entry| entry.manual)
    })
}

/// Update the global search query. Clearing the field ends the active search
/// session and restores the previously selected manual page when no other
/// filter remains active.
pub fn set_settings_query(query: String) {
    state().update(|s| {
        s.settings_query = query;
        if s.settings_query.trim().is_empty() {
            if let Some(entry) = s.settings_history.get_mut(s.settings_history_pos) {
                entry.query.clear();
            }
            if !s.settings_modified_only {
                restore_manual_page(s);
            } else {
                s.settings_search_active = current_entry_auto(s);
            }
        } else if s.settings_search_active
            && let Some(entry) = s.settings_history.get_mut(s.settings_history_pos)
        {
            entry.query = s.settings_query.clone();
        }
    });
}

/// Whether the Font page's Typography Settings section is expanded. The state
/// belongs to the settings window rather than the page body, so back/forward
/// navigation and page switches preserve it until the window closes.
pub fn font_typography_expanded() -> bool {
    state().with(|s| s.font_typography_expanded)
}

pub fn toggle_font_typography_expanded() {
    state().update(|s| s.font_typography_expanded = !s.font_typography_expanded);
}

pub fn plugin_settings_target() -> (Option<String>, Option<String>) {
    state().with(|s| {
        (
            s.plugin_settings_plugin.clone(),
            s.plugin_settings_section.clone(),
        )
    })
}

fn current_target_matches(s: &IdeState, location: &SettingsLocation) -> bool {
    s.settings_page == location.page
        && s.plugin_settings_plugin == location.plugin
        && s.plugin_settings_section == location.section
}

fn current_entry_auto(s: &IdeState) -> bool {
    s.settings_history
        .get(s.settings_history_pos)
        .is_some_and(|entry| !entry.manual)
}

fn apply_target(s: &mut IdeState, location: &SettingsLocation) {
    s.settings_page = location.page;
    s.plugin_settings_plugin = location.plugin.clone();
    s.plugin_settings_section = location.section.clone();
}

fn apply_location(s: &mut IdeState, location: SettingsLocation) {
    let manual = location.manual;
    apply_target(s, &location);
    s.settings_query = location.query.clone();
    s.settings_search_active = !manual;
    if manual {
        let manual = SettingsLocation {
            query: String::new(),
            ..location
        };
        s.settings_manual_location = Some(manual);
    }
}

/// Restore the manually selected page once search and the modified-only
/// filter are both inactive. Automatic history entries are replaced or rolled
/// back so clearing a filter does not leave a stale search page behind.
fn restore_manual_page(s: &mut IdeState) {
    if !s.settings_query.trim().is_empty() || s.settings_modified_only {
        return;
    }
    if let Some(entry) = s.settings_history.get_mut(s.settings_history_pos) {
        entry.query.clear();
    }
    let Some(manual) = s.settings_manual_location.clone() else {
        s.settings_search_active = false;
        return;
    };
    if current_entry_auto(s) {
        let previous_matches = s.settings_history_pos > 0
            && s.settings_history
                .get(s.settings_history_pos - 1)
                .is_some_and(|prev| prev.manual && target_matches(prev, &manual));
        if previous_matches {
            let pos = s.settings_history_pos - 1;
            s.settings_history.truncate(pos + 1);
            s.settings_history_pos = pos;
        } else {
            let pos = s.settings_history_pos;
            s.settings_history.truncate(pos + 1);
            s.settings_history[pos] = manual.clone();
        }
    }
    apply_target(s, &manual);
    s.settings_search_active = false;
}

pub fn select_settings_page(page: SettingsPage) {
    select_location(SettingsLocation::page(page));
}

/// Select a plugin's dedicated Configurable page. `section` narrows the page
/// to one registered section node in the Settings tree.
pub fn select_plugin_settings(plugin: impl Into<String>, section: Option<String>) {
    select_location(SettingsLocation {
        page: SettingsPage::PluginConfig,
        plugin: Some(plugin.into()),
        section,
        query: String::new(),
        manual: true,
    });
}

fn select_location(mut location: SettingsLocation) {
    let was_closed = !show_settings_modal();
    if was_closed {
        quality_settings::begin();
        pending().set(Pending::default());
        assistant_draft::begin();
    }
    let page = location.page;
    state().update(|s| {
        if was_closed {
            s.toolchain_draft = s.toolchain.clone();
            s.toolchain_base = s.toolchain.clone();
            s.pref_draft = s.preferences.clone();
            s.memory_draft = MemoryDraft::from_settings(&s.preferences.developer_tools.memory);
            s.preference_error = None;
            location.query.clear();
            location.manual = true;
            s.settings_query.clear();
            s.settings_search_active = false;
            s.settings_modified_only = false;
            s.settings_manual_location = Some(location.clone());
            s.settings_history = vec![location.clone()];
            s.settings_history_pos = 0;
            s.font_typography_expanded = false;
        } else {
            location.query = s.settings_query.clone();
            location.manual = true;
            if !current_target_matches(s, &location) {
                if s.settings_history_pos + 1 < s.settings_history.len() {
                    s.settings_history.truncate(s.settings_history_pos + 1);
                }
                s.settings_history.push(location.clone());
                s.settings_history_pos = s.settings_history.len() - 1;
            } else if let Some(entry) = s.settings_history.get_mut(s.settings_history_pos) {
                entry.query = location.query.clone();
                entry.manual = true;
            }
            s.settings_manual_location = Some(SettingsLocation {
                query: String::new(),
                ..location.clone()
            });
            s.settings_search_active = false;
        }
        apply_target(s, &location);
        s.show_settings_modal = true;
    });
    if page == SettingsPage::Sdk {
        super::sdk::load_sdk_config(was_closed);
        super::sdk::refresh_sdk_installed();
    }
}

/// Auto-select the page matched by the global search query or the
/// modified-only filter. All automatic selections collapse into a single
/// history entry so Back/Forward and clearing filters can restore the page
/// that was manually selected before filtering.
pub fn select_settings_search_page(page: SettingsPage) {
    if !show_settings_modal() {
        select_location(SettingsLocation::page(page));
        return;
    }
    state().update(|s| {
        let same_page = s.settings_page == page
            && s.plugin_settings_plugin.is_none()
            && s.plugin_settings_section.is_none();
        if same_page {
            if s.settings_search_active
                && let Some(entry) = s.settings_history.get_mut(s.settings_history_pos)
            {
                entry.query = s.settings_query.clone();
                entry.manual = false;
            }
            return;
        }
        if s.settings_search_active {
            if let Some(entry) = s.settings_history.get_mut(s.settings_history_pos) {
                entry.page = page;
                entry.plugin = None;
                entry.section = None;
                entry.query = s.settings_query.clone();
                entry.manual = false;
            }
        } else {
            if s.settings_history_pos + 1 < s.settings_history.len() {
                s.settings_history.truncate(s.settings_history_pos + 1);
            }
            s.settings_history.push(SettingsLocation {
                page,
                plugin: None,
                section: None,
                query: s.settings_query.clone(),
                manual: false,
            });
            s.settings_history_pos = s.settings_history.len() - 1;
            s.settings_search_active = true;
        }
        s.settings_page = page;
        s.plugin_settings_plugin = None;
        s.plugin_settings_section = None;
    });
    if page == SettingsPage::Sdk {
        super::sdk::load_sdk_config(false);
        super::sdk::refresh_sdk_installed();
    }
}

pub fn settings_can_back() -> bool {
    state().with(|s| s.settings_history_pos > 0)
}

pub fn settings_can_forward() -> bool {
    state().with(|s| s.settings_history_pos + 1 < s.settings_history.len())
}

pub fn settings_back() {
    let target = state().with_untracked(|s| {
        if s.settings_history_pos > 0 {
            Some(s.settings_history_pos - 1)
        } else {
            None
        }
    });
    if let Some(pos) = target {
        let location = state().with_untracked(|s| s.settings_history[pos].clone());
        state().update(|s| {
            s.settings_history_pos = pos;
            apply_location(s, location.clone());
        });
        if location.page == SettingsPage::Sdk {
            super::sdk::load_sdk_config(false);
        }
    }
}

pub fn settings_forward() {
    let target = state().with_untracked(|s| {
        if s.settings_history_pos + 1 < s.settings_history.len() {
            Some(s.settings_history_pos + 1)
        } else {
            None
        }
    });
    if let Some(pos) = target {
        let location = state().with_untracked(|s| s.settings_history[pos].clone());
        state().update(|s| {
            s.settings_history_pos = pos;
            apply_location(s, location.clone());
        });
        if location.page == SettingsPage::Sdk {
            super::sdk::load_sdk_config(false);
        }
    }
}

fn maintenance_modified(
    page: SettingsPage,
    draft: &open_deveco_core::MaintenanceSettings,
    saved: &open_deveco_core::MaintenanceSettings,
    memory_supported: bool,
) -> bool {
    match page {
        SettingsPage::System => {
            memory_supported
                && (draft.show_memory != saved.show_memory
                    || draft.memory_warning_mb != saved.memory_warning_mb)
        }
        SettingsPage::Updates => {
            draft.channel != saved.channel
                || draft.automatic != saved.automatic
                || draft.ignored_version != saved.ignored_version
        }
        _ => false,
    }
}

/// A host without memory sampling must not erase or rewrite memory-specific
/// preferences owned by another host sharing the same profile.
fn preserve_unavailable_memory_settings(
    prefs: &mut IdePreferences,
    saved: &IdePreferences,
    memory_supported: bool,
) {
    if !memory_supported {
        prefs.maintenance.show_memory = saved.maintenance.show_memory;
        prefs.maintenance.memory_warning_mb = saved.maintenance.memory_warning_mb;
    }
}

/// The native desktop host does not apply IDE heap flags, so stored IDE heap
/// values are compatibility data. Keep them aligned with the latest persisted
/// profile while only build-tool heap limits are edited here.
fn preserve_unavailable_ide_heap_settings(prefs: &mut IdePreferences, latest: &IdePreferences) {
    prefs.developer_tools.memory.ide_xms_mb = latest.developer_tools.memory.ide_xms_mb;
    prefs.developer_tools.memory.ide_xmx_mb = latest.developer_tools.memory.ide_xmx_mb;
}

pub fn settings_page_modified(page: SettingsPage) -> bool {
    use SettingsPage::*;
    if matches!(page, Editor | Inspections | Terminal) && quality_settings::changed(page) {
        return true;
    }
    let build_modified = || {
        state().with(|s| {
            s.toolchain_draft.build_backend != s.toolchain.build_backend
                || s.toolchain_draft.build_jobs != s.toolchain.build_jobs
                || s.toolchain_draft.disable_hvigor_daemon != s.toolchain.disable_hvigor_daemon
                || s.toolchain_draft.disable_build_cache != s.toolchain.disable_build_cache
        })
    };
    match page {
        Appearance => {
            pending().with(|p| p.theme.is_some() || p.appearance.is_some() || p.language.is_some())
                || state().with(|s| s.pref_draft.interface != s.preferences.interface)
        }
        Logging => pending().with(|p| p.log.is_some()),
        Keymap => pending().with(|p| p.keys.is_some()),
        Mcp | Exposed => mcp::changed(),
        System | Updates => {
            let memory_supported = crate::maintenance::memory_monitoring_supported();
            state().with(|s| {
                maintenance_modified(
                    page,
                    &s.pref_draft.maintenance,
                    &s.preferences.maintenance,
                    memory_supported,
                )
            })
        }
        Editor => state().with(|s| {
            s.pref_draft.spell_enabled != s.preferences.spell_enabled
                || s.pref_draft.tab_width != s.preferences.tab_width
                || s.pref_draft.spaces != s.preferences.spaces
                || s.pref_draft.wrap != s.preferences.wrap
                || s.pref_draft.breadcrumbs != s.preferences.breadcrumbs
                || s.pref_draft.breadcrumb_members != s.preferences.breadcrumb_members
                || s.pref_draft.format_on_save != s.preferences.format_on_save
                || s.pref_draft.inlay_hints != s.preferences.inlay_hints
                || s.pref_draft.inline_debug_values != s.preferences.inline_debug_values
        }),
        Font => state().with(|s| {
            s.pref_draft.editor_font != s.preferences.editor_font
                || s.pref_draft.fallback_font != s.preferences.fallback_font
                || s.pref_draft.font_size != s.preferences.font_size
                || s.pref_draft.line_height_percent != s.preferences.line_height_percent
                || s.pref_draft.font_weight != s.preferences.font_weight
                || s.pref_draft.bold_font_weight != s.preferences.bold_font_weight
                || s.pref_draft.ligatures != s.preferences.ligatures
        }),
        EditorGeneral => state().with(|s| {
            s.pref_draft.editor_options.general != s.preferences.editor_options.general
                || s.pref_draft.editor_options.sticky_lines
                    != s.preferences.editor_options.sticky_lines
        }),
        AutoImport => state().with(|s| {
            s.pref_draft.editor_options.auto_import != s.preferences.editor_options.auto_import
        }),
        Folding => state()
            .with(|s| s.pref_draft.editor_options.folding != s.preferences.editor_options.folding),
        SmartKeys => state().with(|s| {
            s.pref_draft.editor_options.smart_keys != s.preferences.editor_options.smart_keys
        }),
        EditorTabs => state().with(|s| {
            s.pref_draft.editor_options.editor_tabs != s.preferences.editor_options.editor_tabs
        }),
        ColorScheme => {
            state()
                .with(|s| s.pref_draft.customization.colors != s.preferences.customization.colors)
                || draft_appearance().editor != crate::theme::saved().editor
        }
        LiveTemplates => state().with(|s| {
            s.pref_draft.customization.live_templates != s.preferences.customization.live_templates
        }),
        FileTemplates => state().with(|s| {
            s.pref_draft.customization.file_templates != s.preferences.customization.file_templates
        }),
        Todo => {
            state().with(|s| s.pref_draft.customization.todo != s.preferences.customization.todo)
        }
        Debugger => state().with(|s| {
            s.pref_draft.developer_tools.debugger != s.preferences.developer_tools.debugger
        }),
        Ohpm => {
            pending().with(|p| p.ohpm_registry.is_some())
                || state().with(|s| {
                    s.pref_draft.developer_tools.ohpm != s.preferences.developer_tools.ohpm
                        || s.toolchain_draft.ohpm_path != s.toolchain.ohpm_path
                })
        }
        ExternalTools => state().with(|s| {
            s.pref_draft.developer_tools.external_tools
                != s.preferences.developer_tools.external_tools
        }),
        GraphicsProfiler => state().with(|s| {
            s.pref_draft.developer_tools.graphics_profiler
                != s.preferences.developer_tools.graphics_profiler
        }),
        Hvigor => state().with(|s| {
            s.pref_draft.developer_tools.hvigor != s.preferences.developer_tools.hvigor
                || s.toolchain_draft.hvigorw_path != s.toolchain.hvigorw_path
                || s.toolchain_draft.disable_hvigor_daemon != s.toolchain.disable_hvigor_daemon
        }),
        AutoSync => state().with(|s| {
            s.pref_draft.developer_tools.auto_sync != s.preferences.developer_tools.auto_sync
                || s.pref_draft.developer_tools.cmake_sync
                    != s.preferences.developer_tools.cmake_sync
        }),
        CodeStyle => state().with(|s| {
            s.pref_draft.editor_options.code_style != s.preferences.editor_options.code_style
                || s.pref_draft.editor_options.editorconfig
                    != s.preferences.editor_options.editorconfig
                || s.pref_draft.editor_options.detect_indent
                    != s.preferences.editor_options.detect_indent
                || s.pref_draft.tab_width != s.preferences.tab_width
                || s.pref_draft.spaces != s.preferences.spaces
                || s.pref_draft.wrap != s.preferences.wrap
        }),
        FileTypes => state().with(|s| {
            s.pref_draft.editor_options.file_types != s.preferences.editor_options.file_types
        }),
        FileEncodings => state().with(|s| {
            s.pref_draft.editor_options.file_encodings
                != s.preferences.editor_options.file_encodings
        }),
        InlayHints => state().with(|s| {
            s.pref_draft.inlay_hints != s.preferences.inlay_hints
                || s.pref_draft.editor_options.inlay_hint_languages
                    != s.preferences.editor_options.inlay_hint_languages
        }),
        HotReload => state().with(|s| {
            s.pref_draft.developer_tools.debugger.hot_swap
                != s.preferences.developer_tools.debugger.hot_swap
        }),
        Clangd => state().with(|s| {
            s.pref_draft.developer_tools.clangd_index != s.preferences.developer_tools.clangd_index
                || s.toolchain_draft.clangd != s.toolchain.clangd
        }),
        MemorySettings => state().with(|s| {
            s.pref_draft.developer_tools.memory != s.preferences.developer_tools.memory
                || s.memory_draft.dirty(&s.preferences.developer_tools.memory)
        }),
        ActionsOnSave => state().with(|s| s.pref_draft.save_actions != s.preferences.save_actions),
        Git => state().with(|s| {
            s.pref_draft.git != s.preferences.git || s.pref_draft.pull != s.preferences.pull
        }),
        Terminal => state().with(|s| {
            s.pref_draft.terminal_shell != s.preferences.terminal_shell
                || s.pref_draft.terminal_env != s.preferences.terminal_env
        }),
        Network => state().with(|s| s.pref_draft.http_proxy != s.preferences.http_proxy),
        Build => agc_changed() || build_modified(),
        ArkUiX => state().with(|s| s.toolchain_draft.arkui_x != s.toolchain.arkui_x),
        Toolchains => {
            build_modified()
                || state().with(|s| {
                    s.toolchain_draft.sdk_path != s.toolchain.sdk_path
                        || s.toolchain_draft.arkdown_path != s.toolchain.arkdown_path
                        || s.toolchain_draft.hdc_path != s.toolchain.hdc_path
                        || s.toolchain_draft.node_path != s.toolchain.node_path
                        || s.toolchain_draft.java_home != s.toolchain.java_home
                        || s.toolchain_draft.ohpm_path != s.toolchain.ohpm_path
                        || s.toolchain_draft.hvigorw_path != s.toolchain.hvigorw_path
                })
        }
        Languages => state().with(|s| {
            s.toolchain_draft.cangjie_home != s.toolchain.cangjie_home
                || s.toolchain_draft.cargo_home != s.toolchain.cargo_home
                || s.toolchain_draft.ndk_path != s.toolchain.ndk_path
                || s.toolchain_draft.cmake != s.toolchain.cmake
                || s.toolchain_draft.clangd != s.toolchain.clangd
        }),
        Sdk => {
            super::sdk::sdk_config_changed()
                || state().with(|s| s.pref_draft.http_proxy != s.preferences.http_proxy)
        }
        Assistant => assistant_draft::changed(),
        Tools | Plugins | PluginConfig | Inspections => false,
    }
}

fn revert_toolchain_fields(
    source: &ToolchainSettings,
    draft: &mut ToolchainSettings,
    base: &mut ToolchainSettings,
    fields: &[ToolchainField],
) {
    for &field in fields {
        copy_toolchain_field(source, draft, field);
        copy_toolchain_field(source, base, field);
    }
}

/// Restore only the active Settings page's draft to the last applied values.
/// Other pages keep their pending edits, and navigation history stays intact.
pub fn revert_current_settings_page() {
    revert_settings_page(settings_page());
}

pub(crate) fn revert_settings_page(page: SettingsPage) {
    use SettingsPage::*;
    if page == Appearance {
        pending().update(|p| {
            p.theme = None;
            p.appearance = None;
            p.language = None;
        });
        crate::theme::restore();
    } else if page == ColorScheme {
        let saved_theme = crate::theme::saved();
        pending().update(|p| {
            if let Some(mut appearance) = p.appearance.clone() {
                appearance.editor = saved_theme.editor;
                p.appearance = (appearance != saved_theme).then_some(appearance);
            }
        });
        if pending().with_untracked(|p| p.appearance.is_some() || p.theme.is_some()) {
            crate::theme::preview(draft_appearance(), draft_theme());
        } else {
            crate::theme::restore();
        }
    } else {
        pending().update(|p| match page {
            Logging => p.log = None,
            Keymap => {
                p.keys = None;
                p.keymap_saved = false;
            }
            Ohpm => p.ohpm_registry = None,
            Build => p.retry_agc = false,
            _ => {}
        });
    }
    if page == Sdk {
        super::sdk::revert_sdk_config();
    }
    state().update(|s| {
        let saved = s.preferences.clone();
        let saved_tools = s.toolchain.clone();
        match page {
            Appearance => s.pref_draft.interface = saved.interface.clone(),
            Logging | Keymap | Tools | Plugins | PluginConfig => {}
            Mcp | Exposed => mcp::discard(s),
            System => {
                s.pref_draft.maintenance.show_memory = saved.maintenance.show_memory;
                s.pref_draft.maintenance.memory_warning_mb = saved.maintenance.memory_warning_mb;
            }
            Updates => {
                s.pref_draft.maintenance.channel = saved.maintenance.channel;
                s.pref_draft.maintenance.automatic = saved.maintenance.automatic;
                s.pref_draft.maintenance.ignored_version =
                    saved.maintenance.ignored_version.clone();
            }
            Editor => {
                s.pref_draft.spell_enabled = saved.spell_enabled;
                s.pref_draft.tab_width = saved.tab_width;
                s.pref_draft.spaces = saved.spaces;
                s.pref_draft.wrap = saved.wrap;
                s.pref_draft.breadcrumbs = saved.breadcrumbs;
                s.pref_draft.breadcrumb_members = saved.breadcrumb_members;
                s.pref_draft.format_on_save = saved.format_on_save;
                s.pref_draft.inlay_hints = saved.inlay_hints;
                s.pref_draft.inline_debug_values = saved.inline_debug_values;
            }
            Font => {
                s.pref_draft.editor_font = saved.editor_font.clone();
                s.pref_draft.fallback_font = saved.fallback_font.clone();
                s.pref_draft.font_size = saved.font_size;
                s.pref_draft.line_height_percent = saved.line_height_percent;
                s.pref_draft.font_weight = saved.font_weight;
                s.pref_draft.bold_font_weight = saved.bold_font_weight;
                s.pref_draft.ligatures = saved.ligatures;
            }
            EditorGeneral => {
                s.pref_draft.editor_options.general = saved.editor_options.general;
                s.pref_draft.editor_options.sticky_lines = saved.editor_options.sticky_lines;
            }
            AutoImport => {
                s.pref_draft.editor_options.auto_import = saved.editor_options.auto_import;
            }
            Folding => {
                s.pref_draft.editor_options.folding = saved.editor_options.folding;
            }
            SmartKeys => {
                s.pref_draft.editor_options.smart_keys = saved.editor_options.smart_keys;
            }
            EditorTabs => {
                s.pref_draft.editor_options.editor_tabs = saved.editor_options.editor_tabs;
            }
            ColorScheme => {
                s.pref_draft.customization.colors = saved.customization.colors.clone();
            }
            LiveTemplates => {
                s.pref_draft.customization.live_templates =
                    saved.customization.live_templates.clone();
            }
            FileTemplates => {
                s.pref_draft.customization.file_templates =
                    saved.customization.file_templates.clone();
            }
            Todo => {
                s.pref_draft.customization.todo = saved.customization.todo.clone();
            }
            Debugger => {
                s.pref_draft.developer_tools.debugger = saved.developer_tools.debugger.clone();
            }
            Ohpm => {
                s.pref_draft.developer_tools.ohpm = saved.developer_tools.ohpm.clone();
                revert_toolchain_fields(
                    &saved_tools,
                    &mut s.toolchain_draft,
                    &mut s.toolchain_base,
                    &[ToolchainField::OhpmPath],
                );
            }
            ExternalTools => {
                s.pref_draft.developer_tools.external_tools =
                    saved.developer_tools.external_tools.clone();
            }
            GraphicsProfiler => {
                s.pref_draft.developer_tools.graphics_profiler =
                    saved.developer_tools.graphics_profiler.clone();
            }
            Hvigor => {
                s.pref_draft.developer_tools.hvigor = saved.developer_tools.hvigor.clone();
                revert_toolchain_fields(
                    &saved_tools,
                    &mut s.toolchain_draft,
                    &mut s.toolchain_base,
                    &[
                        ToolchainField::HvigorwPath,
                        ToolchainField::DisableHvigorDaemon,
                    ],
                );
            }
            AutoSync => {
                s.pref_draft.developer_tools.auto_sync = saved.developer_tools.auto_sync.clone();
                s.pref_draft.developer_tools.cmake_sync = saved.developer_tools.cmake_sync.clone();
            }
            CodeStyle => {
                s.pref_draft.editor_options.code_style = saved.editor_options.code_style;
                s.pref_draft.editor_options.editorconfig = saved.editor_options.editorconfig;
                s.pref_draft.editor_options.detect_indent = saved.editor_options.detect_indent;
                s.pref_draft.tab_width = saved.tab_width;
                s.pref_draft.spaces = saved.spaces;
                s.pref_draft.wrap = saved.wrap;
            }
            FileTypes => {
                s.pref_draft.editor_options.file_types = saved.editor_options.file_types.clone();
            }
            FileEncodings => {
                s.pref_draft.editor_options.file_encodings =
                    saved.editor_options.file_encodings.clone();
            }
            InlayHints => {
                s.pref_draft.inlay_hints = saved.inlay_hints;
                s.pref_draft.editor_options.inlay_hint_languages =
                    saved.editor_options.inlay_hint_languages.clone();
            }
            HotReload => {
                s.pref_draft.developer_tools.debugger.hot_swap =
                    saved.developer_tools.debugger.hot_swap;
            }
            Clangd => {
                s.pref_draft.developer_tools.clangd_index = saved.developer_tools.clangd_index;
                revert_toolchain_fields(
                    &saved_tools,
                    &mut s.toolchain_draft,
                    &mut s.toolchain_base,
                    &[ToolchainField::Clangd],
                );
            }
            MemorySettings => {
                s.pref_draft.developer_tools.memory = saved.developer_tools.memory.clone();
                s.memory_draft = MemoryDraft::from_settings(&saved.developer_tools.memory);
            }
            ActionsOnSave => {
                s.pref_draft.save_actions = saved.save_actions.clone();
            }
            Git => {
                s.pref_draft.git = saved.git.clone();
                s.pref_draft.pull = saved.pull;
            }
            Terminal => {
                s.pref_draft.terminal_shell = saved.terminal_shell.clone();
                s.pref_draft.terminal_env = saved.terminal_env.clone();
            }
            Network => {
                s.pref_draft.http_proxy = saved.http_proxy.clone();
            }
            Build => {
                s.pref_draft.agc_cli = saved.agc_cli.clone();
                revert_toolchain_fields(
                    &saved_tools,
                    &mut s.toolchain_draft,
                    &mut s.toolchain_base,
                    &[
                        ToolchainField::BuildBackend,
                        ToolchainField::BuildJobs,
                        ToolchainField::DisableHvigorDaemon,
                        ToolchainField::DisableBuildCache,
                    ],
                );
            }
            ArkUiX => {
                s.toolchain_draft.arkui_x = saved_tools.arkui_x.clone();
                s.toolchain_base.arkui_x = saved_tools.arkui_x;
            }
            Toolchains => {
                revert_toolchain_fields(
                    &saved_tools,
                    &mut s.toolchain_draft,
                    &mut s.toolchain_base,
                    &[
                        ToolchainField::BuildBackend,
                        ToolchainField::BuildJobs,
                        ToolchainField::DisableHvigorDaemon,
                        ToolchainField::DisableBuildCache,
                        ToolchainField::SdkPath,
                        ToolchainField::ArkdownPath,
                        ToolchainField::HdcPath,
                        ToolchainField::NodePath,
                        ToolchainField::JavaHome,
                        ToolchainField::OhpmPath,
                        ToolchainField::HvigorwPath,
                    ],
                );
            }
            Languages => {
                revert_toolchain_fields(
                    &saved_tools,
                    &mut s.toolchain_draft,
                    &mut s.toolchain_base,
                    &[
                        ToolchainField::CangjieHome,
                        ToolchainField::CargoHome,
                        ToolchainField::NdkPath,
                        ToolchainField::Cmake,
                        ToolchainField::Clangd,
                    ],
                );
            }
            Sdk => {
                s.pref_draft.http_proxy = saved.http_proxy.clone();
                revert_toolchain_fields(
                    &saved_tools,
                    &mut s.toolchain_draft,
                    &mut s.toolchain_base,
                    &[ToolchainField::SdkPath],
                );
            }
            Assistant | Inspections => {}
        }
        s.preference_error = None;
    });
    if matches!(page, Editor | Inspections | Terminal) {
        quality_settings::revert(page);
    }
    if page == Assistant {
        assistant_draft::revert();
    }
    if page == ArkUiX {
        super::arkui_x::discard_draft();
    }
}

pub fn open_preferences() {
    select_settings_page(SettingsPage::Appearance);
}

pub fn open_plugin_settings() {
    select_settings_page(SettingsPage::Plugins);
}

pub fn open_toolchain_settings() {
    select_settings_page(SettingsPage::Toolchains);
}

pub fn open_sdk_settings() {
    super::sdk::open_sdk_manager();
}

#[derive(Default, Clone)]
struct Pending {
    ohpm_registry: Option<String>,
    retry_agc: bool,
    theme: Option<Option<String>>,
    appearance: Option<open_deveco_core::ThemeSettings>,
    language: Option<LanguageOption>,
    log: Option<LogRecordLevel>,
    keys: Option<open_deveco_core::KeymapSettings>,
    keymap_saved: bool,
    code_style_language: Option<open_deveco_core::LanguageId>,
}
fn pending() -> Signal<Pending> {
    crate::projects::local::<Pending>()
}

/// Persistence state of the Settings keymap draft. Draft edits only become
/// [`KeymapSaveStatus::Saved`] after Apply or OK writes them through the
/// project service.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum KeymapSaveStatus {
    /// No keymap draft edits are pending and nothing was just saved.
    #[default]
    Clean,
    /// Draft edits differ from the persisted keymap and await Apply or OK.
    Pending,
    /// Apply or OK persisted the keymap and cleared the pending draft.
    Saved,
}

/// Language page shown by Editor > Code Style. Status-bar entry points select
/// the active file's language without changing any saved defaults.
pub fn code_style_language() -> open_deveco_core::LanguageId {
    pending()
        .with(|p| p.code_style_language)
        .unwrap_or(open_deveco_core::LanguageId::ArkTs)
}

pub fn set_code_style_language(language: open_deveco_core::LanguageId) {
    pending().update(|p| p.code_style_language = Some(language));
}

pub(crate) fn draft_ohpm_registry() -> String {
    pending()
        .with(|p| p.ohpm_registry.clone())
        .unwrap_or_else(|| state().with(|s| super::ohpm::registry(s).unwrap_or_default()))
}

pub(crate) fn set_draft_ohpm_registry(url: String) {
    let saved = state().with_untracked(|s| super::ohpm::registry(s).unwrap_or_default());
    pending().update(|p| p.ohpm_registry = (url != saved).then_some(url));
}

pub(crate) fn agc_changed() -> bool {
    pending().with(|p| p.retry_agc)
        || state().with(|s| s.pref_draft.agc_cli != s.preferences.agc_cli)
}

pub(crate) fn set_draft_agc(path: String, browsed: bool) {
    // The saved tool may have been unavailable at startup and reinstalled
    // since. Only a fresh picker confirmation should retry that same path.
    let retry = browsed
        && !path.is_empty()
        && state().with_untracked(|s| path == s.preferences.agc_cli)
        && app_services()
            .build
            .agc_adapter()
            .is_some_and(|adapter| adapter.active_path().is_none());
    pending().update(|p| p.retry_agc = retry);
    edit_pref(|p| p.agc_cli = path);
}

pub(crate) fn draft_theme() -> Option<String> {
    pending()
        .with(|p| p.theme.clone())
        .unwrap_or_else(|| crate::plugins::catalog().active_theme.clone())
}
pub(crate) fn draft_appearance() -> open_deveco_core::ThemeSettings {
    pending()
        .with(|p| p.appearance.clone())
        .unwrap_or_else(crate::theme::saved)
}
pub(crate) fn choose_appearance(value: open_deveco_core::ThemeSettings, id: Option<String>) {
    let saved = crate::theme::saved();
    pending().update(|p| p.appearance = (value != saved).then_some(value));
    let current = crate::plugins::catalog().active_theme.clone();
    pending().update(|p| p.theme = (id != current).then_some(id.clone()));
    if show_settings_modal() {
        crate::theme::preview(draft_appearance(), id)
    }
}
pub(crate) fn choose_theme(value: Option<String>) {
    let mut prefs = draft_appearance();
    if value.is_some() {
        prefs = crate::theme::select_external(prefs, None);
    } else {
        prefs.custom = None;
    }
    choose_appearance(prefs, value);
}
pub(crate) fn draft_language() -> LanguageOption {
    pending().with(|p| p.language).unwrap_or_else(ui_language)
}
pub(crate) fn draft_log() -> LogRecordLevel {
    pending().with(|p| p.log).unwrap_or_else(log_level)
}
pub(crate) fn choose_language(value: LanguageOption) {
    if show_settings_modal() {
        pending().update(|p| p.language = (value != ui_language()).then_some(value));
    } else {
        set_ui_language(value);
    }
}
pub(crate) fn choose_log(value: LogRecordLevel) {
    if show_settings_modal() {
        pending().update(|p| p.log = (value != log_level()).then_some(value));
    } else {
        set_log_level(value);
    }
}
pub(crate) fn draft_keymap() -> open_deveco_core::KeymapSettings {
    pending()
        .with(|p| p.keys.clone())
        .unwrap_or_else(crate::workbench::settings)
}
/// Stage keymap edits in the Settings draft. Returns the exact draft status:
/// staged changes remain [`KeymapSaveStatus::Pending`] and are not persisted
/// until Apply or OK.
pub(crate) fn choose_keymap(value: open_deveco_core::KeymapSettings) -> KeymapSaveStatus {
    let staged = (value != crate::workbench::settings()).then_some(value);
    let status = if staged.is_some() {
        KeymapSaveStatus::Pending
    } else {
        KeymapSaveStatus::Clean
    };
    pending().update(|p| {
        p.keys = staged;
        p.keymap_saved = false;
    });
    status
}

pub(crate) fn keymap_save_status() -> KeymapSaveStatus {
    pending().with(|p| {
        if p.keys.is_some() {
            KeymapSaveStatus::Pending
        } else if p.keymap_saved {
            KeymapSaveStatus::Saved
        } else {
            KeymapSaveStatus::Clean
        }
    })
}

pub(crate) fn external_tools() -> Vec<open_deveco_core::model::developer_tools::ExternalTool> {
    state().with(|s| {
        s.preferences
            .developer_tools
            .external_tools
            .iter()
            .filter(|tool| tool.workspace == s.project.root)
            .cloned()
            .collect()
    })
}

#[cfg(test)]
pub(crate) fn seed_external_tools_for_test(
    tools: Vec<open_deveco_core::model::developer_tools::ExternalTool>,
) {
    state().update(|s| s.preferences.developer_tools.external_tools = tools);
}

pub(crate) fn preferences() -> IdePreferences {
    state().with(|s| s.preferences.clone())
}

/// Project-scoped editor typography preferences captured as a reactive memo
/// so lazy computed closures can read them without losing the window context.
pub(crate) fn editor_typography_signal() -> Memo<(String, u16, u16)> {
    let signal = *state();
    computed(move || {
        signal.with(|s| {
            (
                s.preferences.editor_font.clone(),
                s.preferences.font_weight,
                s.preferences.bold_font_weight,
            )
        })
    })
}

pub(crate) fn editor_pref<T>(get: impl FnOnce(&IdePreferences) -> T) -> T {
    state().with(|s| get(&s.preferences))
}
pub(crate) fn draft_pref<T>(get: impl FnOnce(&IdePreferences) -> T) -> T {
    state().with(|s| get(&s.pref_draft))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MemoryField {
    IdeXms,
    IdeXmx,
    HvigorXms,
    HvigorXmx,
    DaemonXms,
    DaemonXmx,
}

impl MemoryField {
    const ALL: [Self; 6] = [
        Self::IdeXms,
        Self::IdeXmx,
        Self::HvigorXms,
        Self::HvigorXmx,
        Self::DaemonXms,
        Self::DaemonXmx,
    ];

    /// Only build-tool maximum heaps are editable and validated here; legacy
    /// IDE values and unsupported initial heaps never block saving.
    pub(crate) fn is_applied(self) -> bool {
        matches!(self, Self::HvigorXmx | Self::DaemonXmx)
    }

    fn value(self, memory: &open_deveco_core::model::developer_tools::MemorySettings) -> u32 {
        match self {
            Self::IdeXms => memory.ide_xms_mb,
            Self::IdeXmx => memory.ide_xmx_mb,
            Self::HvigorXms => memory.hvigor_xms_mb,
            Self::HvigorXmx => memory.hvigor_xmx_mb,
            Self::DaemonXms => memory.daemon_xms_mb,
            Self::DaemonXmx => memory.daemon_xmx_mb,
        }
    }

    fn set_value(
        self,
        memory: &mut open_deveco_core::model::developer_tools::MemorySettings,
        value: u32,
    ) {
        match self {
            Self::IdeXms => memory.ide_xms_mb = value,
            Self::IdeXmx => memory.ide_xmx_mb = value,
            Self::HvigorXms => memory.hvigor_xms_mb = value,
            Self::HvigorXmx => memory.hvigor_xmx_mb = value,
            Self::DaemonXms => memory.daemon_xms_mb = value,
            Self::DaemonXmx => memory.daemon_xmx_mb = value,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MemoryDraftError {
    Empty,
    NotInteger,
    OutOfRange,
}

impl MemoryDraftError {
    pub(crate) fn locale_key(self) -> &'static str {
        match self {
            Self::Empty => "memory.error_empty",
            Self::NotInteger => "memory.error_not_integer",
            Self::OutOfRange => "memory.error_out_of_range",
        }
    }
}

const MEMORY_MIN_MB: u32 = 16;
const MEMORY_MAX_MB: u32 = 65536;

fn parse_memory_value(raw: &str) -> Result<u32, MemoryDraftError> {
    let text = raw.trim();
    if text.is_empty() {
        return Err(MemoryDraftError::Empty);
    }
    if let Some(rest) = text.strip_prefix('-') {
        if rest.is_empty() || !rest.bytes().all(|byte| byte.is_ascii_digit()) {
            return Err(MemoryDraftError::NotInteger);
        }
        return Err(MemoryDraftError::OutOfRange);
    }
    if !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(MemoryDraftError::NotInteger);
    }
    match text.parse::<u64>() {
        Ok(value) if (u64::from(MEMORY_MIN_MB)..=u64::from(MEMORY_MAX_MB)).contains(&value) => {
            Ok(value as u32)
        }
        _ => Err(MemoryDraftError::OutOfRange),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct MemoryDraft {
    ide_xms: String,
    ide_xmx: String,
    hvigor_xms: String,
    hvigor_xmx: String,
    daemon_xms: String,
    daemon_xmx: String,
}

impl Default for MemoryDraft {
    fn default() -> Self {
        Self::from_settings(&open_deveco_core::model::developer_tools::MemorySettings::default())
    }
}

impl MemoryDraft {
    pub(crate) fn from_settings(
        memory: &open_deveco_core::model::developer_tools::MemorySettings,
    ) -> Self {
        Self {
            ide_xms: memory.ide_xms_mb.to_string(),
            ide_xmx: memory.ide_xmx_mb.to_string(),
            hvigor_xms: memory.hvigor_xms_mb.to_string(),
            hvigor_xmx: memory.hvigor_xmx_mb.to_string(),
            daemon_xms: memory.daemon_xms_mb.to_string(),
            daemon_xmx: memory.daemon_xmx_mb.to_string(),
        }
    }

    pub(crate) fn text(&self, field: MemoryField) -> &str {
        match field {
            MemoryField::IdeXms => &self.ide_xms,
            MemoryField::IdeXmx => &self.ide_xmx,
            MemoryField::HvigorXms => &self.hvigor_xms,
            MemoryField::HvigorXmx => &self.hvigor_xmx,
            MemoryField::DaemonXms => &self.daemon_xms,
            MemoryField::DaemonXmx => &self.daemon_xmx,
        }
    }

    fn set_text(&mut self, field: MemoryField, raw: String) {
        match field {
            MemoryField::IdeXms => self.ide_xms = raw,
            MemoryField::IdeXmx => self.ide_xmx = raw,
            MemoryField::HvigorXms => self.hvigor_xms = raw,
            MemoryField::HvigorXmx => self.hvigor_xmx = raw,
            MemoryField::DaemonXms => self.daemon_xms = raw,
            MemoryField::DaemonXmx => self.daemon_xmx = raw,
        }
    }

    pub(crate) fn error(&self, field: MemoryField) -> Option<MemoryDraftError> {
        field
            .is_applied()
            .then(|| parse_memory_value(self.text(field)).err())
            .flatten()
    }

    pub(crate) fn has_error(&self) -> bool {
        MemoryField::ALL
            .into_iter()
            .any(|field| self.error(field).is_some())
    }

    pub(crate) fn dirty(
        &self,
        saved: &open_deveco_core::model::developer_tools::MemorySettings,
    ) -> bool {
        MemoryField::ALL
            .into_iter()
            .filter(|field| field.is_applied())
            .any(|field| match parse_memory_value(self.text(field)) {
                Ok(value) => value != field.value(saved),
                Err(_) => true,
            })
    }

    fn sync_saved(
        &mut self,
        previous: &open_deveco_core::model::developer_tools::MemorySettings,
        next: &open_deveco_core::model::developer_tools::MemorySettings,
    ) {
        for field in MemoryField::ALL {
            let untouched = if field.is_applied() {
                parse_memory_value(self.text(field)).ok() == Some(field.value(previous))
            } else {
                self.text(field) == field.value(previous).to_string()
            };
            if untouched {
                self.set_text(field, field.value(next).to_string());
            }
        }
    }
}

pub(crate) fn draft_memory_text(field: MemoryField) -> String {
    state().with(|s| s.memory_draft.text(field).to_owned())
}

pub(crate) fn set_draft_memory_text(field: MemoryField, raw: String) {
    state().update(|s| {
        s.memory_draft.set_text(field, raw.clone());
        if field.is_applied()
            && let Ok(value) = parse_memory_value(&raw)
        {
            field.set_value(&mut s.pref_draft.developer_tools.memory, value);
        }
        s.preference_error = None;
    });
}

pub(crate) fn memory_field_error(field: MemoryField) -> Option<MemoryDraftError> {
    state().with(|s| s.memory_draft.error(field))
}

pub(crate) fn memory_draft_invalid() -> bool {
    state().with(|s| s.memory_draft.has_error())
}

pub(crate) fn edit_pref(f: impl FnOnce(&mut IdePreferences)) {
    state().update(|s| {
        let before = s.pref_draft.developer_tools.memory.clone();
        f(&mut s.pref_draft);
        if s.pref_draft.developer_tools.memory != before {
            s.memory_draft = MemoryDraft::from_settings(&s.pref_draft.developer_tools.memory);
        }
        s.preference_error = None;
    })
}
pub(crate) fn clear_preference_error() {
    state().update(|s| s.preference_error = None);
}
pub(crate) fn preference_error() -> Option<SharedString> {
    state().with(|s| s.preference_error.clone())
}
pub(crate) fn settings_changed() -> bool {
    [
        SettingsPage::Editor,
        SettingsPage::Inspections,
        SettingsPage::Terminal,
    ]
    .into_iter()
    .any(quality_settings::changed)
        || mcp::changed()
        || assistant_draft::changed()
        || super::sdk::sdk_config_changed()
        || pending().with(|p| {
            p.retry_agc
                || p.ohpm_registry.is_some()
                || p.theme.is_some()
                || p.appearance.is_some()
                || p.language.is_some()
                || p.log.is_some()
                || p.keys.is_some()
        })
        || state().with(|s| {
            s.pref_draft != s.preferences
                || s.memory_draft.dirty(&s.preferences.developer_tools.memory)
                || s.toolchain_draft != s.toolchain
        })
}

pub fn toolchain_changed() -> bool {
    state().with(|s| s.toolchain_draft != s.toolchain)
}

pub fn close_settings_modal() {
    let sdk_changed = super::sdk::sdk_location_changed();
    quality_settings::cancel();
    crate::theme::restore();
    pending().set(Pending::default());
    assistant_draft::discard();
    super::sdk::revert_sdk_config();
    state().update(|s| {
        mcp::discard(s);
        s.show_settings_modal = false;
        s.preference_error = None;
        s.pref_draft = s.preferences.clone();
        s.memory_draft = MemoryDraft::from_settings(&s.preferences.developer_tools.memory);
        s.toolchain_draft = s.toolchain.clone();
        s.toolchain_base = s.toolchain.clone();
        s.settings_query.clear();
        s.settings_search_active = false;
        s.settings_modified_only = false;
    });
    super::arkui_x::discard_draft();
    if sdk_changed {
        super::sdk::refresh_sdk_installed();
    }
    // Closing settings returns keyboard focus to the editor that was active
    // before the dialog, so its caret and file-level overrides stay usable.
    crate::projects::after_render(|| crate::plugins::EditorTarget::active().focus_source());
}

pub fn show_settings_modal() -> bool {
    state().with(|s| s.show_settings_modal)
}

pub fn set_settings_window_open(open: bool) {
    if open && !show_settings_modal() {
        open_preferences();
    } else if !open {
        close_settings_modal();
    }
}

pub fn current_toolchain() -> ToolchainSettings {
    state().with(|s| s.toolchain.clone())
}

pub fn draft_sdk_path() -> String {
    state().with(|s| s.toolchain_draft.sdk_path.clone().unwrap_or_default())
}
pub fn set_draft_sdk_path(v: String) {
    super::sdk::edit_location(v);
}

pub fn draft_arkdown_path() -> String {
    state().with(|s| s.toolchain_draft.arkdown_path.clone().unwrap_or_default())
}
pub fn set_draft_arkdown_path(v: String) {
    state().update(|s| s.toolchain_draft.arkdown_path = (!v.trim().is_empty()).then_some(v));
}

pub fn draft_cargo_home() -> String {
    state().with(|s| s.toolchain_draft.cargo_home.clone().unwrap_or_default())
}
pub fn set_draft_cargo_home(v: String) {
    state().update(|s| s.toolchain_draft.cargo_home = (!v.trim().is_empty()).then_some(v));
}
pub fn draft_cangjie_home() -> String {
    state().with(|s| s.toolchain_draft.cangjie_home.clone().unwrap_or_default())
}
pub fn set_draft_cangjie_home(v: String) {
    state().update(|s| s.toolchain_draft.cangjie_home = (!v.trim().is_empty()).then_some(v));
}
pub fn draft_cmake() -> String {
    state().with(|s| s.toolchain_draft.cmake.clone().unwrap_or_default())
}
pub fn set_draft_cmake(v: String) {
    state().update(|s| s.toolchain_draft.cmake = (!v.trim().is_empty()).then_some(v));
}
pub fn draft_clangd() -> String {
    state().with(|s| s.toolchain_draft.clangd.clone().unwrap_or_default())
}
pub fn set_draft_clangd(v: String) {
    state().update(|s| s.toolchain_draft.clangd = (!v.trim().is_empty()).then_some(v));
}
pub fn draft_ndk_path() -> String {
    state().with(|s| s.toolchain_draft.ndk_path.clone().unwrap_or_default())
}
pub fn set_draft_ndk_path(v: String) {
    state().update(|s| s.toolchain_draft.ndk_path = (!v.trim().is_empty()).then_some(v));
}
pub fn draft_ohpm_path() -> String {
    state().with(|s| s.toolchain_draft.ohpm_path.clone().unwrap_or_default())
}
pub fn set_draft_ohpm_path(v: String) {
    state().update(|s| s.toolchain_draft.ohpm_path = (!v.trim().is_empty()).then_some(v));
}

pub(crate) fn draft_backend() -> open_deveco_core::BuildBackend {
    state().with(|s| s.toolchain_draft.build_backend)
}
pub(crate) fn set_draft_backend(backend: open_deveco_core::BuildBackend) {
    state().update(|s| s.toolchain_draft.build_backend = backend);
}

pub fn draft_hvigorw_path() -> String {
    state().with(|s| s.toolchain_draft.hvigorw_path.clone().unwrap_or_default())
}
pub fn set_draft_hvigorw_path(v: String) {
    state().update(|s| s.toolchain_draft.hvigorw_path = (!v.trim().is_empty()).then_some(v));
}

pub fn draft_hdc_path() -> String {
    state().with(|s| s.toolchain_draft.hdc_path.clone().unwrap_or_default())
}
pub fn set_draft_hdc_path(v: String) {
    state().update(|s| s.toolchain_draft.hdc_path = (!v.trim().is_empty()).then_some(v));
}

pub fn draft_node_path() -> String {
    state().with(|s| s.toolchain_draft.node_path.clone().unwrap_or_default())
}
pub fn set_draft_node_path(v: String) {
    state().update(|s| s.toolchain_draft.node_path = (!v.trim().is_empty()).then_some(v));
}

pub fn draft_java_home() -> String {
    state().with(|s| s.toolchain_draft.java_home.clone().unwrap_or_default())
}
pub fn set_draft_java_home(v: String) {
    state().update(|s| s.toolchain_draft.java_home = (!v.trim().is_empty()).then_some(v));
}

pub(crate) fn hvigor_daemon_enabled() -> bool {
    state().with(|s| !s.toolchain_draft.disable_hvigor_daemon)
}
pub(crate) fn set_hvigor_daemon_enabled(value: bool) {
    state().update(|s| s.toolchain_draft.disable_hvigor_daemon = !value);
}
pub(crate) fn build_cache() -> bool {
    state().with(|s| !s.toolchain_draft.disable_build_cache)
}

pub(crate) fn set_build_cache(value: bool) {
    state().update(|s| s.toolchain_draft.disable_build_cache = !value);
}

pub(crate) fn build_jobs() -> SharedString {
    state().with(|s| {
        s.toolchain_draft
            .build_jobs
            .map(|n| n.to_string())
            .unwrap_or_else(|| nsh_core::t!("run_config.auto"))
            .into()
    })
}

pub(crate) fn set_build_jobs(value: u16) {
    state().update(|s| s.toolchain_draft.build_jobs = std::num::NonZeroU16::new(value));
}

pub fn detect_toolchain_draft() {
    let services = app_services();
    if let Ok(detected) = services.project.detect_toolchain_settings() {
        state().update(|s| {
            s.toolchain_draft = ToolchainSettings {
                ndk_path: s.toolchain_draft.ndk_path.clone(),
                arkui_x: s.toolchain_draft.arkui_x.clone(),
                cargo_home: s.toolchain_draft.cargo_home.clone(),
                cangjie_home: s.toolchain_draft.cangjie_home.clone(),
                cmake: s.toolchain_draft.cmake.clone(),
                clangd: s.toolchain_draft.clangd.clone(),
                build_backend: s.toolchain_draft.build_backend,
                build_jobs: s.toolchain_draft.build_jobs,
                disable_hvigor_daemon: s.toolchain_draft.disable_hvigor_daemon,
                disable_build_cache: s.toolchain_draft.disable_build_cache,
                ..detected
            };
            s.status_message = StatusText::Key("status.detected_toolchain");
        });
    }
}

pub fn save_toolchain_modal() {
    persist_toolchain(true);
}

pub(crate) fn apply_toolchain_draft() {
    persist_toolchain(false);
}

fn report_toolchain_error(context: &str, err: &dyn std::fmt::Display) {
    log::error!("{context}: {err}");
    state().update(|s| {
        s.preference_error = Some(err.to_string().into());
        s.status_message =
            StatusText::Custom(format!("{}: {err}", nsh_core::t!("status.save_failed")).into());
        push_log(s, format!("[settings] {}", s.status_message.resolve()));
    });
}

/// Pick the Settings Apply/OK status that matches the domains this save wrote.
/// Toolchain/SDK writes are reported only when those settings were actually
/// persisted, so an editor-only change never claims SDK changes.
fn saved_settings_status_key(toolchain_saved: bool, settings_saved: bool) -> &'static str {
    match (toolchain_saved, settings_saved) {
        (true, true) => "status.saved_settings_and_toolchain",
        (true, false) => "status.saved_toolchain",
        _ => "status.saved_settings",
    }
}

fn persist_toolchain(close: bool) {
    let services = app_services();
    let (raw_draft, saved_tools, persisted_tools, base_tools) = state().with_untracked(|s| {
        (
            s.toolchain_draft.clone(),
            s.toolchain.clone(),
            s.toolchain_persisted.clone(),
            s.toolchain_base.clone(),
        )
    });
    let db_tools = match services.project.load_toolchain_settings() {
        Ok(tools) => services.project.normalize_toolchain_settings(tools),
        Err(err) => {
            report_toolchain_error("Failed to load the latest toolchain settings", &err);
            return;
        }
    };
    let latest = effective_latest_toolchain(&db_tools, &saved_tools, &persisted_tools);
    let mut draft = services
        .project
        .normalize_toolchain_settings(raw_draft.clone());
    let mut base = base_tools;
    let conflicts = merge_toolchain(&mut draft, &mut base, &latest);
    if !conflicts.is_empty() {
        let latest_changed = saved_tools != latest;
        state().update(|s| {
            s.toolchain = latest;
            s.toolchain_base = base;
            s.toolchain_draft = draft;
            s.toolchain_persisted = db_tools.clone();
        });
        if latest_changed {
            let tools = state().with(|s| s.toolchain.clone());
            let root = state().with(|s| s.project.root.clone());
            services.device.configure_toolchain(&tools);
            services.lsp.configure_workspace(&root, &tools);
            super::tree_view::refresh_libraries();
            native::prepare(false);
            refresh_devices();
            if saved_tools.arkui_x != tools.arkui_x {
                super::arkui_x::probe();
            }
        }
        return;
    }
    let mut db_prefs = match services.project.load_preferences() {
        Ok(prefs) => prefs,
        Err(err) => {
            report_toolchain_error("Failed to load the latest preferences", &err);
            return;
        }
    };
    db_prefs.normalize_file_types();
    let quality_changed = [
        SettingsPage::Editor,
        SettingsPage::Inspections,
        SettingsPage::Terminal,
    ]
    .into_iter()
    .any(quality_settings::changed);
    quality_settings::stage_terminal();
    quality_settings::stage_inspections();
    let mut prefs = draft_pref(Clone::clone);
    let previous = preferences();
    let persisted_prefs = state().with_untracked(|s| s.pref_persisted.clone());
    let latest_prefs = effective_latest_preferences(&db_prefs, &previous, &persisted_prefs);
    let memory_supported = crate::maintenance::memory_monitoring_supported();
    preserve_unavailable_memory_settings(&mut prefs, &previous, memory_supported);
    merge_preferences(&mut prefs, &previous, &latest_prefs);
    for rule in &mut prefs.editor_options.file_types {
        rule.normalize_extension();
    }
    preserve_unavailable_ide_heap_settings(&mut prefs, &latest_prefs);
    crate::windows::settings::sanitize(&mut prefs);
    let save_prefs = prefs != latest_prefs;
    let file_types_changed = previous.editor_options.file_types != prefs.editor_options.file_types;
    let update_agc = agc_changed();
    let changes = pending().get_untracked();
    let tools_changed = toolchain_changed();
    let refresh_tools = tools_changed || saved_tools != draft;
    let cross_changed = saved_tools.arkui_x != draft.arkui_x;
    let sdk_changed = super::sdk::sdk_location_changed() || saved_tools.sdk_path != draft.sdk_path;
    let sdk_cfg_changed =
        super::sdk::sdk_config_changed() || sdk_changed || prefs.http_proxy != previous.http_proxy;
    let saved_toolchain = tools_changed || sdk_cfg_changed;
    let saved_settings = save_prefs
        || update_agc
        || quality_changed
        || mcp::changed()
        || assistant_draft::changed()
        || changes.ohpm_registry.is_some()
        || changes.retry_agc
        || changes.theme.is_some()
        || changes.appearance.is_some()
        || changes.language.is_some()
        || changes.log.is_some()
        || changes.keys.is_some();
    let saved_status = saved_settings_status_key(saved_toolchain, saved_settings);
    let ai_failed = std::cell::Cell::new(false);
    let persist = || -> open_deveco_core::CoreResult<()> {
        // Finish validating every draft before making changes to any page.
        crate::windows::settings::validate(&prefs)
            .map_err(open_deveco_core::CoreError::InvalidInput)?;
        let listener = mcp::prepare()?;
        quality_settings::validate().map_err(open_deveco_core::CoreError::InvalidInput)?;
        let ai_submission = match assistant_draft::prepare() {
            Ok(sub) => sub,
            Err(err) => {
                ai_failed.set(true);
                return Err(err);
            }
        };
        if sdk_cfg_changed {
            super::sdk::prepare_sdk_config()?;
        }
        if let Some(sub) = ai_submission
            && let Err(err) = assistant_draft::commit(sub)
        {
            ai_failed.set(true);
            return Err(err);
        }
        if tools_changed {
            services.project.save_toolchain_settings(&draft)?;
        }
        if sdk_cfg_changed {
            super::sdk::commit_sdk_config()?;
        }
        if let Some(keys) = &changes.keys {
            services.project.save_keymap(keys)?;
        }
        if let Some(lang) = changes.language {
            services.project.save_ui_locale(Some(lang.tag()))?;
        }
        if let Some(level) = changes.log {
            services.project.save_log_level(level)?;
        }
        if changes.appearance.is_some() || changes.theme.is_some() {
            crate::theme::persist(changes.appearance.clone(), draft_theme())?;
        } else {
            crate::theme::restore();
        }
        quality_settings::persist_preferences(|| {
            mcp::apply(listener)?;
            if save_prefs {
                services.project.save_preferences(&prefs)?;
            }
            Ok(())
        })?;
        if let Some(host) = changes.ohpm_registry.as_deref().map(str::trim) {
            services
                .project
                .save_ohpm_custom_host((!host.is_empty()).then_some(host))?;
        }
        Ok(())
    };
    let result = if update_agc {
        super::cloud::configure_adapter(&prefs.agc_cli, persist)
    } else {
        persist()
    };
    match result {
        Ok(()) => {
            let keymap_saved = changes.keys.is_some();
            if let Some(keys) = changes.keys {
                crate::workbench::apply_keymap(keys);
            }
            if let Some(lang) = changes.language {
                i18n::apply_locale(lang);
            }
            if let Some(level) = changes.log {
                services.log.set_level(level);
            }
            pending().set(Pending {
                keymap_saved,
                ..Pending::default()
            });
            if update_agc {
                crate::projects::other_windows(|| pending().update(|p| p.retry_agc = false));
            }
            services.device.configure_toolchain(&draft);
            let root = state().with(|s| s.project.root.clone());
            services.lsp.configure_workspace(&root, &draft);
            crate::store::notices::sync_preferences(&prefs.notifications);
            let mut dropped_detail = None;
            let power_save_mode = prefs.power_save_mode;
            let previous_power_save = previous.power_save_mode;
            state().update(|s| {
                if let Some(url) = &changes.ohpm_registry {
                    let host = url.trim().to_owned();
                    let enabled = !host.is_empty();
                    dropped_detail = super::ohpm::apply_saved_custom_host(s, enabled, host, true);
                }
                s.pref_persisted = db_prefs.clone();
                s.preferences = prefs.clone();
                s.pref_draft = prefs;
                s.memory_draft = MemoryDraft::from_settings(&s.preferences.developer_tools.memory);
                s.preference_error = None;
                if let Some(lang) = changes.language {
                    s.ui_language = lang;
                }
                if let Some(level) = changes.log {
                    s.log_level = level;
                }
                if tools_changed {
                    s.toolchain_persisted = draft.clone();
                } else {
                    s.toolchain_persisted = db_tools.clone();
                }
                s.toolchain_draft = draft.clone();
                s.toolchain_base = draft.clone();
                s.toolchain = draft;
                s.show_settings_modal = !close;
                s.status_message = StatusText::Key(saved_status);
                push_log(s, format!("[settings] {}", s.status_message.resolve()));
            });
            if file_types_changed {
                super::editor::refresh_file_type_languages();
            }
            if previous_power_save != power_save_mode {
                super::power_save::apply_preference(power_save_mode);
            }
            if close {
                assistant_draft::discard();
            }
            if let Some(pkg) = dropped_detail {
                super::ohpm::ohpm_detail::close_package(&pkg);
            }
            if let Some(url) = changes.ohpm_registry {
                crate::projects::other_windows(|| {
                    let mut dropped = None;
                    state().update(|s| {
                        let host = url.trim().to_owned();
                        let enabled = !host.is_empty();
                        dropped = super::ohpm::apply_saved_custom_host(s, enabled, host, true);
                    });
                    if let Some(pkg) = dropped {
                        super::ohpm::ohpm_detail::close_package(&pkg);
                    }
                });
            }
            crate::store::apply_editor_tabs();
            quality_settings::refresh();
            sync_settings();
            if cross_changed {
                super::arkui_x::commit_draft();
            }
            if sdk_changed {
                super::sdk::refresh_sdk_installed();
                super::migration::inputs_changed();
            }
            if refresh_tools {
                super::tree_view::refresh_libraries();
                native::prepare(false);
                refresh_devices();
            }
        }
        Err(err) => {
            report_toolchain_error("Failed to save toolchain settings modal", &err);
            if ai_failed.get() {
                state().update(|s| {
                    apply_target(s, &SettingsLocation::page(SettingsPage::Assistant));
                });
            }
        }
    }
}

pub(crate) fn sync_settings() {
    sync_windows(false);
}

// SDK Manager may have installed new content under an unchanged root.
pub(super) fn sync_sdk() {
    super::tree_view::refresh_libraries();
    super::migration::inputs_changed();
    sync_windows(true);
}

fn merge_value<T: Clone + PartialEq>(draft: &mut T, base: &T, incoming: &T) {
    if *draft == *base {
        draft.clone_from(incoming);
    }
}

fn merge_map<K, V>(draft: &mut BTreeMap<K, V>, base: &BTreeMap<K, V>, incoming: &BTreeMap<K, V>)
where
    K: Clone + Ord,
    V: Clone + PartialEq,
{
    let keys: BTreeSet<K> = base.keys().chain(incoming.keys()).cloned().collect();
    for key in keys {
        if draft.get(&key) == base.get(&key) {
            match incoming.get(&key) {
                Some(value) => {
                    draft.insert(key, value.clone());
                }
                None => {
                    draft.remove(&key);
                }
            }
        }
    }
}

fn merge_set<T: Clone + Ord>(draft: &mut BTreeSet<T>, base: &BTreeSet<T>, incoming: &BTreeSet<T>) {
    for item in base.symmetric_difference(incoming) {
        if incoming.contains(item) {
            draft.insert(item.clone());
        } else {
            draft.remove(item);
        }
    }
}

fn merge_external_tools(
    draft: &mut Vec<open_deveco_core::model::developer_tools::ExternalTool>,
    base: &[open_deveco_core::model::developer_tools::ExternalTool],
    incoming: &[open_deveco_core::model::developer_tools::ExternalTool],
) {
    let changed = draft
        .iter()
        .chain(base)
        .map(|tool| tool.workspace.clone())
        .filter(|root| {
            draft
                .iter()
                .filter(|tool| tool.workspace == *root)
                .ne(base.iter().filter(|tool| tool.workspace == *root))
        })
        .collect::<std::collections::HashSet<_>>();
    draft.retain(|tool| changed.contains(&tool.workspace));
    draft.extend(
        incoming
            .iter()
            .filter(|tool| !changed.contains(&tool.workspace))
            .cloned(),
    );
}

/// Merge committed preferences into a settings draft field by field.
/// Unmodified draft fields follow `incoming`; locally edited fields stay and
/// project-scoped collections merge per workspace so unrelated edits survive.
pub(crate) fn merge_preferences(
    draft: &mut IdePreferences,
    base: &IdePreferences,
    incoming: &IdePreferences,
) {
    macro_rules! merge_top {
        ($($field:ident),+ $(,)?) => {
            $(merge_value(&mut draft.$field, &base.$field, &incoming.$field);)+
        };
    }
    macro_rules! merge_group {
        ($group:ident: $($field:ident),+ $(,)?) => {
            $(merge_value(
                &mut draft.$group.$field,
                &base.$group.$field,
                &incoming.$group.$field,
            );)+
        };
    }
    merge_top!(
        breadcrumbs,
        breadcrumb_members,
        editor_font,
        fallback_font,
        font_size,
        line_height_percent,
        font_weight,
        bold_font_weight,
        tab_width,
        spaces,
        wrap,
        ligatures,
        format_on_save,
        spell_enabled,
        inlay_hints,
        inline_debug_values,
        git,
        pull,
        terminal_shell,
        external_terminal,
        http_proxy,
        agc_cli,
        pinned_stripe_tools,
        status_bar,
        toolbar,
        power_save_mode,
        branch_search_actions,
        branch_show_recent,
        branch_show_tags,
        branch_group_by_prefix,
    );
    merge_group!(interface: zoom_percent, font_size, font_family, red_green);
    merge_group!(application_agent: agreement_accepted);
    merge_group!(
        programming_agent:
        agreement_accepted,
        data_analysis_enabled
    );
    merge_group!(hilog: capacity);
    merge_group!(
        tree_view:
        show_members,
        file_nesting,
        nest_lock_files,
        nest_declaration_files,
        nest_headers,
        single_click_open,
        always_select_opened,
        folders_always_on_top,
        sort_mode,
        compact,
        show_excluded
    );
    merge_group!(
        editor_options:
        general,
        auto_import,
        folding,
        sticky_lines,
        smart_keys,
        editor_tabs,
        code_style,
        editorconfig,
        detect_indent,
        file_types,
        file_encodings,
        inlay_hint_languages
    );
    merge_group!(
        customization:
        colors,
        live_templates,
        postfix_templates,
        file_templates,
        todo
    );
    merge_group!(
        developer_tools:
        debugger,
        ohpm,
        hvigor,
        clangd_index,
        memory,
        graphics_profiler
    );
    merge_group!(
        maintenance:
        automatic,
        channel,
        ignored_version,
        show_memory,
        memory_warning_mb,
        show_tips_on_startup,
        satisfaction_survey_url
    );
    merge_group!(notifications: do_not_disturb);
    merge_map(
        &mut draft.local_scopes,
        &base.local_scopes,
        &incoming.local_scopes,
    );
    merge_map(
        &mut draft.find_history,
        &base.find_history,
        &incoming.find_history,
    );
    quality_settings::merge_profiles(draft, base, incoming);
    merge_map(
        &mut draft.inspection_highlighting,
        &base.inspection_highlighting,
        &incoming.inspection_highlighting,
    );
    merge_map(
        &mut draft.inspection_scopes,
        &base.inspection_scopes,
        &incoming.inspection_scopes,
    );
    merge_map(
        &mut draft.save_actions,
        &base.save_actions,
        &incoming.save_actions,
    );
    merge_map(
        &mut draft.terminal_env,
        &base.terminal_env,
        &incoming.terminal_env,
    );
    merge_map(
        &mut draft.unloaded_modules,
        &base.unloaded_modules,
        &incoming.unloaded_modules,
    );
    merge_set(
        &mut draft.dismissed_editor_banners,
        &base.dismissed_editor_banners,
        &incoming.dismissed_editor_banners,
    );
    merge_map(
        &mut draft.hilog.presets,
        &base.hilog.presets,
        &incoming.hilog.presets,
    );
    merge_map(
        &mut draft.maintenance.tip_feedback,
        &base.maintenance.tip_feedback,
        &incoming.maintenance.tip_feedback,
    );
    merge_set(
        &mut draft.notifications.muted_groups,
        &base.notifications.muted_groups,
        &incoming.notifications.muted_groups,
    );
    merge_set(
        &mut draft.developer_tools.cmake_sync,
        &base.developer_tools.cmake_sync,
        &incoming.developer_tools.cmake_sync,
    );
    merge_set(
        &mut draft.developer_tools.auto_sync,
        &base.developer_tools.auto_sync,
        &incoming.developer_tools.auto_sync,
    );
    merge_set(
        &mut draft.developer_tools.trusted_workspaces,
        &base.developer_tools.trusted_workspaces,
        &incoming.developer_tools.trusted_workspaces,
    );
    merge_external_tools(
        &mut draft.developer_tools.external_tools,
        &base.developer_tools.external_tools,
        &incoming.developer_tools.external_tools,
    );
}

/// Combine this window's memory with the latest persisted snapshot without
/// discarding values that only live in memory, such as the legacy SDK proxy.
fn effective_latest_preferences(
    db: &IdePreferences,
    saved: &IdePreferences,
    persisted: &IdePreferences,
) -> IdePreferences {
    let mut latest = saved.clone();
    macro_rules! pick_top {
        ($($field:ident),+ $(,)?) => {
            $(
                if db.$field != persisted.$field && db.$field != saved.$field {
                    latest.$field.clone_from(&db.$field);
                }
            )+
        };
    }
    macro_rules! pick_group {
        ($group:ident: $($field:ident),+ $(,)?) => {
            $(
                if db.$group.$field != persisted.$group.$field
                    && db.$group.$field != saved.$group.$field
                {
                    latest.$group.$field.clone_from(&db.$group.$field);
                }
            )+
        };
    }
    pick_top!(
        local_scopes,
        find_history,
        inspection_profiles,
        ide_inspection_profiles,
        new_project_inspection_profiles,
        new_project_inspection_scopes,
        inspection_highlighting,
        inspection_scopes,
        breadcrumbs,
        breadcrumb_members,
        save_actions,
        editor_font,
        fallback_font,
        font_size,
        line_height_percent,
        font_weight,
        bold_font_weight,
        tab_width,
        spaces,
        wrap,
        ligatures,
        format_on_save,
        spell_enabled,
        inlay_hints,
        inline_debug_values,
        git,
        pull,
        terminal_shell,
        external_terminal,
        terminal_env,
        http_proxy,
        agc_cli,
        pinned_stripe_tools,
        status_bar,
        toolbar,
        branch_search_actions,
        branch_show_recent,
        branch_show_tags,
        branch_group_by_prefix,
        unloaded_modules,
        dismissed_editor_banners,
    );
    pick_group!(hilog: capacity, presets);
    pick_group!(application_agent: agreement_accepted);
    pick_group!(programming_agent: agreement_accepted, data_analysis_enabled);
    pick_group!(interface: zoom_percent, font_size, font_family, red_green);
    pick_group!(notifications: do_not_disturb, muted_groups);
    pick_group!(
        tree_view:
        show_members,
        file_nesting,
        nest_lock_files,
        nest_declaration_files,
        nest_headers,
        single_click_open,
        always_select_opened,
        folders_always_on_top,
        sort_mode,
        compact,
        show_excluded
    );
    pick_group!(
        editor_options:
        general,
        auto_import,
        folding,
        sticky_lines,
        smart_keys,
        editor_tabs,
        code_style,
        editorconfig,
        file_types,
        file_encodings,
        inlay_hint_languages
    );
    pick_group!(
        customization:
        colors,
        live_templates,
        postfix_templates,
        file_templates,
        todo
    );
    pick_group!(
        developer_tools:
        debugger,
        ohpm,
        external_tools,
        hvigor,
        clangd_index,
        memory,
        graphics_profiler,
        cmake_sync,
        auto_sync,
        trusted_workspaces
    );
    pick_group!(
        maintenance:
        automatic,
        channel,
        ignored_version,
        show_memory,
        memory_warning_mb,
        show_tips_on_startup,
        tip_feedback,
        satisfaction_survey_url
    );
    latest
}

fn update_remote_preferences(s: &mut IdeState, incoming: &IdePreferences) {
    let previous_memory = s.preferences.developer_tools.memory.clone();
    merge_preferences(&mut s.pref_draft, &s.preferences, incoming);
    s.preferences = incoming.clone();
    let next_memory = s.pref_draft.developer_tools.memory.clone();
    s.memory_draft.sync_saved(&previous_memory, &next_memory);
}

fn sync_windows(reload_sdk: bool) {
    let (lang, level, prefs, tools) = state().with_untracked(|s| {
        (
            s.ui_language,
            s.log_level,
            s.preferences.clone(),
            s.toolchain.clone(),
        )
    });
    crate::projects::other_windows(|| {
        let (
            changed,
            sdk_changed,
            cross_changed,
            spelling_changed,
            power_changed,
            file_types_changed,
        ) = state().with_untracked(|s| {
            (
                s.toolchain != tools,
                s.toolchain.sdk_path != tools.sdk_path,
                s.toolchain.arkui_x != tools.arkui_x,
                s.preferences.spell_enabled != prefs.spell_enabled,
                s.preferences.power_save_mode != prefs.power_save_mode,
                s.preferences.editor_options.file_types != prefs.editor_options.file_types,
            )
        });
        crate::store::notices::sync_preferences(&prefs.notifications);
        state().update(|s| {
            update_remote_preferences(s, &prefs);
            update_remote_toolchain(s, &tools);
            s.ui_language = lang;
            s.log_level = level;
        });
        if file_types_changed {
            super::editor::refresh_file_type_languages();
        }
        if power_changed {
            super::power_save::apply_preference(prefs.power_save_mode);
        }
        if changed || reload_sdk {
            super::tree_view::refresh_libraries();
            let services = app_services();
            services.device.configure_toolchain(&tools);
            services
                .lsp
                .configure_workspace(&super::current_project_root(), &tools);
        }
        if cross_changed {
            super::arkui_x::probe();
        }
        if sdk_changed || reload_sdk {
            super::migration::inputs_changed();
        }
        if spelling_changed {
            super::lsp::refresh_inspections();
        }
    })
}

pub(crate) fn try_quick_preference(
    change: impl Fn(&mut IdePreferences),
) -> open_deveco_core::CoreResult<()> {
    let previous = preferences();
    let mut next = previous.clone();
    change(&mut next);
    let persisted = state().with_untracked(|s| s.pref_persisted.clone());
    let mut db = app_services().project.load_preferences()?;
    db.normalize_file_types();
    let latest = effective_latest_preferences(&db, &previous, &persisted);
    merge_preferences(&mut next, &previous, &latest);
    crate::windows::settings::sanitize(&mut next);
    let notice_prefs = next.notifications.clone();
    app_services().project.save_preferences(&next)?;
    state().update(|s| {
        let base = s.preferences.clone();
        let mut draft = s.pref_draft.clone();
        change(&mut draft);
        merge_preferences(&mut draft, &base, &next);
        let next_memory = draft.developer_tools.memory.clone();
        s.pref_persisted = db.clone();
        s.preferences = next;
        s.pref_draft = draft;
        s.memory_draft
            .sync_saved(&base.developer_tools.memory, &next_memory);
    });
    super::notices::sync_preferences(&notice_prefs);
    sync_settings();
    Ok(())
}

pub(crate) fn quick_preference(change: impl Fn(&mut IdePreferences)) {
    if let Err(error) = try_quick_preference(change) {
        super::welcome_error(error.to_string());
    }
}

fn right_pins() -> impl Iterator<Item = &'static str> {
    use RightPanelTab as R;
    [
        R::Notifications,
        R::Assistant,
        R::ApplicationAgent,
        R::Kits,
        R::DeviceFiles,
        R::Hvigor,
        R::AppAnalyzer,
        R::Previewer,
        R::GraphicsProfiler,
        R::Simulator,
    ]
    .into_iter()
    .map(R::i18n_key)
    .chain([BottomTab::ScreenMirroring.i18n_key()])
}

pub(super) fn default_stripe_pins() -> impl Iterator<Item = &'static str> {
    LeftToolTab::DEFAULT_PINNED
        .into_iter()
        .map(LeftToolTab::i18n_key)
        .chain(
            BottomTab::DEFAULT_PINNED
                .into_iter()
                .map(BottomTab::i18n_key),
        )
        .chain(right_pins())
}

pub fn stripe_tool_pinned(key: &str) -> bool {
    state().with(|s| {
        if let Some(pins) = &s.dock.saved.pins {
            return pins.contains(key);
        }
        // Old global preferences could only customize the left stripe.
        if let Some(pins) = &s.preferences.pinned_stripe_tools {
            return pins.contains(key) || right_pins().any(|k| k == key);
        }
        default_stripe_pins().any(|k| k == key)
    })
}

pub(super) fn inherited_pins(preferences: &IdePreferences) -> std::collections::BTreeSet<String> {
    if let Some(legacy) = &preferences.pinned_stripe_tools {
        legacy
            .iter()
            .cloned()
            .chain(right_pins().map(str::to_owned))
            .collect()
    } else {
        default_stripe_pins().map(str::to_owned).collect()
    }
}

pub fn toggle_stripe_pin(key: &str) {
    state().update(|s| {
        let removed = {
            let pins = s
                .dock
                .saved
                .pins
                .get_or_insert_with(|| inherited_pins(&s.preferences));
            if pins.remove(key) {
                true
            } else {
                pins.insert(key.to_owned());
                false
            }
        };
        if removed {
            s.dock.forget_recent(key);
        }
    });
}

pub fn reset_stripe_pins() {
    state().update(|s| {
        s.dock.saved.pins = Some(default_stripe_pins().map(str::to_owned).collect());
        s.dock.clear_temporary();
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use open_deveco_core::{
        AppServices, CoreResult, OutlineSymbol, ProjectInfo, ProjectService, ProjectTreeItem,
        RecentProjectRecord, ResourceEntry, model::InterfacePreferences,
    };

    #[test]
    fn maintenance_modified_tracks_each_page_fields() {
        use open_deveco_core::{MaintenanceSettings, UpdateChannel};
        let saved = MaintenanceSettings {
            automatic: false,
            channel: UpdateChannel::Stable,
            ignored_version: Some("2.0.0".into()),
            ..Default::default()
        };
        let mut draft = saved.clone();
        assert!(!maintenance_modified(
            SettingsPage::Updates,
            &draft,
            &saved,
            true
        ));
        assert!(!maintenance_modified(
            SettingsPage::System,
            &draft,
            &saved,
            true
        ));

        draft.ignored_version = None;
        assert!(maintenance_modified(
            SettingsPage::Updates,
            &draft,
            &saved,
            true
        ));
        assert!(!maintenance_modified(
            SettingsPage::System,
            &draft,
            &saved,
            true
        ));

        draft = saved.clone();
        draft.automatic = true;
        assert!(maintenance_modified(
            SettingsPage::Updates,
            &draft,
            &saved,
            true
        ));
        assert!(!maintenance_modified(
            SettingsPage::System,
            &draft,
            &saved,
            true
        ));

        draft = saved.clone();
        draft.channel = UpdateChannel::Preview;
        assert!(maintenance_modified(
            SettingsPage::Updates,
            &draft,
            &saved,
            true
        ));
        assert!(!maintenance_modified(
            SettingsPage::System,
            &draft,
            &saved,
            true
        ));

        draft = saved.clone();
        draft.show_memory = !saved.show_memory;
        assert!(maintenance_modified(
            SettingsPage::System,
            &draft,
            &saved,
            true
        ));
        assert!(!maintenance_modified(
            SettingsPage::System,
            &draft,
            &saved,
            false
        ));
        assert!(!maintenance_modified(
            SettingsPage::Updates,
            &draft,
            &saved,
            true
        ));

        draft = saved.clone();
        draft.memory_warning_mb = saved.memory_warning_mb.saturating_add(1);
        assert!(maintenance_modified(
            SettingsPage::System,
            &draft,
            &saved,
            true
        ));
        assert!(!maintenance_modified(
            SettingsPage::System,
            &draft,
            &saved,
            false
        ));
        assert!(!maintenance_modified(
            SettingsPage::Updates,
            &draft,
            &saved,
            true
        ));
    }

    #[test]
    fn unavailable_memory_sampling_preserves_saved_memory_settings() {
        let mut saved = IdePreferences::default();
        saved.maintenance.show_memory = true;
        saved.maintenance.memory_warning_mb = 512;
        let mut prefs = saved.clone();
        prefs.maintenance.show_memory = false;
        prefs.maintenance.memory_warning_mb = 0;
        prefs.maintenance.automatic = true;

        preserve_unavailable_memory_settings(&mut prefs, &saved, false);
        assert!(prefs.maintenance.show_memory);
        assert_eq!(prefs.maintenance.memory_warning_mb, 512);
        assert!(prefs.maintenance.automatic);

        let mut supported = saved.clone();
        supported.maintenance.show_memory = false;
        supported.maintenance.memory_warning_mb = 0;
        preserve_unavailable_memory_settings(&mut supported, &saved, true);
        assert!(!supported.maintenance.show_memory);
        assert_eq!(supported.maintenance.memory_warning_mb, 0);
    }

    #[test]
    fn unavailable_ide_heap_keeps_latest_values_while_build_tool_limits_change() {
        let mut saved = IdePreferences::default();
        saved.developer_tools.memory.ide_xms_mb = 512;
        saved.developer_tools.memory.ide_xmx_mb = 4096;
        let mut draft = saved.clone();
        draft.developer_tools.memory.hvigor_xmx_mb = 3072;
        let mut incoming = saved.clone();
        incoming.developer_tools.memory.ide_xmx_mb = 8192;
        merge_preferences(&mut draft, &saved, &incoming);
        preserve_unavailable_ide_heap_settings(&mut draft, &incoming);
        assert_eq!(draft.developer_tools.memory.ide_xms_mb, 512);
        assert_eq!(draft.developer_tools.memory.ide_xmx_mb, 8192);
        assert_eq!(draft.developer_tools.memory.hvigor_xmx_mb, 3072);
    }

    #[test]
    fn syncing_pages_preserves_dirty_update_reminder_and_adopts_remote_fields() {
        let mut saved = IdePreferences::default();
        saved.maintenance.ignored_version = Some("2.0.0".into());
        let mut draft = saved.clone();
        draft.maintenance.ignored_version = None;
        let mut incoming = saved.clone();
        incoming.maintenance.ignored_version = Some("3.0.0".into());
        incoming.maintenance.automatic = true;
        incoming.maintenance.show_memory = true;
        incoming.maintenance.show_tips_on_startup = true;
        incoming.maintenance.tip_feedback.insert("tip".into(), true);

        merge_preferences(&mut draft, &saved, &incoming);
        assert_eq!(draft.maintenance.ignored_version, None);
        assert!(draft.maintenance.automatic);
        assert!(draft.maintenance.show_memory);
        assert!(draft.maintenance.show_tips_on_startup);
        assert_eq!(draft.maintenance.tip_feedback.get("tip"), Some(&true));
    }

    #[test]
    fn simultaneous_project_tool_edits_preserve_local_drafts_and_remote_revocations() {
        use open_deveco_core::model::developer_tools::ExternalTool;
        let tool = |dir: &str| ExternalTool {
            workspace: PathBuf::from(dir),
            name: "Inspect".into(),
            ..Default::default()
        };
        let mut saved = IdePreferences::default();
        saved.developer_tools.external_tools = vec![tool("one"), tool("two")];
        let mut draft = saved.clone();
        draft.developer_tools.external_tools[0].name = "Test".into();
        draft.developer_tools.debugger.lldb_port = Some(2222);
        let mut other = saved.clone();
        other.developer_tools.external_tools = vec![tool("one"), tool("three")];
        other.developer_tools.hvigor.offline = true;
        merge_preferences(&mut draft, &saved, &other);
        assert_eq!(draft.developer_tools.external_tools.len(), 2);
        assert_eq!(draft.developer_tools.external_tools[0].name, "Test");
        assert_eq!(draft.developer_tools.external_tools[1], tool("three"));
        assert_eq!(draft.developer_tools.debugger.lldb_port, Some(2222));
        assert!(draft.developer_tools.hvigor.offline);
    }

    #[component]
    fn UpdateReminderDraftChecks() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::En);
        quick_preference(|p| p.maintenance.ignored_version = Some("2.0.0".into()));
        open_preferences();
        assert!(!settings_page_modified(SettingsPage::Updates));
        assert!(!settings_page_modified(SettingsPage::System));
        assert!(!settings_changed());

        edit_pref(|p| p.maintenance.ignored_version = None);
        assert!(settings_page_modified(SettingsPage::Updates));
        assert!(!settings_page_modified(SettingsPage::System));
        assert!(settings_changed());

        close_settings_modal();
        assert_eq!(
            preferences().maintenance.ignored_version.as_deref(),
            Some("2.0.0")
        );
        assert!(!settings_page_modified(SettingsPage::Updates));
        assert!(!settings_changed());

        select_settings_page(SettingsPage::Updates);
        edit_pref(|p| p.maintenance.ignored_version = None);
        apply_toolchain_draft();
        assert!(preferences().maintenance.ignored_version.is_none());
        assert!(!settings_page_modified(SettingsPage::Updates));
        assert!(!settings_changed());
        text("Update reminder draft state")
    }

    #[test]
    fn update_reminder_restore_cancel_and_apply_keep_dirty_state_consistent() -> Result<(), String>
    {
        let mut app = nsh_testing::Headless::start(nsh_engine::EngineConfig::new(
            nsh_testing::windowed_root::<UpdateReminderDraftChecks>(),
        ))
        .unwrap();
        app.wait_for("Update reminder draft state")
    }

    #[component]
    fn DraftChecks() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::En);
        open_preferences();
        let old = preferences().interface;
        let original_tools = current_toolchain();
        edit_pref(|p| p.interface.red_green = !old.red_green);
        set_build_jobs(if original_tools.build_jobs.map(|v| v.get()) == Some(2) {
            3
        } else {
            2
        });
        assert!(settings_page_modified(SettingsPage::Appearance));
        assert!(settings_page_modified(SettingsPage::Toolchains));
        assert!(settings_page_modified(SettingsPage::Build));
        assert!(!settings_page_modified(SettingsPage::Font));
        let old_tools = preferences().developer_tools;
        edit_pref(|p| p.developer_tools.debugger.lldb_port = Some(0));
        apply_toolchain_draft();
        assert!(preference_error().is_some());
        assert!(settings_page_modified(SettingsPage::Debugger));
        assert_eq!(preferences().developer_tools, old_tools);
        edit_pref(|p| p.developer_tools.debugger.lldb_port = Some(1234));
        set_draft_ohpm_registry("https://:0".into());
        apply_toolchain_draft();
        assert!(preference_error().is_some());
        assert!(settings_page_modified(SettingsPage::Ohpm));
        assert_eq!(preferences().developer_tools, old_tools);
        set_draft_ohpm_registry("https://registry.example.org".into());
        mcp::edit(|s| s.enabled = true);
        mcp::set_port("65536");
        apply_toolchain_draft();
        assert!(preference_error().is_some());
        assert!(show_settings_modal());
        assert_eq!(preferences().interface, old);
        assert_eq!(current_toolchain(), original_tools);
        assert!(settings_changed());
        assert_eq!(mcp::port(), "65536");
        close_settings_modal();
        assert!(!settings_changed());
        text("Drafts discarded")
    }

    #[test]
    fn invalid_mcp_configuration_keeps_the_other_pages_in_the_draft() -> Result<(), String> {
        let mut app = nsh_testing::Headless::start(nsh_engine::EngineConfig::new(
            nsh_testing::windowed_root::<DraftChecks>(),
        ))
        .unwrap();
        app.wait_for("Drafts discarded")
    }

    #[test]
    fn syncing_zoom_respects_unapplied_font_edits() {
        let saved = IdePreferences::default();
        let mut draft = saved.clone();
        draft.interface.font_size = 18;
        let mut incoming = saved.clone();
        incoming.interface = InterfacePreferences {
            zoom_percent: 125,
            font_size: 16,
            font_family: "Arial".into(),
            red_green: true,
        };
        merge_preferences(&mut draft, &saved, &incoming);
        assert_eq!(
            draft.interface,
            InterfacePreferences {
                font_size: 18,
                ..incoming.interface
            }
        );
    }

    #[test]
    fn merging_preferences_keeps_local_appearance_and_adopts_remote_navigation() {
        use open_deveco_core::BreadcrumbPosition;
        let base = IdePreferences::default();
        let mut draft = base.clone();
        draft.interface.font_size = 18;
        draft.tree_view.show_members = true;
        draft.bold_font_weight = 600;
        draft.fallback_font = "Local Fallback".into();
        let mut incoming = base.clone();
        incoming.breadcrumbs = BreadcrumbPosition::Bottom;
        incoming.breadcrumb_members = false;
        incoming.editor_font = "Menlo".into();
        incoming.fallback_font = "PingFang SC".into();
        incoming.font_weight = 300;
        incoming.bold_font_weight = 800;
        incoming.tree_view.show_members = false;
        merge_preferences(&mut draft, &base, &incoming);
        assert_eq!(draft.interface.font_size, 18);
        assert_eq!(draft.breadcrumbs, BreadcrumbPosition::Bottom);
        assert!(!draft.breadcrumb_members);
        assert_eq!(draft.editor_font, "Menlo");
        assert_eq!(draft.fallback_font, "Local Fallback");
        assert_eq!(draft.font_weight, 300);
        assert_eq!(draft.bold_font_weight, 600);
        assert!(draft.tree_view.show_members);
    }

    #[test]
    fn merging_preferences_keeps_local_navigation_edits_and_member_toggle() {
        use open_deveco_core::BreadcrumbPosition;
        let base = IdePreferences::default();
        let mut draft = base.clone();
        draft.breadcrumbs = BreadcrumbPosition::Hidden;
        draft.breadcrumb_members = false;
        let mut incoming = base.clone();
        incoming.breadcrumbs = BreadcrumbPosition::Bottom;
        incoming.breadcrumb_members = true;
        incoming.tree_view.show_members = true;
        incoming.interface.red_green = true;
        incoming.fallback_font = "PingFang SC".into();
        merge_preferences(&mut draft, &base, &incoming);
        assert_eq!(draft.breadcrumbs, BreadcrumbPosition::Hidden);
        assert!(!draft.breadcrumb_members);
        assert!(draft.tree_view.show_members);
        assert!(draft.interface.red_green);
        assert_eq!(draft.fallback_font, "PingFang SC");
    }

    #[test]
    fn merging_preferences_merges_workspace_scoped_entries() {
        let base = IdePreferences::default();
        let mut draft = base.clone();
        draft.terminal_env.insert("LOCAL".into(), "one".into());
        draft
            .developer_tools
            .cmake_sync
            .insert(PathBuf::from("/mine"));
        draft.maintenance.tip_feedback.insert("tip".into(), true);
        let mut incoming = base.clone();
        incoming.terminal_env.insert("REMOTE".into(), "two".into());
        incoming
            .developer_tools
            .cmake_sync
            .insert(PathBuf::from("/theirs"));
        incoming
            .maintenance
            .tip_feedback
            .insert("other".into(), false);
        merge_preferences(&mut draft, &base, &incoming);
        assert_eq!(
            draft.terminal_env.get("LOCAL").map(String::as_str),
            Some("one")
        );
        assert_eq!(
            draft.terminal_env.get("REMOTE").map(String::as_str),
            Some("two")
        );
        assert!(
            draft
                .developer_tools
                .cmake_sync
                .contains(&PathBuf::from("/mine"))
        );
        assert!(
            draft
                .developer_tools
                .cmake_sync
                .contains(&PathBuf::from("/theirs"))
        );
        assert_eq!(draft.maintenance.tip_feedback.get("tip"), Some(&true));
        assert_eq!(draft.maintenance.tip_feedback.get("other"), Some(&false));
    }

    #[test]
    fn effective_latest_preferences_keeps_in_memory_values_and_adopts_external_writes() {
        use open_deveco_core::BreadcrumbPosition;
        let saved = IdePreferences {
            http_proxy: "http://legacy.invalid".into(),
            ..Default::default()
        };
        let persisted = IdePreferences::default();
        let mut external = persisted.clone();
        external.breadcrumbs = BreadcrumbPosition::Bottom;
        external.breadcrumb_members = false;
        external.tree_view.show_members = true;
        let latest = effective_latest_preferences(&external, &saved, &persisted);
        assert_eq!(latest.http_proxy, "http://legacy.invalid");
        assert_eq!(latest.breadcrumbs, BreadcrumbPosition::Bottom);
        assert!(!latest.breadcrumb_members);
        assert!(latest.tree_view.show_members);

        let unchanged = effective_latest_preferences(&persisted, &saved, &persisted);
        assert_eq!(unchanged, saved);
    }

    fn toolchain(node: Option<&str>, jobs: Option<u16>) -> ToolchainSettings {
        ToolchainSettings {
            node_path: node.map(str::to_owned),
            build_jobs: jobs.and_then(std::num::NonZeroU16::new),
            ..Default::default()
        }
    }

    #[test]
    fn toolchain_merge_adopts_remote_fields_and_preserves_local_edits() {
        let saved = toolchain(Some("/bin/x"), None);
        let mut draft = saved.clone();
        draft.build_jobs = std::num::NonZeroU16::new(4);
        let latest = toolchain(Some("/bin/y"), None);
        let mut base = saved.clone();

        let conflicts = merge_toolchain(&mut draft, &mut base, &latest);
        assert!(conflicts.is_empty());
        assert_eq!(draft.build_jobs.map(|n| n.get()), Some(4));
        assert_eq!(draft.node_path.as_deref(), Some("/bin/y"));
        assert_eq!(base, latest);
    }

    #[test]
    fn toolchain_merge_reports_same_field_conflict_without_overwriting_draft() {
        let saved = toolchain(Some("/bin/x"), None);
        let mut draft = saved.clone();
        draft.node_path = Some("/bin/mine".into());
        let latest = toolchain(Some("/bin/theirs"), None);
        let mut base = saved.clone();

        assert_eq!(
            merge_toolchain(&mut draft, &mut base, &latest),
            vec![ToolchainField::NodePath]
        );
        assert_eq!(draft.node_path.as_deref(), Some("/bin/mine"));
        assert_eq!(base.node_path.as_deref(), Some("/bin/x"));
        assert_eq!(latest.node_path.as_deref(), Some("/bin/theirs"));
    }

    #[test]
    fn toolchain_merge_converges_equal_local_and_remote_edits() {
        let saved = toolchain(Some("/bin/x"), None);
        let mut draft = toolchain(Some("/bin/y"), None);
        let latest = toolchain(Some("/bin/y"), None);
        let mut base = saved;

        assert!(merge_toolchain(&mut draft, &mut base, &latest).is_empty());
        assert_eq!(draft.node_path.as_deref(), Some("/bin/y"));
        assert_eq!(base, latest);
    }

    #[test]
    fn effective_latest_toolchain_keeps_detected_defaults_and_adopts_external_writes() {
        let saved = ToolchainSettings {
            sdk_path: Some("/detected/sdk".into()),
            node_path: Some("/bin/x".into()),
            ..Default::default()
        };
        let persisted = ToolchainSettings {
            node_path: Some("/bin/x".into()),
            ..Default::default()
        };
        let external = ToolchainSettings {
            node_path: Some("/bin/y".into()),
            ..Default::default()
        };

        let latest = effective_latest_toolchain(&external, &saved, &persisted);
        assert_eq!(latest.sdk_path.as_deref(), Some("/detected/sdk"));
        assert_eq!(latest.node_path.as_deref(), Some("/bin/y"));

        let unchanged = effective_latest_toolchain(&persisted, &saved, &persisted);
        assert_eq!(unchanged, saved);
    }

    #[component]
    fn ToolchainSyncChecks() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::En);
        let draft_jobs =
            || crate::store::state().with(|s| s.toolchain_draft.build_jobs.map(|n| n.get()));
        let base = toolchain(Some("/bin/x"), None);
        let remote = toolchain(Some("/bin/y"), None);

        // Two windows edit different fields: later Apply keeps both changes.
        test_seed_toolchain(base.clone());
        open_toolchain_settings();
        set_build_jobs(4);
        test_sync_toolchain_merge(remote.clone());
        assert!(toolchain_changed());
        assert!(!toolchain_has_conflict());
        assert_eq!(draft_node_path(), "/bin/y");
        assert_eq!(draft_jobs(), Some(4));
        apply_toolchain_draft();
        assert_eq!(current_toolchain().node_path.as_deref(), Some("/bin/y"));
        assert_eq!(current_toolchain().build_jobs.map(|n| n.get()), Some(4));
        assert!(!toolchain_changed());
        assert!(!toolchain_has_conflict());

        // Cancel discards local edits but keeps the path committed remotely.
        test_seed_toolchain(base.clone());
        open_toolchain_settings();
        set_build_jobs(6);
        test_sync_toolchain_merge(remote.clone());
        close_settings_modal();
        assert_eq!(current_toolchain().node_path.as_deref(), Some("/bin/y"));
        assert_eq!(current_toolchain().build_jobs, None);
        assert_eq!(draft_node_path(), "/bin/y");
        assert_eq!(draft_jobs(), None);
        open_toolchain_settings();
        assert_eq!(draft_node_path(), "/bin/y");
        assert_eq!(draft_jobs(), None);
        assert!(!toolchain_has_conflict());

        // Same-field edits require an explicit choice before writing.
        test_seed_toolchain(base.clone());
        open_toolchain_settings();
        set_draft_node_path("/bin/mine".into());
        test_sync_toolchain_merge(remote.clone());
        assert!(toolchain_has_conflict());
        assert_eq!(draft_node_path(), "/bin/mine");
        assert_eq!(current_toolchain().node_path.as_deref(), Some("/bin/y"));
        apply_toolchain_draft();
        assert!(toolchain_has_conflict());
        assert_eq!(draft_node_path(), "/bin/mine");
        assert_eq!(current_toolchain().node_path.as_deref(), Some("/bin/y"));
        assert!(toolchain_changed());
        resolve_toolchain_conflict_keep_saved();
        assert!(!toolchain_has_conflict());
        assert_eq!(draft_node_path(), "/bin/y");
        assert!(!toolchain_changed());
        apply_toolchain_draft();
        assert_eq!(current_toolchain().node_path.as_deref(), Some("/bin/y"));
        assert!(!toolchain_has_conflict());

        test_seed_toolchain(base);
        open_toolchain_settings();
        set_draft_node_path("/bin/mine".into());
        test_sync_toolchain_merge(remote);
        assert!(toolchain_has_conflict());
        resolve_toolchain_conflict_keep_local();
        assert!(!toolchain_has_conflict());
        assert_eq!(draft_node_path(), "/bin/mine");
        assert!(toolchain_changed());
        apply_toolchain_draft();
        assert_eq!(current_toolchain().node_path.as_deref(), Some("/bin/mine"));
        assert!(!toolchain_changed());
        assert!(!toolchain_has_conflict());
        text("Toolchain sync checks")
    }

    #[test]
    fn toolchain_sync_merges_fields_and_resolves_same_field_conflicts() -> Result<(), String> {
        let mut app = nsh_testing::Headless::start(nsh_engine::EngineConfig::new(
            nsh_testing::windowed_root::<ToolchainSyncChecks>(),
        ))
        .unwrap();
        app.wait_for("Toolchain sync checks")
    }

    struct RestoreAiServices(open_deveco_core::AppServices);
    impl Drop for RestoreAiServices {
        fn drop(&mut self) {
            crate::services::set_app_services(self.0.clone());
        }
    }

    #[derive(Default)]
    struct SpyAiService {
        settings: std::sync::Mutex<open_deveco_core::ai::AiSettings>,
        keys: std::sync::Mutex<(String, String)>,
        creds: std::sync::Mutex<open_deveco_core::ai::CredentialState>,
        revision: std::sync::atomic::AtomicU64,
        configure_calls: std::sync::atomic::AtomicUsize,
        reject_with: std::sync::Mutex<Option<String>>,
    }

    impl SpyAiService {
        fn with_initial(settings: open_deveco_core::ai::AiSettings, api_key: &str) -> Self {
            use open_deveco_core::ai::{CredentialState, CredentialStatus};
            let creds = CredentialState {
                api: if api_key.is_empty() {
                    CredentialStatus::Empty
                } else {
                    CredentialStatus::Stored
                },
                ..Default::default()
            };
            Self {
                settings: std::sync::Mutex::new(settings),
                keys: std::sync::Mutex::new((api_key.to_owned(), String::new())),
                creds: std::sync::Mutex::new(creds),
                revision: std::sync::atomic::AtomicU64::new(1),
                configure_calls: std::sync::atomic::AtomicUsize::new(0),
                reject_with: std::sync::Mutex::new(None),
            }
        }

        fn calls(&self) -> usize {
            self.configure_calls
                .load(std::sync::atomic::Ordering::Acquire)
        }

        fn keys(&self) -> (String, String) {
            self.keys.lock().unwrap().clone()
        }

        fn bump_remote(&self, model: &str) {
            self.settings.lock().unwrap().model = model.to_owned();
            self.revision
                .fetch_add(1, std::sync::atomic::Ordering::AcqRel);
        }
    }

    impl open_deveco_core::ai::AiService for SpyAiService {
        fn provider(
            &self,
        ) -> open_deveco_core::CoreResult<std::sync::Arc<dyn open_deveco_core::ai::AiProvider>>
        {
            Err(open_deveco_core::CoreError::NotImplemented("mock"))
        }

        fn settings(&self) -> open_deveco_core::ai::AiSettings {
            self.settings.lock().unwrap().clone()
        }

        fn revision(&self) -> u64 {
            self.revision.load(std::sync::atomic::Ordering::Acquire)
        }

        fn credential_state(&self) -> open_deveco_core::ai::CredentialState {
            *self.creds.lock().unwrap()
        }

        fn configure(
            &self,
            settings: open_deveco_core::ai::AiSettings,
            key: String,
        ) -> open_deveco_core::CoreResult<()> {
            self.configure_with_mcp(settings, key, String::new())
        }

        fn configure_with_mcp(
            &self,
            settings: open_deveco_core::ai::AiSettings,
            key: String,
            mcp_key: String,
        ) -> open_deveco_core::CoreResult<()> {
            self.configure_calls
                .fetch_add(1, std::sync::atomic::Ordering::AcqRel);
            if let Some(msg) = self.reject_with.lock().unwrap().clone() {
                return Err(open_deveco_core::CoreError::InvalidInput(msg));
            }
            {
                let mut stored_keys = self.keys.lock().unwrap();
                if !key.is_empty() {
                    stored_keys.0 = key;
                }
                if settings.mcp_endpoint.is_empty() {
                    stored_keys.1.clear();
                } else if !mcp_key.is_empty() {
                    stored_keys.1 = mcp_key;
                }
                let mut creds = self.creds.lock().unwrap();
                creds.api = if stored_keys.0.is_empty() {
                    open_deveco_core::ai::CredentialStatus::Empty
                } else {
                    open_deveco_core::ai::CredentialStatus::Stored
                };
                creds.mcp = if stored_keys.1.is_empty() {
                    open_deveco_core::ai::CredentialStatus::Empty
                } else {
                    open_deveco_core::ai::CredentialStatus::Stored
                };
            }
            *self.settings.lock().unwrap() = settings;
            self.revision
                .fetch_add(1, std::sync::atomic::Ordering::AcqRel);
            Ok(())
        }

        fn configure_checked(
            &self,
            expected_revision: u64,
            settings: open_deveco_core::ai::AiSettings,
            key: String,
            mcp_key: String,
        ) -> open_deveco_core::CoreResult<bool> {
            if self.revision.load(std::sync::atomic::Ordering::Acquire) != expected_revision {
                self.configure_calls
                    .fetch_add(1, std::sync::atomic::Ordering::AcqRel);
                return Ok(false);
            }
            self.configure_with_mcp(settings, key, mcp_key)?;
            Ok(true)
        }
    }

    #[component]
    fn AiDraftLifecycleChecks() -> impl IntoElement {
        use open_deveco_core::ai::{AiService as _, AiSettings, Provider};
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::En);

        let old = crate::services::default_services();
        let _restore = RestoreAiServices(old.clone());
        let spy = std::sync::Arc::new(SpyAiService::with_initial(
            AiSettings {
                enabled: true,
                provider: Provider::OpenAi,
                endpoint: "https://api.openai.com/v1".into(),
                model: "gpt-initial".into(),
                instructions: "Initial rules".into(),
                ..Default::default()
            },
            "key-initial",
        ));
        crate::services::set_app_services(open_deveco_core::AppServices {
            ai: Some(spy.clone()),
            ..old
        });

        select_settings_page(SettingsPage::Assistant);
        let draft = assistant_draft::ensure();
        assert!(!assistant_draft::changed());
        assert!(!settings_page_modified(SettingsPage::Assistant));
        assert!(!settings_changed());

        // Edit AI fields only -> dirty flag set; switching pages keeps draft intact; revert clears dirty.
        draft.update(|d| {
            d.model = "gpt-draft".into();
            d.rules = "Draft rules".into();
            d.key = "key-draft".into();
        });
        assert!(assistant_draft::changed());
        assert!(settings_page_modified(SettingsPage::Assistant));
        assert!(!settings_page_modified(SettingsPage::Appearance));
        assert!(settings_changed());

        select_settings_page(SettingsPage::Appearance);
        assert_eq!(settings_page(), SettingsPage::Appearance);
        assert!(settings_page_modified(SettingsPage::Assistant));
        assert!(settings_changed());
        select_settings_page(SettingsPage::Assistant);
        assert_eq!(draft.with_untracked(|d| d.model.clone()), "gpt-draft");
        assert_eq!(draft.with_untracked(|d| d.rules.clone()), "Draft rules");
        assert_eq!(draft.with_untracked(|d| d.key.clone()), "key-draft");

        // Reverting back to saved clears dirty markers cleanly.
        draft.update(|d| {
            d.model = "gpt-initial".into();
            d.rules = "Initial rules".into();
            d.key.clear();
        });
        assert!(!assistant_draft::changed());
        assert!(!settings_page_modified(SettingsPage::Assistant));
        assert!(!settings_changed());

        // Validation failure blocks closing on OK, jumps to Assistant page, and preserves draft.
        select_settings_page(SettingsPage::Appearance);
        draft.update(|d| {
            d.model = "gpt-validated".into();
            d.transport = assistant_draft::AssistantTransport::Http;
            d.mcp.clear();
        });
        save_toolchain_modal();
        assert!(show_settings_modal());
        assert_eq!(settings_page(), SettingsPage::Assistant);
        assert!(preference_error().is_some());
        assert_eq!(spy.calls(), 0);
        assert_eq!(draft.with_untracked(|d| d.model.clone()), "gpt-validated");

        // Fix validation -> Apply persists once, clears dirty, keeps Settings open.
        draft.update(|d| {
            d.transport = assistant_draft::AssistantTransport::Off;
            d.rules = "Applied rules".into();
            d.key = "key-applied".into();
        });
        apply_toolchain_draft();
        assert!(show_settings_modal());
        assert_eq!(spy.calls(), 1);
        assert_eq!(spy.settings().model, "gpt-validated");
        assert_eq!(spy.settings().instructions, "Applied rules");
        assert_eq!(spy.keys().0, "key-applied");
        assert!(!assistant_draft::changed());
        assert!(!settings_changed());

        // Cancel discards subsequent edits without touching active model, rules, or credentials.
        draft.update(|d| {
            d.model = "gpt-cancelled".into();
            d.rules = "Cancelled rules".into();
            d.key = "key-cancelled".into();
        });
        assert!(assistant_draft::changed());
        close_settings_modal();
        assert!(!show_settings_modal());
        assert_eq!(spy.calls(), 1);
        assert_eq!(spy.settings().model, "gpt-validated");
        assert_eq!(spy.settings().instructions, "Applied rules");
        assert_eq!(spy.keys().0, "key-applied");

        // Reopen loads applied config, edit, and OK writes exactly once and closes Settings.
        select_settings_page(SettingsPage::Assistant);
        let draft = assistant_draft::ensure();
        assert_eq!(draft.with_untracked(|d| d.model.clone()), "gpt-validated");
        assert_eq!(draft.with_untracked(|d| d.key.clone()), "");
        draft.update(|d| {
            d.model = "gpt-ok".into();
            d.rules = "OK rules".into();
            d.key = "key-ok".into();
        });
        save_toolchain_modal();
        assert!(!show_settings_modal());
        assert!(!assistant_draft::changed());
        assert_eq!(spy.calls(), 2);
        assert_eq!(spy.settings().model, "gpt-ok");
        assert_eq!(spy.settings().instructions, "OK rules");
        assert_eq!(spy.keys().0, "key-ok");

        // Conflict preserves local draft, switches to Assistant, and flags conflict without closing.
        select_settings_page(SettingsPage::Appearance);
        let draft = assistant_draft::ensure();
        draft.update(|d| {
            d.model = "gpt-conflict-draft".into();
        });
        spy.bump_remote("gpt-remote");
        save_toolchain_modal();
        assert!(show_settings_modal());
        assert_eq!(settings_page(), SettingsPage::Assistant);
        assert!(draft.with_untracked(|d| d.conflict));
        assert_eq!(
            draft.with_untracked(|d| d.model.clone()),
            "gpt-conflict-draft"
        );
        close_settings_modal();

        // Concurrent plugin MCP trust changes after opening Settings must not be overwritten.
        let trust_entry = open_deveco_core::PluginContextServerTrust {
            plugin_id: "zed.demo".into(),
            server_name: "ctx-mcp".into(),
            trusted: true,
        };
        let initial_draft = assistant_draft::AssistantFormDraft::from_service();
        spy.settings.lock().unwrap().trusted_plugin_mcp = vec![trust_entry.clone()];
        let submission = initial_draft.build_submission().unwrap();
        assert_eq!(submission.settings.trusted_plugin_mcp, vec![trust_entry]);

        text("AI draft lifecycle checks")
    }

    #[test]
    fn ai_assistant_draft_integrates_with_settings_apply_ok_cancel_and_validation()
    -> Result<(), String> {
        let mut app = nsh_testing::Headless::start(nsh_engine::EngineConfig::new(
            nsh_testing::windowed_root::<AiDraftLifecycleChecks>(),
        ))
        .unwrap();
        app.wait_for("AI draft lifecycle checks")
    }

    static SHARED_PREFS: std::sync::LazyLock<std::sync::Arc<std::sync::Mutex<IdePreferences>>> =
        std::sync::LazyLock::new(|| {
            std::sync::Arc::new(std::sync::Mutex::new(IdePreferences::default()))
        });

    fn shared_prefs() -> &'static std::sync::Arc<std::sync::Mutex<IdePreferences>> {
        &SHARED_PREFS
    }

    struct SharedPrefsProject {
        prefs: std::sync::Arc<std::sync::Mutex<IdePreferences>>,
        tools: std::sync::Arc<std::sync::Mutex<ToolchainSettings>>,
        saves: std::sync::Arc<std::sync::Mutex<(usize, usize)>>,
    }

    impl ProjectService for SharedPrefsProject {
        fn name(&self) -> &'static str {
            "shared-prefs-project"
        }
        fn detect_project(&self, root: &std::path::Path) -> CoreResult<ProjectInfo> {
            Ok(ProjectInfo {
                arkui_x: None,
                name: "Shared prefs".into(),
                root: root.to_path_buf(),
                bundle_name: None,
                modules: Vec::new(),
                products: Vec::new(),
                build_modes: Vec::new(),
            })
        }
        fn list_recent_projects(&self) -> CoreResult<Vec<RecentProjectRecord>> {
            Ok(Vec::new())
        }
        fn save_recent_project(&self, _: &ProjectInfo) -> CoreResult<()> {
            Ok(())
        }
        fn list_project_files(&self, _: &std::path::Path) -> CoreResult<Vec<ProjectTreeItem>> {
            Ok(Vec::new())
        }
        fn read_project_file(&self, _: &std::path::Path) -> CoreResult<String> {
            Ok(String::new())
        }
        fn write_project_file(&self, _: &std::path::Path, _: &str) -> CoreResult<()> {
            Ok(())
        }
        fn rename_project_file(&self, _: &std::path::Path, _: &std::path::Path) -> CoreResult<()> {
            Ok(())
        }
        fn create_project_entry(
            &self,
            _: &std::path::Path,
            _: &std::path::Path,
            _: bool,
        ) -> CoreResult<()> {
            Ok(())
        }
        fn delete_project_entry(&self, _: &std::path::Path, _: &std::path::Path) -> CoreResult<()> {
            Ok(())
        }
        fn index_resources(&self, _: &std::path::Path) -> CoreResult<Vec<ResourceEntry>> {
            Ok(Vec::new())
        }
        fn extract_outline(&self, _: &std::path::Path, _: &str) -> CoreResult<Vec<OutlineSymbol>> {
            Ok(Vec::new())
        }
        fn load_toolchain_settings(&self) -> CoreResult<ToolchainSettings> {
            Ok(self.tools.lock().unwrap().clone())
        }
        fn save_toolchain_settings(&self, tools: &ToolchainSettings) -> CoreResult<()> {
            *self.tools.lock().unwrap() = tools.clone();
            self.saves.lock().unwrap().1 += 1;
            Ok(())
        }
        fn load_ui_locale(&self) -> CoreResult<Option<String>> {
            Ok(None)
        }
        fn save_ui_locale(&self, _: Option<&str>) -> CoreResult<()> {
            Ok(())
        }
        fn load_log_level(&self) -> CoreResult<Option<String>> {
            Ok(None)
        }
        fn save_log_level(&self, _: LogRecordLevel) -> CoreResult<()> {
            Ok(())
        }
        fn detect_toolchain_settings(&self) -> CoreResult<ToolchainSettings> {
            Ok(ToolchainSettings::default())
        }
        fn watch_workspace(&self, _: &std::path::Path) -> CoreResult<()> {
            Ok(())
        }
        fn take_workspace_changed(&self) -> bool {
            false
        }
        fn resolve_resource(&self, _: &std::path::Path, _: &str) -> CoreResult<Option<String>> {
            Ok(None)
        }
        fn load_preferences(&self) -> CoreResult<IdePreferences> {
            Ok(self.prefs.lock().unwrap().clone())
        }
        fn save_preferences(&self, prefs: &IdePreferences) -> CoreResult<()> {
            *self.prefs.lock().unwrap() = prefs.clone();
            self.saves.lock().unwrap().0 += 1;
            Ok(())
        }
    }

    #[component]
    fn SharedNavigationChecks() -> impl IntoElement {
        use open_deveco_core::BreadcrumbPosition;
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::En);

        // Window A keeps an unapplied appearance draft while window B commits navigation.
        open_preferences();
        edit_pref(|p| p.interface.font_size = 20);
        let mut remote = preferences();
        remote.breadcrumbs = BreadcrumbPosition::Bottom;
        remote.breadcrumb_members = false;
        remote.tree_view.show_members = true;
        *shared_prefs().lock().unwrap() = remote.clone();
        test_sync_preferences_merge(remote);
        assert_eq!(draft_pref(|p| p.interface.font_size), 20);
        assert_eq!(draft_pref(|p| p.breadcrumbs), BreadcrumbPosition::Bottom);
        assert!(!draft_pref(|p| p.breadcrumb_members));
        apply_toolchain_draft();
        assert_eq!(preferences().interface.font_size, 20);
        assert_eq!(preferences().breadcrumbs, BreadcrumbPosition::Bottom);
        assert!(!preferences().breadcrumb_members);
        assert!(preferences().tree_view.show_members);
        assert_eq!(shared_prefs().lock().unwrap().interface.font_size, 20);
        assert_eq!(
            shared_prefs().lock().unwrap().breadcrumbs,
            BreadcrumbPosition::Bottom
        );
        assert!(!settings_changed());
        close_settings_modal();

        // A writer updates SQLite without broadcasting while A has a draft open.
        open_preferences();
        edit_pref(|p| p.interface.font_size = 22);
        {
            let mut db = shared_prefs().lock().unwrap();
            db.breadcrumbs = BreadcrumbPosition::Hidden;
            db.interface.zoom_percent = 125;
        }
        apply_toolchain_draft();
        assert_eq!(preferences().interface.font_size, 22);
        assert_eq!(preferences().interface.zoom_percent, 125);
        assert_eq!(preferences().breadcrumbs, BreadcrumbPosition::Hidden);
        assert_eq!(
            shared_prefs().lock().unwrap().breadcrumbs,
            BreadcrumbPosition::Hidden
        );
        assert_eq!(shared_prefs().lock().unwrap().interface.font_size, 22);
        assert!(!settings_changed());

        // Cancel drops only local edits and keeps the committed navigation baseline.
        let mut committed = preferences();
        committed.breadcrumbs = BreadcrumbPosition::Top;
        committed.breadcrumb_members = true;
        *shared_prefs().lock().unwrap() = committed.clone();
        test_sync_preferences_merge(committed);
        edit_pref(|p| p.interface.font_size = 30);
        assert_eq!(draft_pref(|p| p.breadcrumbs), BreadcrumbPosition::Top);
        assert!(draft_pref(|p| p.breadcrumb_members));
        close_settings_modal();
        assert!(!settings_changed());
        assert_eq!(preferences().interface.font_size, 22);
        assert_eq!(preferences().breadcrumbs, BreadcrumbPosition::Top);
        assert_eq!(
            shared_prefs().lock().unwrap().breadcrumbs,
            BreadcrumbPosition::Top
        );
        open_preferences();
        assert_eq!(draft_pref(|p| p.interface.font_size), 22);
        assert_eq!(draft_pref(|p| p.breadcrumbs), BreadcrumbPosition::Top);
        assert!(draft_pref(|p| p.breadcrumb_members));
        edit_pref(|p| p.interface.font_size = 24);
        apply_toolchain_draft();
        assert_eq!(preferences().interface.font_size, 24);
        assert_eq!(preferences().breadcrumbs, BreadcrumbPosition::Top);
        assert_eq!(
            shared_prefs().lock().unwrap().breadcrumbs,
            BreadcrumbPosition::Top
        );
        assert_eq!(shared_prefs().lock().unwrap().interface.font_size, 24);
        text("Shared navigation checks")
    }

    #[test]
    fn shared_navigation_merge_survives_appearance_drafts_persistence_and_cancel()
    -> Result<(), String> {
        *shared_prefs().lock().unwrap() = IdePreferences::default();
        let original = crate::services::app_services();
        let _restore = RestoreAiServices(original.clone());
        crate::services::set_app_services(AppServices {
            project: std::sync::Arc::new(SharedPrefsProject {
                prefs: shared_prefs().clone(),
                tools: std::sync::Arc::new(std::sync::Mutex::new(ToolchainSettings::default())),
                saves: std::sync::Arc::new(std::sync::Mutex::new((0, 0))),
            }),
            ..original
        });
        let mut app = nsh_testing::Headless::start(nsh_engine::EngineConfig::new(
            nsh_testing::windowed_root::<SharedNavigationChecks>(),
        ))
        .unwrap();
        app.wait_for("Shared navigation checks")
    }

    #[test]
    fn saved_status_key_matches_saved_domains() {
        assert_eq!(
            saved_settings_status_key(false, false),
            "status.saved_settings"
        );
        assert_eq!(
            saved_settings_status_key(false, true),
            "status.saved_settings"
        );
        assert_eq!(
            saved_settings_status_key(true, false),
            "status.saved_toolchain"
        );
        assert_eq!(
            saved_settings_status_key(true, true),
            "status.saved_settings_and_toolchain"
        );
    }

    #[component]
    fn SavedSettingsStatusChecks() -> impl IntoElement {
        use open_deveco_core::model::TabPosition;
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::En);

        close_settings_modal();
        state().update(|s| {
            s.preferences = IdePreferences::default();
            s.pref_draft = IdePreferences::default();
            s.pref_persisted = IdePreferences::default();
            s.show_settings_modal = false;
            s.preference_error = None;
        });
        test_seed_toolchain(ToolchainSettings::default());

        // Editor-only changes report generic settings status, not SDK/toolchain.
        open_preferences();
        edit_pref(|p| p.editor_options.editor_tabs.position = TabPosition::Left);
        assert!(settings_changed());
        assert!(!toolchain_changed());
        apply_toolchain_draft();
        assert_eq!(
            status_message(),
            nsh_core::t!("status.saved_settings").as_str()
        );
        assert_eq!(
            preferences().editor_options.editor_tabs.position,
            TabPosition::Left
        );
        assert_eq!(current_toolchain(), ToolchainSettings::default());
        assert!(!settings_changed());

        // Toolchain-only changes report the SDK and toolchain status.
        close_settings_modal();
        open_toolchain_settings();
        set_draft_node_path("/bin/status-node".into());
        assert!(toolchain_changed());
        apply_toolchain_draft();
        assert_eq!(
            status_message(),
            nsh_core::t!("status.saved_toolchain").as_str()
        );
        assert_eq!(
            current_toolchain().node_path.as_deref(),
            Some("/bin/status-node")
        );
        assert_eq!(
            preferences().editor_options.editor_tabs.position,
            TabPosition::Left
        );
        assert!(!settings_changed());

        // Saving both domains reports both and OK still closes the window.
        close_settings_modal();
        open_preferences();
        edit_pref(|p| p.editor_options.editor_tabs.position = TabPosition::Bottom);
        set_build_jobs(3);
        assert!(toolchain_changed());
        save_toolchain_modal();
        assert!(!show_settings_modal());
        assert_eq!(
            status_message(),
            nsh_core::t!("status.saved_settings_and_toolchain").as_str()
        );
        assert_eq!(
            preferences().editor_options.editor_tabs.position,
            TabPosition::Bottom
        );
        assert_eq!(current_toolchain().build_jobs.map(|n| n.get()), Some(3));
        assert!(!settings_changed());

        text("Saved settings status checks")
    }

    #[test]
    fn apply_and_ok_status_tracks_saved_settings_domains() -> Result<(), String> {
        let prefs = std::sync::Arc::new(std::sync::Mutex::new(IdePreferences::default()));
        let tools = std::sync::Arc::new(std::sync::Mutex::new(ToolchainSettings::default()));
        let saves = std::sync::Arc::new(std::sync::Mutex::new((0, 0)));
        let original = crate::services::app_services();
        let _restore = RestoreAiServices(original.clone());
        crate::services::set_app_services(AppServices {
            project: std::sync::Arc::new(SharedPrefsProject {
                prefs: prefs.clone(),
                tools: tools.clone(),
                saves: saves.clone(),
            }),
            ..original
        });
        let mut app = nsh_testing::Headless::start(nsh_engine::EngineConfig::new(
            nsh_testing::windowed_root::<SavedSettingsStatusChecks>(),
        ))
        .unwrap();
        app.wait_for("Saved settings status checks")?;
        assert_eq!(*saves.lock().unwrap(), (2, 2));
        assert_eq!(
            prefs.lock().unwrap().editor_options.editor_tabs.position,
            open_deveco_core::model::TabPosition::Bottom
        );
        assert_eq!(
            tools.lock().unwrap().node_path.as_deref(),
            Some("/bin/status-node")
        );
        assert_eq!(tools.lock().unwrap().build_jobs.map(|n| n.get()), Some(3));
        Ok(())
    }

    type KeymapTestProject = crate::services::test_support::KeymapProject;
    static KEYMAP_TEST_PROJECT: std::sync::LazyLock<
        std::sync::Mutex<Option<std::sync::Arc<KeymapTestProject>>>,
    > = std::sync::LazyLock::new(|| std::sync::Mutex::new(None));

    fn keymap_test_project() -> std::sync::Arc<KeymapTestProject> {
        KEYMAP_TEST_PROJECT
            .lock()
            .unwrap()
            .clone()
            .expect("keymap test project should be initialized")
    }

    fn keymap_test_base() -> open_deveco_core::KeymapSettings {
        let mut prefs = open_deveco_core::KeymapSettings::default();
        prefs
            .overrides
            .entry(prefs.preset)
            .or_default()
            .insert("editing.duplicate".into(), "cmd+d".into());
        prefs
    }

    fn keymap_test_with(value: &str) -> open_deveco_core::KeymapSettings {
        let mut prefs = keymap_test_base();
        prefs
            .overrides
            .entry(prefs.preset)
            .or_default()
            .insert("editing.duplicate".into(), value.into());
        prefs
    }

    #[component]
    fn KeymapDraftLifecycleChecks() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::En);
        crate::plugins::initialize();
        let project = keymap_test_project();
        let initial = keymap_test_base();
        let removed = keymap_test_with("");
        let failed = keymap_test_with("cmd+alt+9");
        let applied = keymap_test_with("cmd+alt+8");
        crate::workbench::apply_keymap(initial.clone());

        open_preferences();
        select_settings_page(SettingsPage::Keymap);
        assert_eq!(draft_keymap(), initial);
        assert_eq!(keymap_save_status(), KeymapSaveStatus::Clean);
        assert!(!settings_changed());
        assert!(!settings_page_modified(SettingsPage::Keymap));

        // Draft edits never persist or report success before Apply/OK.
        assert_eq!(choose_keymap(removed.clone()), KeymapSaveStatus::Pending);
        assert_eq!(keymap_save_status(), KeymapSaveStatus::Pending);
        assert_eq!(draft_keymap(), removed);
        assert!(settings_changed());
        assert!(settings_page_modified(SettingsPage::Keymap));
        assert_eq!(project.keymap_saves(), 0);
        assert_eq!(project.saved_keymap(), initial);
        assert_eq!(crate::workbench::settings(), initial);

        // Cancel discards the draft; reopening shows the persisted binding.
        close_settings_modal();
        assert_eq!(keymap_save_status(), KeymapSaveStatus::Clean);
        assert_eq!(draft_keymap(), initial);
        assert!(!settings_changed());
        assert_eq!(project.keymap_saves(), 0);
        select_settings_page(SettingsPage::Keymap);
        assert_eq!(draft_keymap(), initial);
        assert_eq!(keymap_save_status(), KeymapSaveStatus::Clean);
        assert!(!settings_changed());

        // Apply persists once and only then reports Saved.
        choose_keymap(removed.clone());
        apply_toolchain_draft();
        assert!(show_settings_modal());
        assert_eq!(project.keymap_saves(), 1);
        assert_eq!(project.saved_keymap(), removed);
        assert_eq!(crate::workbench::settings(), removed);
        assert_eq!(draft_keymap(), removed);
        assert_eq!(keymap_save_status(), KeymapSaveStatus::Saved);
        assert!(!settings_changed());
        assert!(preference_error().is_none());

        // A failed persistence keeps the draft pending and never marks it saved.
        choose_keymap(failed.clone());
        project.set_fail_keymap_save(true);
        apply_toolchain_draft();
        assert!(show_settings_modal());
        assert_eq!(project.keymap_saves(), 1);
        assert_eq!(project.saved_keymap(), removed);
        assert_eq!(crate::workbench::settings(), removed);
        assert_eq!(draft_keymap(), failed);
        assert_eq!(keymap_save_status(), KeymapSaveStatus::Pending);
        assert!(settings_changed());
        assert!(preference_error().is_some());

        // Retrying after the failure persists and clears the error.
        project.set_fail_keymap_save(false);
        apply_toolchain_draft();
        assert_eq!(project.keymap_saves(), 2);
        assert_eq!(project.saved_keymap(), failed);
        assert_eq!(crate::workbench::settings(), failed);
        assert_eq!(draft_keymap(), failed);
        assert_eq!(keymap_save_status(), KeymapSaveStatus::Saved);
        assert!(!settings_changed());
        assert!(preference_error().is_none());

        // OK persists and closes; reopening starts clean without a stale notice.
        choose_keymap(applied.clone());
        save_toolchain_modal();
        assert!(!show_settings_modal());
        assert_eq!(project.keymap_saves(), 3);
        assert_eq!(project.saved_keymap(), applied);
        assert_eq!(crate::workbench::settings(), applied);
        assert!(!settings_changed());
        select_settings_page(SettingsPage::Keymap);
        assert_eq!(draft_keymap(), applied);
        assert_eq!(keymap_save_status(), KeymapSaveStatus::Clean);
        assert!(!settings_changed());
        text("Keymap draft lifecycle checks")
    }

    #[test]
    fn keymap_draft_status_tracks_apply_ok_cancel_reopen_and_persistence_failures()
    -> Result<(), String> {
        let original = crate::services::app_services();
        let _restore = RestoreAiServices(original.clone());
        let project = std::sync::Arc::new(KeymapTestProject::new(
            original.project.clone(),
            keymap_test_base(),
        ));
        *KEYMAP_TEST_PROJECT.lock().unwrap() = Some(project.clone());
        crate::services::set_app_services(AppServices {
            project,
            ..original
        });
        let mut app = nsh_testing::Headless::start(nsh_engine::EngineConfig::new(
            nsh_testing::windowed_root::<KeymapDraftLifecycleChecks>(),
        ))
        .unwrap();
        let result = app.wait_for("Keymap draft lifecycle checks");
        *KEYMAP_TEST_PROJECT.lock().unwrap() = None;
        result
    }

    #[derive(Default)]
    struct FileTypesLsp {
        opened: std::sync::Mutex<Vec<(std::path::PathBuf, open_deveco_core::LanguageId)>>,
        closed: std::sync::Mutex<Vec<std::path::PathBuf>>,
    }

    impl open_deveco_core::LspService for FileTypesLsp {
        fn name(&self) -> &'static str {
            "file-types-test-lsp"
        }
        fn open_document(
            &self,
            path: &std::path::Path,
            language: open_deveco_core::LanguageId,
            _: &str,
        ) -> CoreResult<()> {
            self.opened
                .lock()
                .unwrap()
                .push((path.to_path_buf(), language));
            Ok(())
        }
        fn close_document(&self, path: &std::path::Path) -> CoreResult<()> {
            self.closed.lock().unwrap().push(path.to_path_buf());
            Ok(())
        }
        fn format_document(&self, _: &std::path::Path, content: &str) -> CoreResult<String> {
            Ok(content.to_owned())
        }
        fn lint_document(
            &self,
            _: &std::path::Path,
            _: &str,
        ) -> CoreResult<Vec<open_deveco_core::Diagnostic>> {
            Ok(Vec::new())
        }
    }

    #[derive(Clone)]
    struct FileTypesFixture {
        root: std::path::PathBuf,
        pref_saves: std::sync::Arc<std::sync::Mutex<IdePreferences>>,
        lsp: std::sync::Arc<FileTypesLsp>,
    }

    static FILE_TYPES_REBIND_CTX: std::sync::Mutex<Option<FileTypesFixture>> =
        std::sync::Mutex::new(None);
    static FILE_TYPES_UNDO_CTX: std::sync::Mutex<Option<FileTypesFixture>> =
        std::sync::Mutex::new(None);

    fn install_file_types_services(
        lsp: std::sync::Arc<FileTypesLsp>,
    ) -> (
        std::sync::Arc<std::sync::Mutex<IdePreferences>>,
        RestoreAiServices,
    ) {
        let prefs = std::sync::Arc::new(std::sync::Mutex::new(IdePreferences::default()));
        let tools = std::sync::Arc::new(std::sync::Mutex::new(ToolchainSettings::default()));
        let saves = std::sync::Arc::new(std::sync::Mutex::new((0usize, 0usize)));
        let original = crate::services::app_services();
        let mut services = AppServices {
            project: std::sync::Arc::new(SharedPrefsProject {
                prefs: prefs.clone(),
                tools,
                saves,
            }),
            lsp,
            ..original.clone()
        };
        services.syntax = std::sync::Arc::new(open_deveco_syntax::SyntaxManager::new(
            services.plugins.clone(),
        ));
        crate::services::set_app_services(services);
        (prefs, RestoreAiServices(original))
    }

    fn file_type_node(
        name: &str,
        index: usize,
        language: Option<open_deveco_core::LanguageId>,
    ) -> ProjectTreeNode {
        ProjectTreeNode {
            root_path: None,
            id: name.to_owned().into(),
            name: name.to_owned().into(),
            parent_id: None,
            depth: 0,
            is_dir: false,
            file_index: Some(index),
            language,
            directory_role: None,
            module_kind: None,
            module_unloaded: false,
            modified_ms: None,
            member_line: None,
            member_kind: None,
            expandable: false,
        }
    }

    #[component]
    fn FileTypesRebindHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::En);
        crate::plugins::initialize();
        crate::highlighter::register_ide_languages();
        crate::workbench::bind(false);
        let fixture = FILE_TYPES_REBIND_CTX
            .lock()
            .unwrap()
            .clone()
            .expect("file types rebind fixture");
        let names = [
            "active.ets",
            "second.ets",
            "inactive.ets",
            "split.ets",
            "manual.ets",
            "unopened.ets",
            "other.rs",
        ];
        let paths: Vec<std::path::PathBuf> =
            names.iter().map(|name| fixture.root.join(name)).collect();
        state().update(|s| {
            s.screen = AppScreen::Workspace;
            s.project.root = fixture.root.clone();
            s.preferences = IdePreferences::default();
            s.pref_draft = IdePreferences::default();
            s.pref_persisted = IdePreferences::default();
            s.formats.clear();
            s.files = names
                .iter()
                .enumerate()
                .map(|(index, name)| FileEntry {
                    full_path: paths[index].clone(),
                    path: (*name).into(),
                    display_name: (*name).into(),
                    language: if index == 6 {
                        LanguageId::Rust
                    } else {
                        LanguageId::ArkTs
                    },
                    content: (index != 5).then(|| {
                        if index == 1 {
                            "dirty second".into()
                        } else {
                            "let value = 1;".into()
                        }
                    }),
                    dirty: index == 1,
                    pinned: false,
                })
                .collect();
            s.tree_nodes = (0..names.len())
                .map(|index| {
                    file_type_node(
                        names[index],
                        index,
                        Some(if index == 6 {
                            LanguageId::Rust
                        } else {
                            LanguageId::ArkTs
                        }),
                    )
                })
                .collect();
            s.open_tabs = vec![0, 1, 2, 4, 6, 3];
            s.groups = Default::default();
            s.active_file_index = Some(0);
            s.split_mode = None;
            s.split_file_index = None;
            let split = s
                .groups
                .split_group(GroupId::PRIMARY, SplitDirection::Right)
                .expect("split editor group");
            s.join_group(3, split);
            s.groups.primary_excluded.insert(3);
            s.set_group_active(split, Some(3));
            s.split_mode = Some(SplitDirection::Right);
        });

        // Manual per-file overrides are created through the public language path.
        crate::store::select_file(4);
        crate::store::set_language_mode(Some("typescript"));
        crate::store::select_file(0);
        assert_eq!(crate::store::tab_language(0), Some(LanguageId::ArkTs));
        assert_eq!(crate::store::tab_language(1), Some(LanguageId::ArkTs));
        assert_eq!(crate::store::tab_language(2), Some(LanguageId::ArkTs));
        assert_eq!(crate::store::tab_language(3), Some(LanguageId::ArkTs));
        assert_eq!(crate::store::tab_language(4), Some(LanguageId::TypeScript));
        assert_eq!(crate::store::tab_language(5), Some(LanguageId::ArkTs));
        assert_eq!(crate::store::tab_language(6), Some(LanguageId::Rust));
        assert_eq!(crate::store::active_language_label().as_str(), "ArkTS");

        // Switch to the second tab and back before applying the association.
        crate::store::select_file(1);
        assert_eq!(crate::store::active_language_label().as_str(), "ArkTS");
        assert_eq!(
            crate::store::pane_language(GroupId::PRIMARY).as_str(),
            "arkts"
        );
        crate::store::select_file(0);
        assert_eq!(crate::store::active_language_label().as_str(), "ArkTS");

        state().update(|s| {
            s.cursor_line = 1;
            s.cursor_column = 2;
            s.editor_cursor_line = 2;
            s.editor_cursor_col = 3;
            if let Some(group) = s.groups.group_mut(GroupId::PRIMARY) {
                group.cursor = (1, 2);
            }
            if let Some(group) = s.groups.group_mut(GroupId::SPLIT) {
                group.cursor = (5, 6);
            }
        });
        fixture.lsp.opened.lock().unwrap().clear();
        fixture.lsp.closed.lock().unwrap().clear();

        open_preferences();
        select_settings_page(SettingsPage::FileTypes);
        edit_pref(|p| {
            p.editor_options.file_types = vec![open_deveco_core::model::FileTypeRule {
                extension: "ets".into(),
                language: "rust".into(),
            }];
        });
        save_toolchain_modal();
        assert!(!show_settings_modal());
        assert_eq!(
            fixture.pref_saves.lock().unwrap().editor_options.file_types,
            vec![open_deveco_core::model::FileTypeRule {
                extension: "ets".into(),
                language: "rust".into(),
            }]
        );

        for index in [0usize, 1, 2, 3, 5] {
            assert_eq!(
                crate::store::tab_language(index),
                Some(LanguageId::Rust),
                "affected tab {index}"
            );
        }
        assert_eq!(crate::store::tab_language(4), Some(LanguageId::TypeScript));
        assert_eq!(crate::store::tab_language(6), Some(LanguageId::Rust));
        assert_eq!(crate::store::active_language_label().as_str(), "Rust");
        assert_eq!(
            crate::store::pane_language(GroupId::PRIMARY).as_str(),
            "rust"
        );
        assert_eq!(crate::store::pane_language(GroupId::SPLIT).as_str(), "rust");
        assert_eq!(crate::store::pane_cursor(GroupId::PRIMARY), (1, 2));
        assert_eq!(crate::store::pane_cursor(GroupId::SPLIT), (5, 6));
        state().with_untracked(|s| {
            assert_eq!(s.active_file_index, Some(0));
            assert_eq!(s.split_file_index, Some(3));
            assert!(s.files[1].dirty);
            assert_eq!(s.files[1].content.as_deref(), Some("dirty second"));
            assert_eq!(s.formats.get(&paths[0]).and_then(|o| o.language), None);
            assert_eq!(
                s.formats.get(&paths[4]).and_then(|o| o.language),
                Some(LanguageId::TypeScript)
            );
            assert_eq!(
                s.tree_nodes
                    .iter()
                    .map(|node| node.language)
                    .collect::<Vec<_>>(),
                vec![
                    Some(LanguageId::Rust),
                    Some(LanguageId::Rust),
                    Some(LanguageId::Rust),
                    Some(LanguageId::Rust),
                    Some(LanguageId::TypeScript),
                    Some(LanguageId::Rust),
                    Some(LanguageId::Rust),
                ]
            );
        });
        {
            let opened = fixture.lsp.opened.lock().unwrap();
            assert!(!opened.is_empty());
            assert!(
                opened
                    .iter()
                    .all(|(_, language)| *language == LanguageId::Rust)
            );
            for index in [0usize, 1, 2, 3] {
                assert!(opened.iter().any(|(path, _)| path == &paths[index]));
            }
            assert!(
                !opened
                    .iter()
                    .any(|(path, _)| path == &paths[4] || path == &paths[5] || path == &paths[6])
            );
            let closed = fixture.lsp.closed.lock().unwrap();
            for index in [0usize, 1, 2, 3] {
                assert_eq!(
                    closed.iter().filter(|path| *path == &paths[index]).count(),
                    1
                );
            }
            assert!(
                !closed
                    .iter()
                    .any(|path| path == &paths[4] || path == &paths[5] || path == &paths[6])
            );
        }

        // Switching tabs after Apply keeps the resolved language.
        crate::store::select_file(1);
        assert_eq!(crate::store::active_language_label().as_str(), "Rust");
        assert_eq!(
            crate::store::pane_language(GroupId::PRIMARY).as_str(),
            "rust"
        );
        assert_eq!(crate::store::tab_language(1), Some(LanguageId::Rust));
        crate::store::select_file(0);
        assert_eq!(crate::store::active_language_label().as_str(), "Rust");
        assert_eq!(
            crate::store::pane_language(GroupId::PRIMARY).as_str(),
            "rust"
        );

        // A conflicting duplicate draft is rejected without touching open files.
        fixture.lsp.opened.lock().unwrap().clear();
        fixture.lsp.closed.lock().unwrap().clear();
        open_preferences();
        select_settings_page(SettingsPage::FileTypes);
        edit_pref(|p| {
            p.editor_options
                .file_types
                .push(open_deveco_core::model::FileTypeRule {
                    extension: " .ETS ".into(),
                    language: "css".into(),
                });
        });
        save_toolchain_modal();
        assert!(show_settings_modal());
        assert!(preference_error().is_some());
        assert_eq!(
            fixture.pref_saves.lock().unwrap().editor_options.file_types,
            vec![open_deveco_core::model::FileTypeRule {
                extension: "ets".into(),
                language: "rust".into(),
            }]
        );
        assert!(fixture.lsp.opened.lock().unwrap().is_empty());
        assert!(fixture.lsp.closed.lock().unwrap().is_empty());

        // Replacing the earlier mapping and using Apply rebinds the open files.
        edit_pref(|p| {
            p.editor_options.file_types = vec![open_deveco_core::model::FileTypeRule {
                extension: " ETS ".into(),
                language: "css".into(),
            }];
        });
        apply_toolchain_draft();
        assert!(show_settings_modal());
        assert!(preference_error().is_none());
        assert_eq!(
            fixture.pref_saves.lock().unwrap().editor_options.file_types,
            vec![open_deveco_core::model::FileTypeRule {
                extension: "ets".into(),
                language: "css".into(),
            }]
        );
        for index in [0usize, 1, 2, 3, 5] {
            assert_eq!(
                crate::store::tab_language(index),
                Some(LanguageId::Css),
                "rebound tab {index}"
            );
        }
        assert_eq!(crate::store::tab_language(4), Some(LanguageId::TypeScript));
        assert_eq!(crate::store::tab_language(6), Some(LanguageId::Rust));
        assert_eq!(crate::store::active_language_label().as_str(), "CSS");
        assert_eq!(
            crate::store::pane_language(GroupId::PRIMARY).as_str(),
            "css"
        );
        assert_eq!(crate::store::pane_language(GroupId::SPLIT).as_str(), "css");
        state().with_untracked(|s| {
            assert!(s.files[1].dirty);
            assert_eq!(s.files[1].content.as_deref(), Some("dirty second"));
            assert_eq!(s.formats.get(&paths[0]).and_then(|o| o.language), None);
            assert_eq!(
                s.formats.get(&paths[4]).and_then(|o| o.language),
                Some(LanguageId::TypeScript)
            );
            assert_eq!(
                s.tree_nodes
                    .iter()
                    .map(|node| node.language)
                    .collect::<Vec<_>>(),
                vec![
                    Some(LanguageId::Css),
                    Some(LanguageId::Css),
                    Some(LanguageId::Css),
                    Some(LanguageId::Css),
                    Some(LanguageId::TypeScript),
                    Some(LanguageId::Css),
                    Some(LanguageId::Rust),
                ]
            );
        });
        {
            let opened = fixture.lsp.opened.lock().unwrap();
            assert!(
                opened
                    .iter()
                    .all(|(_, language)| *language == LanguageId::Css)
            );
            for index in [0usize, 1, 2, 3] {
                assert!(opened.iter().any(|(path, _)| path == &paths[index]));
            }
            assert!(
                !opened
                    .iter()
                    .any(|(path, _)| path == &paths[4] || path == &paths[5] || path == &paths[6])
            );
            let closed = fixture.lsp.closed.lock().unwrap();
            for index in [0usize, 1, 2, 3] {
                assert_eq!(
                    closed.iter().filter(|path| *path == &paths[index]).count(),
                    1
                );
            }
            assert!(
                !closed
                    .iter()
                    .any(|path| path == &paths[4] || path == &paths[5] || path == &paths[6])
            );
        }
        text("file-types-rebind-ok")
    }

    #[test]
    fn file_types_change_rebinds_open_inactive_and_split_tabs_and_keeps_manual_overrides()
    -> Result<(), String> {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_path_buf();
        let lsp = std::sync::Arc::new(FileTypesLsp::default());
        let (prefs, _restore) = install_file_types_services(lsp.clone());
        *FILE_TYPES_REBIND_CTX.lock().unwrap() = Some(FileTypesFixture {
            root,
            pref_saves: prefs,
            lsp,
        });
        let mut config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<FileTypesRebindHarness>());
        config.environment.os = nsh_core::platform::Os::Linux;
        config.viewport = nsh_engine::Size::new(px(1100.), px(750.));
        let mut app = nsh_testing::Headless::start(config).unwrap();
        let result = app.wait_for("file-types-rebind-ok");
        *FILE_TYPES_REBIND_CTX.lock().unwrap() = None;
        result
    }

    #[component]
    fn FileTypesUndoHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::projects::test_focus_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::En);
        crate::plugins::initialize();
        crate::highlighter::register_ide_languages();
        crate::workbench::apply_keymap(Default::default());
        crate::workbench::bind(false);
        let fixture = FILE_TYPES_UNDO_CTX
            .lock()
            .unwrap()
            .clone()
            .expect("file types undo fixture");
        let active = fixture.root.join("active.ets");
        let second = fixture.root.join("second.ets");
        state().update(|s| {
            s.screen = AppScreen::Workspace;
            s.project.root = fixture.root.clone();
            s.preferences = IdePreferences::default();
            s.pref_draft = IdePreferences::default();
            s.pref_persisted = IdePreferences::default();
            s.formats.clear();
            s.files = vec![
                FileEntry {
                    full_path: active.clone(),
                    path: "active.ets".into(),
                    display_name: "active.ets".into(),
                    language: LanguageId::ArkTs,
                    content: Some("alpha\nbeta".into()),
                    dirty: false,
                    pinned: false,
                },
                FileEntry {
                    full_path: second.clone(),
                    path: "second.ets".into(),
                    display_name: "second.ets".into(),
                    language: LanguageId::ArkTs,
                    content: Some("one\ntwo".into()),
                    dirty: false,
                    pinned: false,
                },
            ];
            s.tree_nodes = vec![
                file_type_node("active.ets", 0, Some(LanguageId::ArkTs)),
                file_type_node("second.ets", 1, Some(LanguageId::ArkTs)),
            ];
            s.open_tabs = vec![0, 1];
            s.groups = Default::default();
            s.active_file_index = Some(0);
            s.split_mode = None;
            s.split_file_index = None;
            s.cursor_line = 0;
            s.cursor_column = 0;
            s.editor_cursor_line = 1;
            s.editor_cursor_col = 1;
        });
        view()
            .size_full()
            .flex_col()
            .child(
                view()
                    .flex_row()
                    .gap_2()
                    .child(
                        crate::controls::secondary_button("Focus Start", || {
                            if let Some((_, api)) = crate::plugins::EditorTarget::Primary.api() {
                                api.focus();
                                let pos = nsh_base::editor::EditorPosition::new(0, 0);
                                api.set_selections(vec![nsh_base::editor::EditorSelection::new(
                                    pos, pos,
                                )]);
                            }
                        })
                        .test_id("ft-focus-start"),
                    )
                    .child(
                        crate::controls::secondary_button("Focus Editor", || {
                            if let Some((_, api)) = crate::plugins::EditorTarget::Primary.api() {
                                api.focus();
                            }
                        })
                        .test_id("ft-focus-editor"),
                    )
                    .child(
                        crate::controls::secondary_button("Apply File Types", || {
                            open_preferences();
                            select_settings_page(SettingsPage::FileTypes);
                            edit_pref(|p| {
                                p.editor_options.file_types =
                                    vec![open_deveco_core::model::FileTypeRule {
                                        extension: "ets".into(),
                                        language: "rust".into(),
                                    }];
                            });
                            save_toolchain_modal();
                        })
                        .test_id("ft-apply"),
                    ),
            )
            .child(
                text(|| {
                    format!(
                        "ft-lang {} {:?}",
                        crate::store::active_language_label(),
                        crate::store::tab_language(0)
                    )
                })
                .test_id("ft-lang"),
            )
            .child(
                text(|| {
                    let (line, column) = crate::store::editor_cursor_pos();
                    format!(
                        "ft-dirty {} cursor={},{}",
                        crate::store::is_tab_dirty(0),
                        line,
                        column
                    )
                })
                .test_id("ft-dirty"),
            )
            .child(
                text(|| {
                    format!(
                        "ft-content {}",
                        crate::store::active_content()
                            .as_str()
                            .replace('\n', "<NL>")
                    )
                })
                .test_id("ft-content"),
            )
            .child(crate::editor::editor_pane())
    }

    #[test]
    fn file_type_changes_preserve_dirty_content_cursor_and_undo_history() -> Result<(), String> {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_path_buf();
        std::fs::write(root.join("active.ets"), "alpha\nbeta").unwrap();
        std::fs::write(root.join("second.ets"), "one\ntwo").unwrap();
        let lsp = std::sync::Arc::new(FileTypesLsp::default());
        let (prefs, _restore) = install_file_types_services(lsp.clone());
        *FILE_TYPES_UNDO_CTX.lock().unwrap() = Some(FileTypesFixture {
            root,
            pref_saves: prefs,
            lsp,
        });
        let result = (|| -> Result<(), String> {
            let mut config =
                nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<FileTypesUndoHarness>());
            config.environment.os = nsh_core::platform::Os::Linux;
            config.viewport = nsh_engine::Size::new(px(1100.), px(750.));
            let mut app = nsh_testing::Headless::start(config).unwrap();
            app.wait_for("id:workspace-editor")?;
            app.wait_for("ft-lang ArkTS Some(ArkTs)")?;
            app.wait_for("ft-dirty false cursor=1,1")?;
            app.wait_for("ft-content alpha<NL>beta")?;

            app.press("id:ft-focus-start")?;
            app.press_key("x")?;
            app.wait_for("ft-lang ArkTS Some(ArkTs)")?;
            app.wait_for("ft-dirty true cursor=1,2")?;
            app.wait_for("ft-content xalpha<NL>beta")?;

            app.press("id:ft-apply")?;
            app.wait_for("ft-lang Rust Some(Rust)")?;
            app.wait_for("ft-dirty true cursor=1,2")?;
            app.wait_for("ft-content xalpha<NL>beta")?;

            app.press("id:ft-focus-editor")?;
            app.press_key("ctrl+z")?;
            app.wait_for("ft-content alpha<NL>beta")?;
            app.wait_for("ft-lang Rust Some(Rust)")?;
            app.press_key("ctrl+shift+z")?;
            app.wait_for("ft-content xalpha<NL>beta")?;
            Ok(())
        })();
        *FILE_TYPES_UNDO_CTX.lock().unwrap() = None;
        result
    }
}
