//! OpenHarmony's DisplayManagerService advertises debug commands even on
//! non-folding devices. Only enable commands for a readable, compatible screen.
use super::*;
use open_deveco_core::EmulatorFoldState as Fold;
use std::time::{Duration, Instant};

const FOLDS: [(Fold, &str, &str); 3] = [
    (Fold::Open, "-y", "EXPAND"),
    (Fold::HalfOpen, "-z", "HALF_FOLD"),
    (Fold::Closed, "-p", "FOLDED"),
];

fn field<'a>(raw: &'a str, key: &str) -> Option<&'a str> {
    raw.lines().find_map(|line| {
        let (name, value) = line.split_once(':')?;
        (name.trim() == key).then(|| value.trim())
    })
}

fn rotation(raw: &str) -> Option<u16> {
    let n: u16 = field(raw, "Rotation")?.parse().ok()?;
    match n {
        0..=3 => Some(n),
        90 | 180 | 270 => Some(n / 90),
        _ => None,
    }
}

fn capabilities(help: &str, screen: &str, caps: &mut EmulatorCapabilities) {
    let flag = |arg| {
        help.lines()
            .any(|line| line.split_ascii_whitespace().next() == Some(arg))
    };
    caps.rotation = flag("-motion") && rotation(screen).is_some();
    let status = field(screen, "DisplayFoldStatus");
    if field(screen, "FoldLockStatus") != Some("LOCKED")
        && FOLDS.iter().any(|(_, _, s)| Some(*s) == status)
    {
        caps.folds.extend(
            FOLDS
                .into_iter()
                .filter_map(|(fold, arg, _)| flag(arg).then_some(fold)),
        );
    }
}

impl Guest {
    fn dms(&self, arg: &str) -> CoreResult<String> {
        let response = self.shell(&["hidumper", "-s", "DisplayManagerService", "-a", arg])?;
        if response.contains("arguments are illegal") || response.contains("[error]") {
            return Err(failed("DisplayManagerService rejected the control"));
        }
        Ok(response)
    }

    pub(super) fn probe_display(&self, caps: &mut EmulatorCapabilities) {
        if self
            .shell(&["param", "get", "const.security.developermode.state"])
            .is_ok_and(|value| value.trim() == "true")
            && let Ok(help) = self.dms("-h")
            && let Ok(screen) = self.dms("-a")
        {
            capabilities(&help, &screen, caps);
        }
    }

    pub(super) fn display_size(&self) -> CoreResult<Option<(u32, u32)>> {
        let raw = self.dms("-a")?;
        let dimension = |key| {
            field(&raw, key)?
                .parse::<u32>()
                .ok()
                .filter(|n| (1..=16384).contains(n))
        };
        Ok(dimension("Width")
            .zip(dimension("Height"))
            .or_else(|| dimension("VirtualWidth").zip(dimension("VirtualHeight"))))
    }

    fn change(&self, arg: &str, applied: impl Fn(&str) -> bool, error: &str) -> CoreResult<()> {
        self.dms(arg)?;
        // DMS updates the screen asynchronously. Never replay the mutation
        // or change the user's rotation lock to force the desired state.
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            if applied(&self.dms("-a")?) {
                return Ok(());
            }
            if Instant::now() >= deadline {
                return Err(failed(error));
            }
            std::thread::sleep(Duration::from_millis(80));
        }
    }

    pub(super) fn rotate(&self, clockwise: bool) -> CoreResult<()> {
        let current =
            rotation(&self.dms("-a")?).ok_or_else(|| failed("Cannot read display rotation"))?;
        let next = (current + if clockwise { 1 } else { 3 }) % 4;
        self.change(
            &format!("-motion,{next}"),
            |raw| rotation(raw) == Some(next),
            "The display did not rotate. Check auto-rotate and the app's orientation.",
        )
    }

    pub(super) fn fold(&self, fold: Fold) -> CoreResult<()> {
        let (_, arg, wanted) = FOLDS
            .into_iter()
            .find(|(f, _, _)| *f == fold)
            .ok_or_else(|| invalid("Unsupported fold state"))?;
        self.change(
            arg,
            |raw| field(raw, "DisplayFoldStatus") == Some(wanted),
            "The display did not apply the requested fold state",
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn motion_and_fold_require_matching_flags_and_real_display_state() {
        let help = "-motion |sensor\n-yy |triple fold\n-p |fold\n-z |half";
        let mut cap = EmulatorCapabilities::default();
        capabilities(help, "Rotation: 90\nDisplayFoldStatus: UNKNOWN", &mut cap);
        assert!(cap.rotation);
        assert!(cap.folds.is_empty());
        capabilities(
            help,
            "Rotation: 10\nDisplayFoldStatus: EXPAND\nFoldLockStatus: LOCKED",
            &mut cap,
        );
        assert!(!cap.rotation && cap.folds.is_empty());
        capabilities(help, "Rotation: 0\nDisplayFoldStatus: FOLDED", &mut cap);
        assert_eq!(cap.folds, [Fold::HalfOpen, Fold::Closed]);
        assert_eq!(rotation("Rotation: 270"), Some(3));
        assert_eq!(rotation("DefaultDeviceRotationOffset: 3"), None);
    }
}
