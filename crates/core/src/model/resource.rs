//! Resource directory qualifier model shared by the project scanner and the
//! creation wizard. The order of folder segments is fixed by HarmonyOS:
//! MCC/MNC, locale, orientation, device, colour mode and density.
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ResourceOrientation {
    Vertical,
    Horizontal,
}

impl ResourceOrientation {
    pub const ALL: [Self; 2] = [Self::Vertical, Self::Horizontal];

    pub const fn id(self) -> &'static str {
        match self {
            Self::Vertical => "vertical",
            Self::Horizontal => "horizontal",
        }
    }

    pub fn from_id(value: &str) -> Option<Self> {
        match value {
            "vertical" | "port" => Some(Self::Vertical),
            "horizontal" | "land" => Some(Self::Horizontal),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ResourceColorMode {
    Light,
    Dark,
}

impl ResourceColorMode {
    pub const ALL: [Self; 2] = [Self::Light, Self::Dark];

    pub const fn id(self) -> &'static str {
        match self {
            Self::Light => "light",
            Self::Dark => "dark",
        }
    }

    pub fn from_id(value: &str) -> Option<Self> {
        match value {
            "light" => Some(Self::Light),
            "dark" => Some(Self::Dark),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ResourceDensity {
    Sdpi,
    Mdpi,
    Ldpi,
    Xldpi,
    Xxldpi,
    Xxxldpi,
}

impl ResourceDensity {
    pub const ALL: [Self; 6] = [
        Self::Sdpi,
        Self::Mdpi,
        Self::Ldpi,
        Self::Xldpi,
        Self::Xxldpi,
        Self::Xxxldpi,
    ];

    pub const fn id(self) -> &'static str {
        match self {
            Self::Sdpi => "sdpi",
            Self::Mdpi => "mdpi",
            Self::Ldpi => "ldpi",
            Self::Xldpi => "xldpi",
            Self::Xxldpi => "xxldpi",
            Self::Xxxldpi => "xxxldpi",
        }
    }

    pub fn from_id(value: &str) -> Option<Self> {
        match value {
            "sdpi" => Some(Self::Sdpi),
            "mdpi" | "hdpi" => Some(Self::Mdpi),
            "ldpi" | "xhdpi" => Some(Self::Ldpi),
            "xldpi" | "xxhdpi" => Some(Self::Xldpi),
            "xxldpi" | "xxxhdpi" => Some(Self::Xxldpi),
            "xxxldpi" => Some(Self::Xxxldpi),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ResourceDevice {
    Phone,
    Tablet,
    Tv,
    Car,
    Wearable,
    LiteWearable,
    SmartVision,
    TwoInOne,
    Pc,
}

impl ResourceDevice {
    pub const ALL: [Self; 9] = [
        Self::Phone,
        Self::Tablet,
        Self::TwoInOne,
        Self::Car,
        Self::Wearable,
        Self::Tv,
        Self::Pc,
        Self::LiteWearable,
        Self::SmartVision,
    ];

    pub const fn id(self) -> &'static str {
        match self {
            Self::Phone => "phone",
            Self::Tablet => "tablet",
            Self::Tv => "tv",
            Self::Car => "car",
            Self::Wearable => "wearable",
            Self::LiteWearable => "liteWearable",
            Self::SmartVision => "smartVision",
            Self::TwoInOne => "2in1",
            Self::Pc => "pc",
        }
    }

    pub fn from_id(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|device| device.id() == value)
    }
}

/// One resource directory's qualifier selection.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ResourceQualifier {
    pub mcc: Option<String>,
    pub mnc: Option<String>,
    pub language: Option<String>,
    pub script: Option<String>,
    pub region: Option<String>,
    pub orientation: Option<ResourceOrientation>,
    pub device: Option<ResourceDevice>,
    pub color_mode: Option<ResourceColorMode>,
    pub density: Option<ResourceDensity>,
}

impl ResourceQualifier {
    pub fn is_empty(&self) -> bool {
        self.mcc.is_none()
            && self.mnc.is_none()
            && self.language.is_none()
            && self.script.is_none()
            && self.region.is_none()
            && self.orientation.is_none()
            && self.device.is_none()
            && self.color_mode.is_none()
            && self.density.is_none()
    }

    /// Build the directory name. Returns `None` when any selected value is
    /// malformed or contradicts another selection (for example MNC without MCC).
    pub fn build(&self) -> Option<String> {
        if self.is_empty() {
            return Some("base".into());
        }
        let mut parts = Vec::new();
        if let Some(mcc) = self.mcc.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            if mcc.len() != 3 || !mcc.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            let mut mobile = format!("mcc{mcc}");
            if let Some(mnc) = self.mnc.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                if !(1..=3).contains(&mnc.len()) || !mnc.bytes().all(|b| b.is_ascii_digit()) {
                    return None;
                }
                let value: u16 = mnc.parse().ok()?;
                mobile.push_str(&format!("_mnc{value:02}"));
            }
            parts.push(mobile);
        } else if self
            .mnc
            .as_deref()
            .is_some_and(|value| !value.trim().is_empty())
        {
            return None;
        }
        let language = self
            .language
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let script = self
            .script
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let region = self
            .region
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        if language.is_none() && (script.is_some() || region.is_some()) {
            return None;
        }
        if let Some(language) = language {
            if !(2..=3).contains(&language.len())
                || !language.bytes().all(|b| b.is_ascii_lowercase())
            {
                return None;
            }
            let mut locale = language.to_owned();
            if let Some(script) = script {
                if script.len() != 4
                    || !script.as_bytes()[0].is_ascii_uppercase()
                    || !script.as_bytes()[1..]
                        .iter()
                        .all(|b| b.is_ascii_lowercase())
                {
                    return None;
                }
                locale.push('_');
                locale.push_str(script);
            }
            if let Some(region) = region {
                let valid = (region.len() == 2 && region.bytes().all(|b| b.is_ascii_uppercase()))
                    || (region.len() == 3 && region.bytes().all(|b| b.is_ascii_digit()));
                if !valid {
                    return None;
                }
                locale.push('_');
                locale.push_str(region);
            }
            parts.push(locale);
        }
        if let Some(orientation) = self.orientation {
            parts.push(orientation.id().into());
        }
        if let Some(device) = self.device {
            parts.push(device.id().into());
        }
        if let Some(mode) = self.color_mode {
            parts.push(mode.id().into());
        }
        if let Some(density) = self.density {
            parts.push(density.id().into());
        }
        Some(parts.join("-"))
    }

    /// Parse an existing folder name, enforcing the canonical group order and
    /// uniqueness of each qualifier group.
    pub fn from_folder(name: &str) -> Option<Self> {
        let name = name.trim();
        if name == "base" {
            return Some(Self::default());
        }
        if name.is_empty() || name.starts_with('-') || name.ends_with('-') {
            return None;
        }
        let mut out = Self::default();
        let mut previous = 0u8;
        for part in name.split('-') {
            let group = if part.is_empty() {
                return None;
            } else if part.starts_with("mcc") {
                parse_mobile(part, &mut out)?;
                1u8
            } else if let Some(orientation) = ResourceOrientation::from_id(part) {
                out.orientation = Some(orientation);
                3
            } else if let Some(device) = ResourceDevice::from_id(part) {
                out.device = Some(device);
                4
            } else if let Some(mode) = ResourceColorMode::from_id(part) {
                out.color_mode = Some(mode);
                5
            } else if let Some(density) = ResourceDensity::from_id(part) {
                out.density = Some(density);
                6
            } else if looks_like_locale(part) {
                parse_locale(part, &mut out)?;
                2
            } else {
                return None;
            };
            if group <= previous {
                return None;
            }
            previous = group;
        }
        // Normalising through build rejects malformed combinations (e.g. MNc
        // without MCC) while also proving the folder is in canonical order.
        out.build().map(|_| out)
    }
}

fn parse_mobile(part: &str, out: &mut ResourceQualifier) -> Option<()> {
    if out.mcc.is_some() || !part.starts_with("mcc") {
        return None;
    }
    let rest = &part[3..];
    let (mcc, mnc) = rest.split_once("_mnc").unwrap_or((rest, ""));
    if mcc.len() != 3 || !mcc.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    if !mnc.is_empty()
        && (!(2..=3).contains(&mnc.len()) || !mnc.bytes().all(|b| b.is_ascii_digit()))
    {
        return None;
    }
    out.mcc = Some(mcc.to_owned());
    if !mnc.is_empty() {
        out.mnc = Some(mnc.to_owned());
    }
    Some(())
}

fn locale_parts(part: &str) -> Option<(&str, Option<&str>, Option<&str>)> {
    let pieces: Vec<_> = part.split('_').collect();
    let language = *pieces.first()?;
    if !(2..=3).contains(&language.len()) || !language.bytes().all(|b| b.is_ascii_lowercase()) {
        return None;
    }
    let mut script = None;
    let mut region = None;
    match pieces.as_slice() {
        [_] => {}
        [_, second] if is_script(second) => script = Some(*second),
        [_, second] if is_region(second) => region = Some(*second),
        [_, second, third] if is_script(second) && is_region(third) => {
            script = Some(*second);
            region = Some(*third);
        }
        _ => return None,
    }
    Some((language, script, region))
}

fn is_script(value: &str) -> bool {
    value.len() == 4
        && value.as_bytes()[0].is_ascii_uppercase()
        && value.as_bytes()[1..].iter().all(|b| b.is_ascii_lowercase())
}

fn is_region(value: &str) -> bool {
    (value.len() == 2 && value.bytes().all(|b| b.is_ascii_uppercase()))
        || (value.len() == 3 && value.bytes().all(|b| b.is_ascii_digit()))
}

fn looks_like_locale(part: &str) -> bool {
    locale_parts(part).is_some()
}

fn parse_locale(part: &str, out: &mut ResourceQualifier) -> Option<()> {
    if out.language.is_some() {
        return None;
    }
    let (language, script, region) = locale_parts(part)?;
    out.language = Some(language.to_owned());
    out.script = script.map(str::to_owned);
    out.region = region.map(str::to_owned);
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_and_parses_canonical_qualifiers() {
        let qualifier = ResourceQualifier {
            mcc: Some("460".into()),
            mnc: Some("00".into()),
            language: Some("zh".into()),
            script: Some("Hans".into()),
            region: Some("CN".into()),
            orientation: Some(ResourceOrientation::Horizontal),
            device: Some(ResourceDevice::Car),
            color_mode: Some(ResourceColorMode::Dark),
            density: Some(ResourceDensity::Xldpi),
        };
        assert_eq!(
            qualifier.build().as_deref(),
            Some("mcc460_mnc00-zh_Hans_CN-horizontal-car-dark-xldpi")
        );
        assert_eq!(
            ResourceQualifier::from_folder("mcc460_mnc00-zh_Hans_CN-horizontal-car-dark-xldpi"),
            Some(qualifier)
        );
        assert_eq!(
            ResourceQualifier::default().build().as_deref(),
            Some("base")
        );
        assert_eq!(
            ResourceQualifier::from_folder("zh_Hans")
                .and_then(|q| q.build())
                .as_deref(),
            Some("zh_Hans")
        );
        assert_eq!(
            ResourceQualifier::from_folder("phone-dark")
                .and_then(|q| q.build())
                .as_deref(),
            Some("phone-dark")
        );
        for bad in [
            "zh_CN-dark-horizontal",
            "mcc1",
            "mnc00",
            "zh-Hans",
            "phone--sdpi",
            "",
        ] {
            assert!(ResourceQualifier::from_folder(bad).is_none(), "{bad}");
        }
    }
}
