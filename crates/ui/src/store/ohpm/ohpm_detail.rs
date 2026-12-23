//! OHPM 包详情与源码仓库元数据状态。注册表访问统一通过 `ProjectService`。
use super::*;
use open_deveco_core::OhpmRegistryPackage;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum DetailTab {
    #[default]
    Basic,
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

#[derive(Clone)]
pub(crate) struct DetailView {
    pub package: OhpmRegistryPackage,
    pub source: Option<String>,
    pub tab: DetailTab,
    pub repository: RepositoryState,
    pub anchor: Option<ElementRef>,
}

#[derive(Clone, Default)]
pub(crate) struct DetailState {
    pub generation: u64,
    pub view: Option<DetailView>,
}

fn detail() -> Signal<DetailState> {
    crate::projects::local::<DetailState>()
}

pub(crate) fn visible() -> bool {
    detail().with(|s| s.view.is_some())
}

pub(crate) fn visible_untracked() -> bool {
    detail().with_untracked(|s| s.view.is_some())
}

pub(crate) fn view_untracked() -> Option<DetailView> {
    detail().with_untracked(|s| s.view.clone())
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

pub(crate) fn open(package: OhpmRegistryPackage, anchor: Option<ElementRef>) {
    let root = current_project_root();
    let dir = ohpm_active_module()
        .map(|module| module.package_dir)
        .unwrap_or_else(|| root.clone());
    let source = state().with(|s| s.ohpm_resolved_source.clone());
    let mut generation = 0;
    detail().update(|s| {
        s.generation = s.generation.wrapping_add(1);
        generation = s.generation;
        s.view = Some(DetailView {
            package: package.clone(),
            source: source.clone(),
            tab: DetailTab::Basic,
            repository: RepositoryState::Loading,
            anchor,
        });
    });
    let name = package.name.clone();
    let finish_name = package.name;
    let project = app_services().project;
    crate::plugins::background_task(
        move |_| {
            project
                .fetch_ohpm_package_detail(&dir, source.as_deref(), &name)
                .map_err(|error| error.to_string())
        },
        move |result| {
            detail().update(|s| {
                if s.generation != generation {
                    return;
                }
                let Some(view) = s.view.as_mut() else {
                    return;
                };
                if view.package.name != finish_name {
                    return;
                }
                view.repository = match result {
                    Ok(metadata) => RepositoryState::Ready(metadata.repository),
                    Err(error) => RepositoryState::Failed(error),
                };
            });
        },
    );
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

pub(crate) fn reset() {
    detail().update(|s| {
        *s = DetailState {
            generation: s.generation.wrapping_add(1),
            view: None,
        };
    });
}

#[cfg(test)]
pub(crate) fn seed(package: OhpmRegistryPackage, tab: DetailTab, repository: RepositoryState) {
    detail().update(|s| {
        s.generation = s.generation.wrapping_add(1);
        s.view = Some(DetailView {
            package,
            source: None,
            tab,
            repository,
            anchor: None,
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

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
