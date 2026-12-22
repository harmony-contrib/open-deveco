//! Energy observations contain no raw system dumps, location data or other apps' records.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum EnergyAlert {
    BackgroundLock,
    FrequentTimer,
    FrequentLocation,
}

#[derive(Clone, Debug, PartialEq, Default, serde::Serialize, serde::Deserialize)]
pub struct EnergySample {
    pub time_ms: f64,
    /// Whole-device discharge. Component estimates are independent and may be unavailable.
    pub total_mw: Option<f64>,
    /// Accumulated energy, available only across uninterrupted discharge readings.
    pub discharge_mwh: Option<f64>,
    pub cpu_mw: Option<f64>,
    pub display_mw: Option<f64>,
    pub gpu_mw: Option<f64>,
    pub network_mw: Option<f64>,
    pub location_mw: Option<f64>,
    pub cpu_frequency_khz: Option<u64>,
    pub background_lock_ms: Option<u64>,
    pub timer_interval_ms: Option<u64>,
    pub location_interval_ms: Option<u64>,
    pub alerts: Vec<EnergyAlert>,
}

/// Discharge and service counters before interval normalization.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct EnergyReading {
    pub voltage_mv: Option<f64>,
    pub discharge_ma: Option<f64>,
    pub cpu_frequency_khz: Option<u64>,
    pub cpu_time_ms: Option<u64>,
    pub screen_time_ms: Option<u64>,
    pub wifi_time_ms: Option<u64>,
    pub gnss_time_ms: Option<u64>,
    pub cpu_active_ma: Option<f64>,
    pub screen_on_ma: Option<f64>,
    pub wifi_on_ma: Option<f64>,
    pub gnss_on_ma: Option<f64>,
    pub gpu_mw: Option<f64>,
    pub alarm_count: Option<u64>,
    pub background_lock_ms: Option<u64>,
    pub timer_interval_ms: Option<u64>,
    pub location_interval_ms: Option<u64>,
    pub background: Option<bool>,
}
