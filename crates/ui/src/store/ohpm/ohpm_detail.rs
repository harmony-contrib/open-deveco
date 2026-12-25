//! OHPM 包详情、源码仓库与版本更新日志状态。注册表访问统一通过 `ProjectService`。
use std::path::PathBuf;

use super::*;
use open_deveco_core::{OhpmPackageChangelog, OhpmPackageReadme, OhpmRegistryPackage};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum DetailTab {
    #[default]
    Basic,
    Changelog,
    Other,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum RepositoryState {
    Loading,
    Ready(Option<String>),
    Failed(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum RepositoryUrl {
    Missing,
    Invalid,
    Valid(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ChangelogState {
    Loading,
    Ready(String),
    Empty,
    Unavailable,
    Failed(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ReadmeState {
    Loading,
    Ready {
        content: String,
        source_url: Option<String>,
    },
    Empty,
    Unavailable,
    Failed(String),
}

#[derive(Clone)]
pub(crate) struct DetailView {
    pub package: OhpmRegistryPackage,
    pub requested_source: Option<String>,
    pub source: Option<String>,
    pub tab: DetailTab,
    pub repository: RepositoryState,
    pub versions: Vec<String>,
    pub selected_version: Option<String>,
    pub changelog: ChangelogState,
    pub readme: ReadmeState,
    pub readme_notice_dismissed: bool,
    pub anchor: Option<ElementRef>,
}

#[derive(Clone, Default)]
pub(crate) struct DetailState {
    pub generation: u64,
    pub readme_generation: u64,
    pub view: Option<DetailView>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ChangelogRequest {
    generation: u64,
    name: String,
    source: Option<String>,
    version: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ReadmeRequest {
    generation: u64,
    request: u64,
    name: String,
    source: Option<String>,
    version: Option<String>,
}

fn detail() -> Signal<DetailState> {
    crate::projects::local::<DetailState>()
}

pub(crate) fn visible() -> bool {
    detail().with(|s| s.view.is_some())
}

/// Identity of the open package, tracked so an already-visible modal follows a
/// selection change to another package without rebuilding for tab or version
/// updates.
pub(crate) fn current_package() -> Option<(u64, OhpmRegistryPackage, Option<String>, Option<String>)>
{
    detail().with(|s| {
        s.view.as_ref().map(|view| {
            (
                s.generation,
                view.package.clone(),
                view.requested_source.clone(),
                view.source.clone(),
            )
        })
    })
}

pub(crate) fn tab() -> DetailTab {
    detail().with(|s| s.view.as_ref().map_or(DetailTab::Basic, |v| v.tab))
}

pub(crate) fn repository() -> RepositoryState {
    detail().with(|s| {
        s.view
            .as_ref()
            .map_or(RepositoryState::Loading, |v| v.repository.clone())
    })
}

pub(crate) fn versions() -> Vec<String> {
    detail().with(|s| {
        s.view
            .as_ref()
            .map_or_else(Vec::new, |v| v.versions.clone())
    })
}

pub(crate) fn selected_version() -> Option<String> {
    detail().with(|s| s.view.as_ref().and_then(|v| v.selected_version.clone()))
}

pub(crate) fn changelog() -> ChangelogState {
    detail().with(|s| {
        s.view
            .as_ref()
            .map_or(ChangelogState::Loading, |v| v.changelog.clone())
    })
}

pub(crate) fn readme() -> ReadmeState {
    detail().with(|s| {
        s.view
            .as_ref()
            .map_or(ReadmeState::Unavailable, |v| v.readme.clone())
    })
}

pub(crate) fn readme_notice_dismissed() -> bool {
    detail().with(|s| s.view.as_ref().is_some_and(|v| v.readme_notice_dismissed))
}

pub(crate) fn dismiss_readme_notice() {
    detail().update(|s| {
        if let Some(view) = s.view.as_mut() {
            view.readme_notice_dismissed = true;
        }
    });
}

fn normalized_version(raw: &str) -> Option<String> {
    let version = raw.trim();
    (!version.is_empty()).then(|| version.to_owned())
}

fn module_dir() -> PathBuf {
    let root = current_project_root();
    ohpm_active_module()
        .map(|module| module.package_dir)
        .unwrap_or(root)
}

pub(crate) fn current_language() -> Option<String> {
    let language = nsh_core::element::locale().language().trim().to_owned();
    (!language.is_empty()).then_some(language)
}

/// Only absolute web URLs from package metadata may be opened in a browser.
/// Missing or malformed values never fall back to the registry detail page.
pub(crate) fn classify_repository(raw: Option<&str>) -> RepositoryUrl {
    let Some(raw) = raw.map(str::trim).filter(|raw| !raw.is_empty()) else {
        return RepositoryUrl::Missing;
    };
    if nsh_core::open_url::check_url(raw).is_err() {
        return RepositoryUrl::Invalid;
    }
    let lower = raw.to_ascii_lowercase();
    if !(lower.starts_with("https://") || lower.starts_with("http://")) {
        return RepositoryUrl::Invalid;
    }
    RepositoryUrl::Valid(raw.to_owned())
}

pub(crate) fn open_repository(raw: &str) {
    if let RepositoryUrl::Valid(url) = classify_repository(Some(raw)) {
        drop(nsh_core::element::open_url(url));
    }
}

pub(crate) fn copy_repository(raw: &str) {
    if let RepositoryUrl::Valid(url) = classify_repository(Some(raw)) {
        crate::store::copy_text_to_clipboard(&nsh_core::t!("panels.ohpm_repository_url"), url);
    }
}

fn apply_changelog_result(
    state: &mut DetailState,
    request: &ChangelogRequest,
    result: Result<OhpmPackageChangelog, String>,
) -> bool {
    if state.generation != request.generation {
        return false;
    }
    let Some(view) = state.view.as_mut() else {
        return false;
    };
    if view.package.name != request.name
        || view.source != request.source
        || view.selected_version != request.version
    {
        return false;
    }
    match result {
        Ok(changelog) => {
            if !changelog.name.is_empty() && changelog.name != view.package.name {
                return false;
            }
            if let Some(requested) = request.version.as_deref()
                && !changelog.version.is_empty()
                && changelog.version != requested
            {
                return false;
            }
            if view.selected_version.is_none() && !changelog.version.is_empty() {
                view.selected_version = Some(changelog.version.clone());
            }
            if !changelog.version.is_empty() && !view.versions.contains(&changelog.version) {
                view.versions.insert(0, changelog.version.clone());
            }
            view.changelog = match changelog.content {
                Some(content) if content.trim().is_empty() => ChangelogState::Empty,
                Some(content) => ChangelogState::Ready(content),
                None => ChangelogState::Unavailable,
            };
        }
        Err(error) => {
            log::debug!("OHPM package changelog request failed: {error}");
            view.changelog = ChangelogState::Failed(error);
        }
    }
    true
}

/// Map a registry README response to view state and reject responses that do
/// not identify the requested package version.
pub(crate) fn readme_state_from_result(
    expected_name: &str,
    expected_version: Option<&str>,
    result: Result<OhpmPackageReadme, String>,
) -> Option<ReadmeState> {
    match result {
        Ok(readme) => {
            if !readme.name.is_empty() && readme.name != expected_name {
                return None;
            }
            if let Some(version) = expected_version
                .map(str::trim)
                .filter(|version| !version.is_empty())
                && !readme.version.is_empty()
                && readme.version != version
            {
                return None;
            }
            Some(match readme.content {
                Some(content) if content.trim().is_empty() => ReadmeState::Empty,
                Some(content) => ReadmeState::Ready {
                    content,
                    source_url: readme.source_url,
                },
                None => ReadmeState::Unavailable,
            })
        }
        Err(error) => {
            log::debug!("OHPM package README request failed: {error}");
            Some(ReadmeState::Failed(error))
        }
    }
}

fn apply_readme_result(
    state: &mut DetailState,
    request: &ReadmeRequest,
    result: Result<OhpmPackageReadme, String>,
) -> bool {
    if state.generation != request.generation || state.readme_generation != request.request {
        return false;
    }
    let Some(view) = state.view.as_mut() else {
        return false;
    };
    if view.package.name != request.name || view.source != request.source {
        return false;
    }
    if let Some(requested) = request.version.as_deref()
        && view.selected_version.as_deref() != Some(requested)
    {
        return false;
    }
    let expected_version = view
        .selected_version
        .clone()
        .or_else(|| request.version.clone());
    let Some(next) = readme_state_from_result(&request.name, expected_version.as_deref(), result)
    else {
        return false;
    };
    view.readme = next;
    true
}

#[allow(clippy::too_many_arguments)]
fn fetch_changelog(
    project: std::sync::Arc<dyn open_deveco_core::ProjectService>,
    signal: Signal<DetailState>,
    generation: u64,
    dir: PathBuf,
    source: Option<String>,
    name: String,
    version: Option<String>,
    language: Option<String>,
) {
    let request = ChangelogRequest {
        generation,
        name: name.clone(),
        source: source.clone(),
        version: version.clone(),
    };
    crate::plugins::background_task(
        move |_| {
            project
                .fetch_ohpm_package_changelog(
                    &dir,
                    source.as_deref(),
                    &name,
                    version.as_deref(),
                    language.as_deref(),
                )
                .map_err(|error| error.to_string())
        },
        move |result| {
            signal.update(|state| {
                apply_changelog_result(state, &request, result);
            });
        },
    );
}

fn start_changelog_fetch(
    generation: u64,
    dir: PathBuf,
    source: Option<String>,
    name: String,
    version: Option<String>,
    language: Option<String>,
) {
    fetch_changelog(
        app_services().project,
        detail(),
        generation,
        dir,
        source,
        name,
        version,
        language,
    );
}

#[allow(clippy::too_many_arguments)]
fn fetch_readme(
    project: std::sync::Arc<dyn open_deveco_core::ProjectService>,
    signal: Signal<DetailState>,
    generation: u64,
    request_id: u64,
    dir: PathBuf,
    source: Option<String>,
    name: String,
    version: Option<String>,
    language: Option<String>,
) {
    let request = ReadmeRequest {
        generation,
        request: request_id,
        name: name.clone(),
        source: source.clone(),
        version: version.clone(),
    };
    crate::plugins::background_task(
        move |_| {
            project
                .fetch_ohpm_package_readme(
                    &dir,
                    source.as_deref(),
                    &name,
                    version.as_deref(),
                    language.as_deref(),
                )
                .map_err(|error| error.to_string())
        },
        move |result| {
            signal.update(|state| {
                apply_readme_result(state, &request, result);
            });
        },
    );
}

#[allow(clippy::too_many_arguments)]
fn start_readme_fetch(
    generation: u64,
    request_id: u64,
    dir: PathBuf,
    source: Option<String>,
    name: String,
    version: Option<String>,
    language: Option<String>,
) {
    fetch_readme(
        app_services().project,
        detail(),
        generation,
        request_id,
        dir,
        source,
        name,
        version,
        language,
    );
}

pub(crate) fn open_entry(entry: &super::OhpmResultEntry, anchor: Option<ElementRef>) {
    open_with_source(
        entry.package.clone(),
        entry.requested_source.clone(),
        Some(entry.resolved_source.clone()),
        anchor,
    );
}

#[cfg(test)]
pub(crate) fn open(package: OhpmRegistryPackage, anchor: Option<ElementRef>) {
    let (requested, resolved) =
        state().with(|s| (s.ohpm_result_source.clone(), s.ohpm_resolved_source.clone()));
    open_with_source(package, requested, resolved, anchor);
}

fn open_with_source(
    package: OhpmRegistryPackage,
    requested_source: Option<String>,
    source: Option<String>,
    anchor: Option<ElementRef>,
) {
    super::ohpm_link_detail_selection(&package.name);
    let dir = module_dir();
    let requested_source = requested_source
        .map(|url| url.trim().to_owned())
        .filter(|url| !url.is_empty());
    let source = source
        .map(|url| url.trim().to_owned())
        .filter(|url| !url.is_empty());
    let selected_version = normalized_version(&package.latest_version);
    let mut generation = 0;
    let mut readme_generation = 0;
    detail().update(|s| {
        s.generation = s.generation.wrapping_add(1);
        s.readme_generation = s.readme_generation.wrapping_add(1);
        generation = s.generation;
        readme_generation = s.readme_generation;
        s.view = Some(DetailView {
            package: package.clone(),
            requested_source: requested_source.clone(),
            source: source.clone(),
            tab: DetailTab::Basic,
            repository: RepositoryState::Loading,
            versions: selected_version.iter().cloned().collect(),
            selected_version: selected_version.clone(),
            changelog: ChangelogState::Loading,
            readme: ReadmeState::Loading,
            readme_notice_dismissed: false,
            anchor,
        });
    });
    let language = current_language();
    let detail_dir = dir.clone();
    let detail_source = source.clone();
    let detail_name = package.name.clone();
    let changelog_dir = dir.clone();
    let changelog_source = source.clone();
    let changelog_name = package.name.clone();
    let readme_dir = dir.clone();
    let readme_source = source.clone();
    let readme_name = package.name.clone();
    let finish_name = package.name;
    let finish_source = source;
    let finish_language = language.clone();
    let project = app_services().project;
    crate::plugins::background_task(
        move |_| {
            project
                .fetch_ohpm_package_detail(&detail_dir, detail_source.as_deref(), &detail_name)
                .map_err(|error| error.to_string())
        },
        move |result| {
            let mut restart = None;
            let mut restart_readme = None;
            detail().update(|s| {
                if s.generation != generation {
                    return;
                }
                {
                    let Some(view) = s.view.as_mut() else {
                        return;
                    };
                    if view.package.name != finish_name || view.source != finish_source {
                        return;
                    }
                    match result {
                        Ok(metadata) => {
                            view.repository = RepositoryState::Ready(metadata.repository);
                            let mut versions = Vec::new();
                            for version in metadata.versions {
                                let Some(version) = normalized_version(&version) else {
                                    continue;
                                };
                                if !versions.contains(&version) {
                                    versions.push(version);
                                }
                            }
                            if let Some(current) = view.selected_version.clone() {
                                if !versions.contains(&current) {
                                    versions.insert(0, current);
                                }
                            } else if let Some(version) = normalized_version(&metadata.version) {
                                if !versions.contains(&version) {
                                    versions.insert(0, version.clone());
                                }
                                view.selected_version = Some(version.clone());
                                view.changelog = ChangelogState::Loading;
                                view.readme = ReadmeState::Loading;
                                view.readme_notice_dismissed = false;
                                restart = Some(version);
                            }
                            view.versions = versions;
                        }
                        Err(error) => {
                            view.repository = RepositoryState::Failed(error);
                        }
                    }
                }
                if restart.is_some() {
                    s.readme_generation = s.readme_generation.wrapping_add(1);
                    restart_readme = Some(s.readme_generation);
                }
            });
            if let Some(version) = restart {
                start_changelog_fetch(
                    generation,
                    dir.clone(),
                    finish_source.clone(),
                    finish_name.clone(),
                    Some(version.clone()),
                    finish_language.clone(),
                );
                if let Some(readme_request) = restart_readme {
                    start_readme_fetch(
                        generation,
                        readme_request,
                        dir.clone(),
                        finish_source.clone(),
                        finish_name.clone(),
                        Some(version),
                        finish_language.clone(),
                    );
                }
            }
        },
    );
    start_changelog_fetch(
        generation,
        changelog_dir,
        changelog_source,
        changelog_name,
        selected_version.clone(),
        language.clone(),
    );
    start_readme_fetch(
        generation,
        readme_generation,
        readme_dir,
        readme_source,
        readme_name,
        selected_version,
        language,
    );
}

pub(crate) fn select_version(version: String) {
    let Some(version) = normalized_version(&version) else {
        return;
    };
    let project = app_services().project;
    let signal = detail();
    let mut target = None;
    signal.update(|s| {
        let generation = s.generation;
        let changed = {
            let Some(view) = s.view.as_mut() else {
                return;
            };
            if view.selected_version.as_deref() == Some(version.as_str()) {
                return;
            }
            view.selected_version = Some(version.clone());
            if !view.versions.contains(&version) {
                view.versions.push(version.clone());
            }
            view.changelog = ChangelogState::Loading;
            view.readme = ReadmeState::Loading;
            view.readme_notice_dismissed = false;
            Some((view.package.name.clone(), view.source.clone()))
        };
        if let Some((name, source)) = changed {
            s.readme_generation = s.readme_generation.wrapping_add(1);
            target = Some((generation, s.readme_generation, name, source));
        }
    });
    let Some((generation, readme_generation, name, source)) = target else {
        return;
    };
    let dir = module_dir();
    let language = current_language();
    fetch_changelog(
        project.clone(),
        signal,
        generation,
        dir.clone(),
        source.clone(),
        name.clone(),
        Some(version.clone()),
        language.clone(),
    );
    fetch_readme(
        project,
        signal,
        generation,
        readme_generation,
        dir,
        source,
        name,
        Some(version),
        language,
    );
}

pub(crate) fn retry_readme() {
    let mut target = None;
    detail().update(|s| {
        s.readme_generation = s.readme_generation.wrapping_add(1);
        let generation = s.generation;
        let request = s.readme_generation;
        let Some(view) = s.view.as_mut() else {
            return;
        };
        view.readme = ReadmeState::Loading;
        view.readme_notice_dismissed = false;
        target = Some((
            generation,
            request,
            view.package.name.clone(),
            view.source.clone(),
            view.selected_version.clone(),
        ));
    });
    let Some((generation, request, name, source, version)) = target else {
        return;
    };
    let dir = module_dir();
    let language = current_language();
    start_readme_fetch(generation, request, dir, source, name, version, language);
}

pub(crate) fn select_tab(tab: DetailTab) {
    detail().update(|s| {
        if let Some(view) = s.view.as_mut() {
            view.tab = tab;
        }
    });
}

pub(crate) fn close() {
    let mut anchor = None;
    detail().update(|s| {
        s.generation = s.generation.wrapping_add(1);
        if let Some(view) = s.view.take() {
            anchor = view.anchor;
        }
    });
    if let Some(anchor) = anchor {
        crate::projects::after_render(move || anchor.focus());
    }
}

/// Close the detail only when it still shows `package_name`; another open
/// package keeps its view and metadata request alive.
pub(crate) fn close_package(package_name: &str) {
    let matches = detail().with_untracked(|s| {
        s.view
            .as_ref()
            .is_some_and(|view| view.package.name == package_name)
    });
    if matches {
        close();
    }
}

pub(crate) fn reset() {
    detail().update(|s| {
        *s = DetailState {
            generation: s.generation.wrapping_add(1),
            readme_generation: s.readme_generation.wrapping_add(1),
            view: None,
        };
    });
}

#[cfg(test)]
pub(crate) fn seed(package: OhpmRegistryPackage, tab: DetailTab, repository: RepositoryState) {
    let selected_version = normalized_version(&package.latest_version);
    let versions = selected_version.iter().cloned().collect();
    seed_changelog(
        package,
        tab,
        repository,
        versions,
        selected_version,
        ChangelogState::Unavailable,
    );
}

#[cfg(test)]
pub(crate) fn seed_changelog(
    package: OhpmRegistryPackage,
    tab: DetailTab,
    repository: RepositoryState,
    versions: Vec<String>,
    selected_version: Option<String>,
    changelog: ChangelogState,
) {
    detail().update(|s| {
        s.generation = s.generation.wrapping_add(1);
        s.readme_generation = s.readme_generation.wrapping_add(1);
        s.view = Some(DetailView {
            package,
            requested_source: None,
            source: None,
            tab,
            repository,
            versions,
            selected_version,
            changelog,
            readme: ReadmeState::Unavailable,
            readme_notice_dismissed: false,
            anchor: None,
        });
    });
}

#[cfg(test)]
pub(crate) fn seed_readme(
    package: OhpmRegistryPackage,
    tab: DetailTab,
    repository: RepositoryState,
    readme: ReadmeState,
) {
    let selected_version = normalized_version(&package.latest_version);
    let versions = selected_version.iter().cloned().collect();
    detail().update(|s| {
        s.generation = s.generation.wrapping_add(1);
        s.readme_generation = s.readme_generation.wrapping_add(1);
        s.view = Some(DetailView {
            package,
            requested_source: None,
            source: None,
            tab,
            repository,
            versions,
            selected_version,
            changelog: ChangelogState::Unavailable,
            readme,
            readme_notice_dismissed: false,
            anchor: None,
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn detail_package() -> OhpmRegistryPackage {
        OhpmRegistryPackage {
            id: Some("101".to_owned()),
            name: "@ohos/axios".to_owned(),
            description: String::new(),
            org: None,
            author_name: String::new(),
            latest_version: "2.2.4".to_owned(),
            license: String::new(),
            keywords: Vec::new(),
            likes: 0,
            popularity: 0,
        }
    }

    fn detail_state(selected_version: Option<&str>, changelog: ChangelogState) -> DetailState {
        DetailState {
            generation: 7,
            readme_generation: 9,
            view: Some(DetailView {
                package: detail_package(),
                requested_source: Some("https://registry.example.test".to_owned()),
                source: Some("https://registry.example.test".to_owned()),
                tab: DetailTab::Changelog,
                repository: RepositoryState::Ready(None),
                versions: vec!["2.2.4".to_owned(), "2.2.3".to_owned()],
                selected_version: selected_version.map(ToOwned::to_owned),
                changelog,
                readme: ReadmeState::Loading,
                readme_notice_dismissed: false,
                anchor: None,
            }),
        }
    }

    fn request(version: Option<&str>) -> ChangelogRequest {
        ChangelogRequest {
            generation: 7,
            name: "@ohos/axios".to_owned(),
            source: Some("https://registry.example.test".to_owned()),
            version: version.map(ToOwned::to_owned),
        }
    }

    fn readme_request(version: Option<&str>) -> ReadmeRequest {
        ReadmeRequest {
            generation: 7,
            request: 9,
            name: "@ohos/axios".to_owned(),
            source: Some("https://registry.example.test".to_owned()),
            version: version.map(ToOwned::to_owned),
        }
    }

    fn changelog(version: &str, content: Option<&str>) -> OhpmPackageChangelog {
        OhpmPackageChangelog {
            name: "@ohos/axios".to_owned(),
            version: version.to_owned(),
            content: content.map(ToOwned::to_owned),
        }
    }

    fn readme(version: &str, content: Option<&str>) -> OhpmPackageReadme {
        OhpmPackageReadme {
            name: "@ohos/axios".to_owned(),
            version: version.to_owned(),
            content: content.map(ToOwned::to_owned),
            source_url: Some("https://content.example.test/README.md".to_owned()),
        }
    }

    #[test]
    fn changelog_result_requires_the_same_generation_package_version_and_source() {
        let result = Ok(changelog("2.2.4", Some("## 2.2.4\n- Current")));
        let mut stale_generation = request(Some("2.2.4"));
        stale_generation.generation = 6;
        let mut wrong_package = request(Some("2.2.4"));
        wrong_package.name = "@ohos/other".to_owned();
        let mut wrong_source = request(Some("2.2.4"));
        wrong_source.source = Some("https://other.example.test".to_owned());
        let wrong_version = request(Some("2.2.3"));
        let current_version = request(Some("2.2.4"));
        let wrong_result_package = Ok(OhpmPackageChangelog {
            name: "@ohos/other".to_owned(),
            ..changelog("2.2.4", Some("## wrong"))
        });
        let wrong_result_version = Ok(changelog("2.2.3", Some("## wrong")));

        for (request, result) in [
            (&stale_generation, result.clone()),
            (&wrong_package, result.clone()),
            (&wrong_source, result.clone()),
            (&wrong_version, result.clone()),
            (&current_version, wrong_result_package),
            (&current_version, wrong_result_version),
        ] {
            let mut state = detail_state(Some("2.2.4"), ChangelogState::Loading);
            assert!(!apply_changelog_result(&mut state, request, result));
            assert_eq!(state.view.unwrap().changelog, ChangelogState::Loading);
        }

        let mut state = detail_state(Some("2.2.4"), ChangelogState::Loading);
        assert!(apply_changelog_result(
            &mut state,
            &request(Some("2.2.4")),
            Ok(changelog("2.2.4", Some("## 2.2.4\n- Current"))),
        ));
        assert_eq!(
            state.view.unwrap().changelog,
            ChangelogState::Ready("## 2.2.4\n- Current".to_owned())
        );
    }

    #[test]
    fn changelog_result_maps_empty_missing_and_failure_states() {
        for (content, expected) in [
            (Some("   \n"), ChangelogState::Empty),
            (None, ChangelogState::Unavailable),
        ] {
            let mut state = detail_state(Some("2.2.4"), ChangelogState::Loading);
            assert!(apply_changelog_result(
                &mut state,
                &request(Some("2.2.4")),
                Ok(changelog("2.2.4", content)),
            ));
            assert_eq!(state.view.unwrap().changelog, expected);
        }
        let mut state = detail_state(Some("2.2.4"), ChangelogState::Loading);
        assert!(apply_changelog_result(
            &mut state,
            &request(Some("2.2.4")),
            Err("network down".to_owned()),
        ));
        assert_eq!(
            state.view.unwrap().changelog,
            ChangelogState::Failed("network down".to_owned())
        );
    }

    #[test]
    fn changelog_result_adopts_the_registry_version_when_none_was_selected() {
        let mut state = detail_state(None, ChangelogState::Loading);
        assert!(apply_changelog_result(
            &mut state,
            &request(None),
            Ok(changelog("2.2.4", Some("## 2.2.4"))),
        ));
        let view = state.view.unwrap();
        assert_eq!(view.selected_version.as_deref(), Some("2.2.4"));
        assert!(view.versions.contains(&"2.2.4".to_owned()));
        assert_eq!(view.changelog, ChangelogState::Ready("## 2.2.4".to_owned()));
    }

    #[test]
    fn readme_result_requires_the_same_generation_request_package_source_and_version() {
        let result = Ok(readme("2.2.4", Some("# Current")));
        let mut stale_generation = readme_request(Some("2.2.4"));
        stale_generation.generation = 6;
        let mut stale_request = readme_request(Some("2.2.4"));
        stale_request.request = 8;
        let mut wrong_package = readme_request(Some("2.2.4"));
        wrong_package.name = "@ohos/other".to_owned();
        let mut wrong_source = readme_request(Some("2.2.4"));
        wrong_source.source = Some("https://other.example.test".to_owned());
        let wrong_version = readme_request(Some("2.2.3"));
        let current_version = readme_request(Some("2.2.4"));
        let wrong_result_package = Ok(OhpmPackageReadme {
            name: "@ohos/other".to_owned(),
            ..readme("2.2.4", Some("# wrong"))
        });
        let wrong_result_version = Ok(readme("2.2.3", Some("# wrong")));

        for (request, result) in [
            (&stale_generation, result.clone()),
            (&stale_request, result.clone()),
            (&wrong_package, result.clone()),
            (&wrong_source, result.clone()),
            (&wrong_version, result.clone()),
            (&current_version, wrong_result_package),
            (&current_version, wrong_result_version),
        ] {
            let mut state = detail_state(Some("2.2.4"), ChangelogState::Loading);
            assert!(!apply_readme_result(&mut state, request, result));
            assert_eq!(state.view.unwrap().readme, ReadmeState::Loading);
        }

        let mut state = detail_state(Some("2.2.4"), ChangelogState::Loading);
        assert!(apply_readme_result(
            &mut state,
            &readme_request(Some("2.2.4")),
            Ok(readme("2.2.4", Some("# Current"))),
        ));
        assert_eq!(
            state.view.unwrap().readme,
            ReadmeState::Ready {
                content: "# Current".to_owned(),
                source_url: Some("https://content.example.test/README.md".to_owned()),
            }
        );
    }

    #[test]
    fn readme_result_maps_empty_missing_and_failure_states() {
        for (content, expected) in [
            (Some("   \n"), ReadmeState::Empty),
            (None, ReadmeState::Unavailable),
        ] {
            let mut state = detail_state(Some("2.2.4"), ChangelogState::Loading);
            assert!(apply_readme_result(
                &mut state,
                &readme_request(Some("2.2.4")),
                Ok(readme("2.2.4", content)),
            ));
            assert_eq!(state.view.unwrap().readme, expected);
        }
        let mut state = detail_state(Some("2.2.4"), ChangelogState::Loading);
        assert!(apply_readme_result(
            &mut state,
            &readme_request(Some("2.2.4")),
            Err("network down".to_owned()),
        ));
        assert_eq!(
            state.view.unwrap().readme,
            ReadmeState::Failed("network down".to_owned())
        );
    }

    #[test]
    fn repository_url_requires_an_absolute_web_url() {
        assert_eq!(classify_repository(None), RepositoryUrl::Missing);
        assert_eq!(classify_repository(Some("   ")), RepositoryUrl::Missing);
        assert_eq!(
            classify_repository(Some("https://git.example.test/team/pkg.git")),
            RepositoryUrl::Valid("https://git.example.test/team/pkg.git".into())
        );
        assert_eq!(
            classify_repository(Some(" http://git.example.test/pkg ")),
            RepositoryUrl::Valid("http://git.example.test/pkg".into())
        );
        for invalid in [
            "javascript:alert(1)",
            "file:///etc/passwd",
            "data:text/html,hi",
            "git@example.test:team/pkg.git",
            "not a url",
            "https://",
            "mailto:dev@example.test",
        ] {
            assert_eq!(
                classify_repository(Some(invalid)),
                RepositoryUrl::Invalid,
                "{invalid}"
            );
        }
    }
}
