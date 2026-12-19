use std::path::PathBuf;

/// An editable release rule file and the module options that reference it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Obfuscation {
    pub module: String,
    pub enabled: bool,
    pub files: Vec<String>,
    pub selected: usize,
    pub rules: String,
    pub revision: String,
}

/// A module and target whose release rules were checked in the project service.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleaseModule {
    pub name: String,
    pub directory: PathBuf,
    pub target: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleasePlan {
    pub product: String,
    pub modules: Vec<ReleaseModule>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleaseArchive {
    pub directory: PathBuf,
    pub product: String,
    pub bundle: String,
    pub permissions: Vec<String>,
    pub modules: Vec<String>,
}
