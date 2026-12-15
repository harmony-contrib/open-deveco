//! IDE 暗色主题配色常量（对标 DevEco Studio / Zed Dark 风格）。

#[allow(dead_code)]
pub struct IdeTheme;

impl IdeTheme {
    pub const BG_BASE: u32 = 0x181a1f;
    pub const BG_PANEL: u32 = 0x1e2128;
    pub const BG_ELEVATED: u32 = 0x262a33;
    pub const BG_ACTIVE: u32 = 0x2f3542;
    pub const BG_HOVER: u32 = 0x2b303b;
    pub const BORDER: u32 = 0x303642;

    pub const TEXT_PRIMARY: u32 = 0xe6edf3;
    pub const TEXT_SECONDARY: u32 = 0x9da7b3;
    pub const TEXT_MUTED: u32 = 0x6e7681;

    pub const ACCENT_BLUE: u32 = 0x3b82f6;
    pub const ACCENT_GREEN: u32 = 0x22c55e;
    pub const ACCENT_AMBER: u32 = 0xf59e0b;
    #[allow(dead_code)]
    pub const ACCENT_RED: u32 = 0xef4444;
    pub const ACCENT_PURPLE: u32 = 0xa855f7;
}
