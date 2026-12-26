//! Global workbench appearance and independent document and console palettes.
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, path::PathBuf, time::SystemTime};

/// Built-in light and dark palette shared by UI composition and document
/// validation.
pub const THEME_BASE_JSON: &str = include_str!("theme/base.json");

/// Built-in roles that custom themes may also set independently for the
/// editor and terminal surfaces.
pub const THEME_SURFACE_ROLES: [&str; 7] = [
    "background",
    "foreground",
    "muted",
    "muted-foreground",
    "sidebar-primary",
    "sidebar-primary-foreground",
    "ring",
];

#[derive(Clone, Copy, Default, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum ThemeMode {
    Light,
    Dark,
    HighContrast,
    #[default]
    System,
}

#[derive(Clone, Copy, Default, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum ColorScheme {
    /// Follow the interface for editors and the editor for terminals.
    #[default]
    Inherit,
    Light,
    Dark,
    HighContrast,
}

#[derive(Debug, Default, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct ThemeSettings {
    pub mode: ThemeMode,
    pub editor: ColorScheme,
    pub terminal: ColorScheme,
    /// Use the high-contrast palette when the OS requests dark appearance.
    pub contrast_at_night: bool,
    /// A user-selected file, never inferred from workspace contents.
    pub custom: Option<PathBuf>,
    /// Selected plugin icon theme ID (`None` uses built-in icons).
    pub icon_theme: Option<String>,
}
#[derive(Clone, Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ThemeColors {
    pub light: BTreeMap<String, String>,
    pub dark: BTreeMap<String, String>,
}

#[derive(Clone, Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ThemeDocument {
    pub name: String,
    #[serde(rename = "cssVars")]
    pub colors: ThemeColors,
    pub syntax: BTreeMap<String, String>,
    pub ansi: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThemeUpdate {
    pub revision: (SystemTime, u64),
    pub document: ThemeDocument,
}
