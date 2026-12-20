//! Typed view of the JSON emitted by `./phone snapshot`.
#![allow(dead_code)]

use serde::Deserialize;
use std::collections::HashMap;

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct Snapshot {
    pub time: String,
    pub score: i64,
    pub grade: String,
    pub findings: Vec<Finding>,
    pub data: Data,
    pub targets: Vec<Target>,
    pub backups: Vec<Backup>,
    pub adb: String,
    pub serial: String,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct Finding {
    pub sev: String,
    pub title: String,
    pub detail: String,
    pub fix: String,
    pub deduct: i64,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct Target {
    pub pkg: String,
    pub label: String,
    pub disable: Option<i64>,
    pub restrict: Option<i64>,
    pub installed: bool,
    pub enabled: bool,
    pub running_kb: i64,
    pub op: String,
    pub tier: String,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct Backup {
    pub name: String,
    pub path: String,
    pub created: String,
    pub profile: String,
    pub n_settings: i64,
    pub n_packages: i64,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct Data {
    pub serial: String,
    pub model: String,
    pub device: String,
    pub android: String,
    pub sdk: String,
    pub build: String,
    pub patch: String,
    pub hardware: String,
    pub board: String,
    pub debuggable: String,
    pub uptime: f64,
    pub ncpu: i64,
    pub cpu_busy: f64,
    pub loadavg: LoadAvg,
    pub mem: MemInfo,
    pub zram: Zram,
    pub ram_expand_mb: i64,
    pub cpuinfo: CpuInfo,
    pub ps: Vec<PsRow>,
    pub lru: Vec<LruRow>,
    pub battery: Battery,
    pub thermal: Option<i64>,
    pub battery_health: BatteryHealth,
    pub disk: DiskInfo,
    pub sdcard: Vec<(i64, String)>,
    pub settings: HashMap<String, Option<String>>,
    pub packages: Packages,
    pub dexopt: Dexopt,
    pub locks: Locks,
    pub errors: Errors,
    pub exits: Exits,
    pub dropbox: Vec<DropboxEntry>,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct LoadAvg {
    pub load1: f64,
    pub load5: f64,
    pub load15: f64,
    pub runnable: i64,
    pub tasks: i64,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct MemInfo {
    #[serde(rename = "MemTotal")]
    pub mem_total: i64,
    #[serde(rename = "MemAvailable")]
    pub mem_available: i64,
    #[serde(rename = "MemFree")]
    pub mem_free: i64,
    pub avail: i64,
    pub avail_pct: f64,
    pub swap_total: i64,
    pub swap_free: i64,
    pub swap_used: i64,
    pub swap_pct: f64,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct Zram {
    pub orig_kb: f64,
    pub compr_kb: f64,
    pub phys_kb: f64,
    pub disksize_kb: f64,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct CpuProc {
    pub pct: f64,
    pub pid: i64,
    pub name: String,
    pub user: Option<f64>,
    pub kernel: Option<f64>,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct CpuInfo {
    pub procs: Vec<CpuProc>,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct PsRow {
    pub pid: i64,
    pub ppid: i64,
    pub user: String,
    pub rss: i64,
    pub vsz: i64,
    pub stat: String,
    pub name: String,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct LruRow {
    pub idx: i64,
    pub state: String,
    pub adj: String,
    pub flags: String,
    pub pid: i64,
    pub name: String,
    pub uid: String,
    pub extra: String,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct Battery {
    pub level: i64,
    pub scale: i64,
    pub temp_c: f64,
    pub voltage_mv: i64,
    pub status: i64,
    pub health: i64,
    pub status_text: String,
    pub health_text: String,
    pub ac: bool,
    pub usb: bool,
    pub wireless: bool,
    pub tech: String,
    pub current_ma: i64,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct BatteryHealth {
    pub estimated_mah: Option<f64>,
    pub learned_mah: Option<f64>,
    pub pct: Option<f64>,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct DiskInfo {
    pub data_free_kb: i64,
    pub data_total_kb: i64,
    pub app_size: i64,
    pub app_data_size: i64,
    pub app_cache_size: i64,
    pub photos: i64,
    pub videos: i64,
    pub audio: i64,
    pub downloads: i64,
    pub system_size: i64,
    pub other: i64,
    pub packages: Vec<PkgSize>,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct PkgSize {
    pub pkg: String,
    pub app: i64,
    pub data: i64,
    pub cache: i64,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct Packages {
    pub all: Vec<String>,
    pub third: Vec<String>,
    pub disabled: Vec<String>,
    pub system: Vec<String>,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct Dexopt {
    pub counts: HashMap<String, i64>,
    pub pkg_status: HashMap<String, String>,
    pub total: i64,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct WakeLock {
    pub uid: String,
    pub name: String,
    pub seconds: f64,
    pub count: i64,
    pub pkg: String,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct Alarm {
    pub uid: String,
    pub pkg: String,
    pub seconds: f64,
    pub wakeups: i64,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct WhitelistEntry {
    pub kind: String,
    pub pkg: String,
    pub uid: String,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct Locks {
    pub wakefulness: String,
    pub wake_locks_active: Vec<String>,
    pub doze_state: String,
    pub light_state: String,
    pub charging: Option<bool>,
    pub screen_on: Option<bool>,
    pub deep_enabled: Option<bool>,
    pub light_enabled: Option<bool>,
    pub wake_locks: Vec<WakeLock>,
    pub alarms: Vec<Alarm>,
    pub whitelist: Vec<WhitelistEntry>,
    pub battery_period: String,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct FatalGroup {
    pub process: String,
    pub exception: String,
    pub caused: String,
    pub count: i64,
    pub last: String,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct NativeGroup {
    pub name: String,
    pub proc: String,
    pub count: i64,
    pub last: String,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct EvCrash {
    pub time: String,
    pub pkg: String,
    pub detail: String,
    pub tag: String,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct TagStat {
    pub level: String,
    pub tag: String,
    pub count: i64,
    pub noise: i64,
    pub sample: String,
    pub last: String,
    pub is_noise: bool,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct Errors {
    pub lines_scanned: i64,
    pub events_lines: i64,
    pub fatal_groups: Vec<FatalGroup>,
    pub fatal_total: i64,
    pub native_groups: Vec<NativeGroup>,
    pub anr_lines: Vec<String>,
    pub ev_crashes: Vec<EvCrash>,
    pub ev_anrs: Vec<EvCrash>,
    pub kill_pkgs: Vec<(String, i64)>,
    pub kill_reasons: Vec<(String, i64)>,
    pub notable_tags: Vec<TagStat>,
    pub noise_tags: Vec<TagStat>,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct ExitInfo {
    pub pkg: String,
    pub ts: String,
    pub code: i64,
    pub reason: String,
    pub subreason: String,
    pub description: String,
    pub age_h: f64,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct Exits {
    pub crashes: Vec<ExitInfo>,
    pub lmk: Vec<ExitInfo>,
    pub now: String,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct DropboxEntry {
    pub time: String,
    pub tag: String,
    pub meta: String,
}
