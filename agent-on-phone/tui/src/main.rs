//! phone-tui — ratatui front end for the phone diagnostics/optimizer engine.
mod backend;
mod model;
mod ui;

use backend::{Msg, LiveSample};
use model::*;
use ratatui::crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::mpsc::{self, Sender};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tab {
    Dashboard,
    Processes,
    Apps,
    Errors,
    Locks,
    Live,
    Optimize,
    Settings,
    Backups,
    Log,
}

impl Tab {
    pub const ALL: [Tab; 10] = [
        Tab::Dashboard,
        Tab::Processes,
        Tab::Apps,
        Tab::Errors,
        Tab::Locks,
        Tab::Live,
        Tab::Optimize,
        Tab::Settings,
        Tab::Backups,
        Tab::Log,
    ];
    pub fn title(self) -> &'static str {
        match self {
            Tab::Dashboard => " Dashboard",
            Tab::Processes => " Processes",
            Tab::Apps => " Apps / Bloat",
            Tab::Errors => " Errors",
            Tab::Locks => " Locks",
            Tab::Live => " Live Monitor",
            Tab::Optimize => " Optimize",
            Tab::Settings => " Settings",
            Tab::Backups => " Backups",
            Tab::Log => " Activity Log",
        }
    }
    pub fn index(self) -> usize {
        Tab::ALL.iter().position(|t| *t == self).unwrap_or(0)
    }
    pub fn from_index(i: usize) -> Tab {
        Tab::ALL[i % Tab::ALL.len()]
    }
    pub fn next(self) -> Tab {
        Tab::from_index(self.index() + 1)
    }
    pub fn prev(self) -> Tab {
        Tab::from_index(self.index() + Tab::ALL.len() - 1)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Profile {
    Safe,
    Balanced,
    Aggressive,
}
impl Profile {
    pub fn as_str(self) -> &'static str {
        match self {
            Profile::Safe => "safe",
            Profile::Balanced => "balanced",
            Profile::Aggressive => "aggressive",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Profile::Safe => "SAFE",
            Profile::Balanced => "BALANCED",
            Profile::Aggressive => "AGGRESSIVE",
        }
    }
    pub fn level(self) -> i64 {
        match self {
            Profile::Safe => 1,
            Profile::Balanced => 2,
            Profile::Aggressive => 3,
        }
    }
    pub fn next(self) -> Profile {
        match self {
            Profile::Safe => Profile::Balanced,
            Profile::Balanced => Profile::Aggressive,
            Profile::Aggressive => Profile::Safe,
        }
    }
    pub fn prev(self) -> Profile {
        match self {
            Profile::Safe => Profile::Aggressive,
            Profile::Balanced => Profile::Safe,
            Profile::Aggressive => Profile::Balanced,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DexoptMode {
    Off,
    SpeedProfile,
    Speed,
}
impl DexoptMode {
    pub fn label(self) -> &'static str {
        match self {
            DexoptMode::Off => "OFF",
            DexoptMode::SpeedProfile => "SPEED-PROFILE",
            DexoptMode::Speed => "SPEED",
        }
    }
    pub fn next(self) -> DexoptMode {
        match self {
            DexoptMode::Off => DexoptMode::SpeedProfile,
            DexoptMode::SpeedProfile => DexoptMode::Speed,
            DexoptMode::Speed => DexoptMode::Off,
        }
    }
    pub fn prev(self) -> DexoptMode {
        match self {
            DexoptMode::Off => DexoptMode::Speed,
            DexoptMode::SpeedProfile => DexoptMode::Off,
            DexoptMode::Speed => DexoptMode::SpeedProfile,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ProcSort {
    Rss,
    Cpu,
    Name,
}
impl ProcSort {
    pub fn label(self) -> &'static str {
        match self {
            ProcSort::Rss => "RSS memory",
            ProcSort::Cpu => "CPU %",
            ProcSort::Name => "name",
        }
    }
    pub fn next(self) -> ProcSort {
        match self {
            ProcSort::Rss => ProcSort::Cpu,
            ProcSort::Cpu => ProcSort::Name,
            ProcSort::Name => ProcSort::Rss,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum AppsFilter {
    All,
    Enabled,
    Running,
    Disabled,
}
impl AppsFilter {
    pub fn label(self) -> &'static str {
        match self {
            AppsFilter::All => "all",
            AppsFilter::Enabled => "enabled",
            AppsFilter::Running => "running",
            AppsFilter::Disabled => "disabled",
        }
    }
    pub fn next(self) -> AppsFilter {
        match self {
            AppsFilter::All => AppsFilter::Enabled,
            AppsFilter::Enabled => AppsFilter::Running,
            AppsFilter::Running => AppsFilter::Disabled,
            AppsFilter::Disabled => AppsFilter::All,
        }
    }
}

#[derive(Clone, Debug)]
pub enum Action {
    RunOptimize { profile: Profile, dexopt: DexoptMode, dry: bool },
    Restore { name: String, path: String },
    Shell { cmd: String, label: String },
    Reboot,
}

#[derive(Clone, Debug)]
pub enum Popup {
    Help,
    Message { title: String, body: String },
    Confirm { title: String, body: String, action: Action },
    AppMenu { pkg: String, title: String, sel: usize, items: Vec<(String, Action)> },
}

#[derive(Debug, Clone)]
pub struct ProcRow {
    pub pid: i64,
    pub rss_kb: i64,
    pub cpu: Option<f64>,
    pub user: String,
    pub state: String,
    pub name: String,
}

#[derive(Default, Debug)]
pub struct OptPlan {
    pub settings: Vec<String>,
    pub disables: Vec<(String, String, String)>, // pkg, label, tier
    pub restricts: Vec<(String, String)>,        // pkg, label
    pub stops: Vec<String>,
    pub trim: Option<String>,
    pub killall: bool,
    pub dexopt: Option<String>,
}
impl OptPlan {
    pub fn is_empty(&self) -> bool {
        self.settings.is_empty()
            && self.disables.is_empty()
            && self.restricts.is_empty()
            && self.trim.is_none()
            && !self.killall
            && self.dexopt.is_none()
    }
}

pub const SETTING_ROWS: [(&str, &str, &[&str], &str); 5] = [
    ("window_animation_scale", "Window animation scale", &["0", "0.5", "1.0"], "0.5"),
    ("transition_animation_scale", "Transition animation scale", &["0", "0.5", "1.0"], "0.5"),
    ("animator_duration_scale", "Animator duration scale", &["0", "0.5", "1.0"], "0.5"),
    ("wifi_scan_always_enabled", "Always-on Wi-Fi scanning", &["0", "1"], "0"),
    ("ble_scan_always_enabled", "Always-on Bluetooth scanning", &["0", "1"], "0"),
];
/// Rows after the 5 settings: apply pending, reset defaults, kill cached, reboot.
pub const SETTING_ACTION_ROWS: [&str; 4] = [
    "Apply pending settings now",
    "Reset edits to recommended defaults",
    "Kill all cached background processes (am kill-all)",
    "Reboot phone",
];
pub const SETTING_ROW_COUNT: usize = 9;

#[derive(Default, Debug)]
pub struct LiveHist {
    pub cpu: Vec<u64>,
    pub mem: Vec<u64>,
    pub load: Vec<u64>,
    pub temp: Vec<u64>,
}

pub struct App {
    pub root: PathBuf,
    pub serial_arg: Option<String>,
    pub tab: Tab,
    pub snap: Option<Snapshot>,
    pub error: Option<String>,
    pub refreshing: bool,
    pub busy: Option<String>,
    pub status: String,
    pub log: Vec<String>,
    pub log_back: usize,
    pub popup: Option<Popup>,
    pub quit: bool,
    pub spinner: usize,
    // dashboard
    pub dash_scroll: u16,
    // processes
    pub proc_sort: ProcSort,
    pub proc_sel: usize,
    // apps
    pub profile: Profile,
    pub apps_filter: AppsFilter,
    pub apps_sel: usize,
    // errors / locks
    pub errors_scroll: u16,
    pub locks_scroll: u16,
    // optimize
    pub dexopt: DexoptMode,
    pub opt_scroll: u16,
    // settings
    pub set_sel: usize,
    pub edits: BTreeMap<String, String>,
    // backups
    pub backup_sel: usize,
    // live
    pub live: Option<LiveSample>,
    pub live_hist: LiveHist,
    pub live_pending: bool,
    pub live_last: Instant,
    pub live_prev_stat: Option<(u64, u64)>,
}

impl App {
    pub fn new(root: PathBuf, serial_arg: Option<String>) -> App {
        App {
            root,
            serial_arg,
            tab: Tab::Dashboard,
            snap: None,
            error: None,
            refreshing: false,
            busy: None,
            status: "Starting…".into(),
            log: vec!["phone-tui started — collecting device snapshot…".into()],
            log_back: 0,
            popup: None,
            quit: false,
            spinner: 0,
            dash_scroll: 0,
            proc_sort: ProcSort::Rss,
            proc_sel: 0,
            profile: Profile::Balanced,
            apps_filter: AppsFilter::All,
            apps_sel: 0,
            errors_scroll: 0,
            locks_scroll: 0,
            dexopt: DexoptMode::Off,
            opt_scroll: 0,
            set_sel: 0,
            edits: BTreeMap::new(),
            backup_sel: 0,
            live: None,
            live_hist: LiveHist::default(),
            live_pending: false,
            live_last: Instant::now() - Duration::from_secs(10),
            live_prev_stat: None,
        }
    }

    pub fn serial(&self) -> Option<String> {
        self.snap
            .as_ref()
            .map(|s| s.serial.clone())
            .filter(|s| !s.is_empty())
            .or_else(|| self.serial_arg.clone())
    }

    pub fn setting(&self, key: &str) -> Option<String> {
        let s = self.snap.as_ref()?;
        s.data.settings.get(key).cloned().flatten()
    }

    pub fn setting_shown(&self, key: &str) -> String {
        match self.edits.get(key) {
            Some(v) => format!("{} (pending)", v),
            None => self
                .setting(key)
                .unwrap_or_else(|| "unset".into()),
        }
    }

    pub fn log_line(&mut self, line: impl Into<String>) {
        self.log.push(line.into());
        if self.log.len() > 6000 {
            let drop = self.log.len() - 5000;
            self.log.drain(0..drop);
        }
    }

    // ── snapshot ──────────────────────────────────────────────────────────
    pub fn start_snapshot(&mut self, tx: &Sender<Msg>) {
        if self.refreshing {
            return;
        }
        self.refreshing = true;
        let serial = self.serial_arg.clone();
        backend::spawn_snapshot(self.root.clone(), serial, tx.clone());
    }

    pub fn handle_msg(&mut self, msg: Msg, tx: &Sender<Msg>) {
        match msg {
            Msg::Line(l) => self.log_line(l),
            Msg::Snapshot(res) => {
                self.refreshing = false;
                match res {
                    Ok(s) => {
                        self.error = None;
                        self.log_line(format!(
                            "── snapshot: score {}/100 {} · {} packages disabled · {} findings ──",
                            s.score,
                            s.grade,
                            s.data.packages.disabled.len(),
                            s.findings.len()
                        ));
                        self.snap = Some(s);
                        self.clamp_selection();
                        self.status = format!("Snapshot updated {}", now_hm());
                    }
                    Err(e) => {
                        self.error = Some(e.clone());
                        self.status = "Snapshot failed".into();
                        self.log_line(format!("✘ snapshot failed: {e}"));
                    }
                }
            }
            Msg::JobDone { title, ok, refresh, reboot } => {
                self.busy = None;
                self.log_line(format!(
                    "{} {} {}",
                    if ok { "✔" } else { "✘" },
                    title,
                    if ok { "completed" } else { "failed" }
                ));
                self.log_line(String::new());
                if reboot {
                    self.status = "Reboot requested — press r to refresh once the phone is back.".into();
                } else if refresh && ok {
                    self.status = format!("{title} done — refreshing snapshot…");
                    self.start_snapshot(tx);
                } else {
                    self.status = format!("{}: {}", title, if ok { "done" } else { "failed (see Log)" });
                }
            }
            Msg::Live(opt) => {
                self.live_pending = false;
                if let Some(mut sample) = opt {
                    if let Some((pt, pi)) = self.live_prev_stat {
                        if sample.total > pt && sample.idle >= pi {
                            let dt = (sample.total - pt) as f64;
                            let di = (sample.idle - pi) as f64;
                            sample.cpu_pct = Some((100.0 * (1.0 - di / dt)).clamp(0.0, 100.0));
                        }
                    }
                    self.live_prev_stat = Some((sample.total, sample.idle));
                    let cpu = sample.cpu_pct.unwrap_or(0.0).round().clamp(0.0, 100.0) as u64;
                    let mem_mb = (sample.mem_avail_kb / 1024).max(0) as u64;
                    let load10 = (sample.load1 * 10.0).round().max(0.0) as u64;
                    let temp10 = (sample.temp_c * 10.0).round().max(0.0) as u64;
                    push_hist(&mut self.live_hist.cpu, cpu);
                    push_hist(&mut self.live_hist.mem, mem_mb);
                    push_hist(&mut self.live_hist.load, load10);
                    push_hist(&mut self.live_hist.temp, temp10);
                    self.live = Some(sample);
                }
            }
        }
    }

    fn clamp_selection(&mut self) {
        let (procs, apps, backups) = {
            let Some(s) = &self.snap else { return };
            let non_kernel = s
                .data
                .ps
                .iter()
                .filter(|r| !r.name.starts_with('[') && r.user != "root")
                .count();
            let apps = s.targets.iter().filter(|t| t.installed).count();
            (non_kernel, apps, s.backups.len())
        };
        self.proc_sel = self.proc_sel.min(procs.saturating_sub(1));
        self.apps_sel = self.apps_sel.min(apps.saturating_sub(1));
        self.backup_sel = self.backup_sel.min(backups.saturating_sub(1));
        self.set_sel = self.set_sel.min(SETTING_ROW_COUNT - 1);
    }

    // ── processes ─────────────────────────────────────────────────────────
    pub fn proc_rows(&self) -> Vec<ProcRow> {
        let Some(s) = &self.snap else { return vec![] };
        let d = &s.data;
        let cpu: std::collections::HashMap<i64, f64> =
            d.cpuinfo.procs.iter().map(|c| (c.pid, c.pct)).collect();
        let lru: std::collections::HashMap<i64, String> =
            d.lru.iter().map(|r| (r.pid, r.state.clone())).collect();
        let mut rows: Vec<ProcRow> = d
            .ps
            .iter()
            .filter(|r| !r.name.starts_with('[') && r.user != "root")
            .map(|r| ProcRow {
                pid: r.pid,
                rss_kb: r.rss,
                cpu: cpu.get(&r.pid).copied(),
                user: r.user.clone(),
                state: lru.get(&r.pid).cloned().unwrap_or_else(|| r.stat.clone()),
                name: r.name.clone(),
            })
            .collect();
        match self.proc_sort {
            ProcSort::Rss => rows.sort_by(|a, b| b.rss_kb.cmp(&a.rss_kb)),
            ProcSort::Cpu => rows.sort_by(|a, b| {
                b.cpu
                    .unwrap_or(0.0)
                    .partial_cmp(&a.cpu.unwrap_or(0.0))
                    .unwrap_or(std::cmp::Ordering::Equal)
                    .then(b.rss_kb.cmp(&a.rss_kb))
            }),
            ProcSort::Name => rows.sort_by(|a, b| a.name.cmp(&b.name)),
        }
        rows
    }

    // ── apps ──────────────────────────────────────────────────────────────
    pub fn filtered_targets(&self) -> Vec<&Target> {
        let Some(s) = &self.snap else { return vec![] };
        s.targets
            .iter()
            .filter(|t| t.installed)
            .filter(|t| match self.apps_filter {
                AppsFilter::All => true,
                AppsFilter::Enabled => t.enabled,
                AppsFilter::Running => t.running_kb > 0,
                AppsFilter::Disabled => !t.enabled,
            })
            .collect()
    }

    pub fn planned_action(&self, t: &Target) -> Option<&'static str> {
        planned_action_for(t, self.profile)
    }

    // ── optimize ──────────────────────────────────────────────────────────
    pub fn optimize_plan(&self) -> OptPlan {
        let mut plan = OptPlan::default();
        let Some(s) = &self.snap else { return plan };
        let d = &s.data;

        let cur = |k: &str, default: &str| d.settings.get(k).cloned().flatten().unwrap_or_else(|| default.into());
        for (key, label_idx) in [("window_animation_scale", 1usize), ("transition_animation_scale", 1), ("animator_duration_scale", 1)] {
            let v = cur(key, "1.0");
            let is_fast = v.parse::<f64>().map(|x| (0.0..=0.5).contains(&x)).unwrap_or(false);
            if !is_fast {
                let name = SETTING_ROWS.iter().find(|r| r.0 == key).map(|r| r.1).unwrap_or(key);
                let _ = label_idx;
                plan.settings.push(format!("{name}: {v} → 0.5"));
            }
        }
        for (key, name) in [("wifi_scan_always_enabled", "Always-on Wi-Fi scanning"), ("ble_scan_always_enabled", "Always-on Bluetooth scanning")] {
            let v = cur(key, "unset");
            if v != "0" {
                plan.settings.push(format!("{name}: {v} → 0"));
            }
        }
        for t in &s.targets {
            if !t.installed || !t.enabled {
                continue;
            }
            match self.planned_action(t) {
                Some("disable") => plan.disables.push((t.pkg.clone(), t.label.clone(), t.tier.clone())),
                Some("restrict") => {
                    if t.op != "ignore" && t.op != "deny" {
                        plan.restricts.push((t.pkg.clone(), t.label.clone()));
                    }
                    if t.running_kb > 0 {
                        plan.stops.push(t.pkg.clone());
                    }
                }
                _ => {}
            }
        }
        let free_pct = if d.disk.data_total_kb > 0 {
            100.0 * d.disk.data_free_kb as f64 / d.disk.data_total_kb as f64
        } else {
            0.0
        };
        if d.disk.app_cache_size > 100 * 1024 * 1024 && free_pct < 60.0 {
            plan.trim = Some(format!(
                "Trim app caches ({} reported, {:.0}% free)",
                fmt_bytes(d.disk.app_cache_size as f64),
                free_pct
            ));
        }
        plan.killall = true;
        if self.dexopt != DexoptMode::Off {
            let pending = d
                .dexopt
                .pkg_status
                .values()
                .filter(|v| *v == "verify" || *v == "run-from-apk")
                .count();
            if pending > 0 {
                plan.dexopt = Some(format!(
                    "AOT-compile {} packages with '{}' (one-time, slow)",
                    pending,
                    self.dexopt.label().to_lowercase()
                ));
            } else {
                plan.dexopt = Some("AOT-compile: all packages already compiled".into());
            }
        }
        plan
    }

    // ── actions ───────────────────────────────────────────────────────────
    pub fn start_action(&mut self, action: Action, tx: &Sender<Msg>) {
        if self.busy.is_some() {
            self.status = format!("Busy: {} — wait for it to finish.", self.busy.clone().unwrap_or_default());
            return;
        }
        let serial = self.serial();
        match action {
            Action::RunOptimize { profile, dexopt, dry } => {
                let mut args: Vec<String> = vec!["optimize".into(), "--profile".into(), profile.as_str().into()];
                if dry {
                    args.push("--dry-run".into());
                } else {
                    args.push("--yes".into());
                }
                match dexopt {
                    DexoptMode::Off => {}
                    DexoptMode::SpeedProfile => args.push("--dexopt".into()),
                    DexoptMode::Speed => {
                        args.push("--dexopt".into());
                        args.push("--dexopt-mode".into());
                        args.push("speed".into());
                    }
                }
                let title = format!("Optimize: {} {}", profile.as_str(), if dry { "(dry run)" } else { "" }).trim().to_string();
                self.busy = Some(title.clone());
                self.status = format!("{title} running — see Activity Log");
                self.tab = Tab::Log;
                self.log_back = 0;
                self.log_line(format!("▶ $ ./phone {}", args.join(" ")));
                backend::spawn_phone(self.root.clone(), args, serial, tx.clone(), title, !dry, false);
            }
            Action::Restore { name, path } => {
                let args = vec!["restore".to_string(), path, "--yes".into()];
                let title = format!("Restore {name}");
                self.busy = Some(title.clone());
                self.status = format!("{title} running — see Activity Log");
                self.tab = Tab::Log;
                self.log_back = 0;
                self.log_line(format!("▶ $ ./phone {}", args.join(" ")));
                backend::spawn_phone(self.root.clone(), args, serial, tx.clone(), title, true, false);
            }
            Action::Shell { cmd, label } => {
                let Some(s) = &self.snap else {
                    self.status = "No snapshot yet — press r to connect.".into();
                    return;
                };
                if s.adb.is_empty() || s.serial.is_empty() {
                    self.status = "No ADB backend info — press r.".into();
                    return;
                }
                let (adb, serial) = (s.adb.clone(), s.serial.clone());
                self.busy = Some(label.clone());
                self.status = format!("{label} running…");
                self.tab = Tab::Log;
                self.log_back = 0;
                self.log_line(format!("▶ $ adb -s {serial} shell {cmd}"));
                backend::spawn_adb_shell(adb, serial, cmd, tx.clone(), label, true, false);
            }
            Action::Reboot => {
                let Some(s) = &self.snap else { return };
                if s.adb.is_empty() || s.serial.is_empty() {
                    return;
                }
                let (adb, serial) = (s.adb.clone(), s.serial.clone());
                let title = "Reboot phone".to_string();
                self.busy = Some(title.clone());
                self.tab = Tab::Log;
                self.log_back = 0;
                self.log_line("▶ adb reboot".to_string());
                backend::spawn_adb_shell(adb, serial, "reboot".into(), tx.clone(), title, false, true);
            }
        }
    }

    // ── live monitor ──────────────────────────────────────────────────────
    pub fn maybe_live(&mut self, tx: &Sender<Msg>) {
        if self.tab != Tab::Live || self.live_pending || self.busy.is_some() {
            return;
        }
        if self.live_last.elapsed() < Duration::from_millis(1400) {
            return;
        }
        let Some(s) = &self.snap else { return };
        if s.adb.is_empty() || s.serial.is_empty() {
            return;
        }
        self.live_pending = true;
        self.live_last = Instant::now();
        backend::spawn_live(s.adb.clone(), s.serial.clone(), tx.clone());
    }

    // ── actions for apps / settings / optimize ────────────────────────────
    fn open_app_menu(&mut self) {
        let Some(s) = &self.snap else { return };
        let Some(t) = self.filtered_targets().get(self.apps_sel).copied().cloned() else {
            return;
        };
        let _ = s;
        let pkg = t.pkg.clone();
        let mut items: Vec<(String, Action)> = vec![];
        if t.enabled {
            items.push((
                "Disable for user 0  (pm disable-user)".into(),
                Action::Shell {
                    cmd: format!("pm disable-user --user 0 {pkg}"),
                    label: format!("Disable {pkg}"),
                },
            ));
            if t.op != "ignore" && t.op != "deny" {
                items.push((
                    "Restrict background  (appops RUN_ANY_IN_BACKGROUND ignore)".into(),
                    Action::Shell {
                        cmd: format!(
                            "cmd appops set {pkg} RUN_ANY_IN_BACKGROUND ignore; cmd appops set {pkg} RUN_IN_BACKGROUND ignore"
                        ),
                        label: format!("Restrict background: {pkg}"),
                    },
                ));
            }
            items.push((
                "Force-stop running process  (am force-stop)".into(),
                Action::Shell {
                    cmd: format!("am force-stop {pkg}"),
                    label: format!("Force-stop {pkg}"),
                },
            ));
        } else {
            items.push((
                "Enable for user 0  (pm enable)".into(),
                Action::Shell {
                    cmd: format!("pm enable --user 0 {pkg}"),
                    label: format!("Enable {pkg}"),
                },
            ));
        }
        if t.op == "ignore" || t.op == "deny" {
            items.push((
                "Clear background restriction  (appops default)".into(),
                Action::Shell {
                    cmd: format!(
                        "cmd appops set {pkg} RUN_ANY_IN_BACKGROUND default; cmd appops set {pkg} RUN_IN_BACKGROUND default"
                    ),
                    label: format!("Clear background restriction: {pkg}"),
                },
            ));
        }
        self.popup = Some(Popup::AppMenu {
            title: format!("{}  ·  {}", pkg, t.label),
            pkg,
            sel: 0,
            items,
        });
    }

    fn apply_pending_settings(&mut self, tx: &Sender<Msg>) {
        if self.edits.is_empty() {
            self.status = "No pending setting edits — use ←/→ on a setting row.".into();
            return;
        }
        let mut cmd = String::new();
        for (k, v) in &self.edits {
            cmd.push_str(&format!("settings put global {k} {v}; "));
        }
        cmd.push_str("echo settings-applied");
        let n = self.edits.len();
        self.edits.clear();
        let label = format!("Apply {n} setting(s)");
        self.start_action(Action::Shell { cmd, label }, tx);
    }

    fn reset_edits_to_defaults(&mut self) {
        self.edits.clear();
        for (key, _name, _opts, rec) in SETTING_ROWS {
            let cur = self.setting(key).unwrap_or_else(|| "unset".into());
            if cur != rec {
                self.edits.insert(key.to_string(), rec.to_string());
            }
        }
        if self.edits.is_empty() {
            self.status = "Settings already match the recommended values.".into();
        } else {
            self.status = format!("{} recommended edit(s) staged — press a or Enter on row 6 to apply.", self.edits.len());
        }
    }

    // ── key handling ──────────────────────────────────────────────────────
    pub fn handle_key(&mut self, key: KeyEvent, tx: &Sender<Msg>) {
        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
            self.quit = true;
            return;
        }
        if self.popup.is_some() {
            self.handle_popup_key(key, tx);
            return;
        }
        match key.code {
            KeyCode::Char('q') => {
                if self.busy.is_some() {
                    self.status = "A job is running — wait for it to finish (Ctrl+C force-quits).".into();
                } else {
                    self.quit = true;
                }
                return;
            }
            KeyCode::Char('?') => {
                self.popup = Some(Popup::Help);
                return;
            }
            KeyCode::Tab => {
                self.tab = self.tab.next();
                return;
            }
            KeyCode::BackTab => {
                self.tab = self.tab.prev();
                return;
            }
            KeyCode::Char(c) if c.is_ascii_digit() => {
                let idx = if c == '0' { 9 } else { (c as u8 - b'1') as usize };
                self.tab = Tab::from_index(idx);
                return;
            }
            KeyCode::Char('r') => {
                if self.busy.is_some() {
                    self.status = "Job running — snapshot refreshes automatically when it ends.".into();
                } else {
                    self.status = "Collecting fresh snapshot…".into();
                    self.log_line("── manual refresh requested ──");
                    self.start_snapshot(tx);
                }
                return;
            }
            KeyCode::Char('R') => {
                self.start_snapshot(tx);
                return;
            }
            _ => {}
        }

        match self.tab {
            Tab::Dashboard => match key.code {
                KeyCode::Down | KeyCode::Char('j') => self.dash_scroll = self.dash_scroll.saturating_add(1),
                KeyCode::Up | KeyCode::Char('k') => self.dash_scroll = self.dash_scroll.saturating_sub(1),
                KeyCode::PageDown | KeyCode::Char(' ') => self.dash_scroll = self.dash_scroll.saturating_add(10),
                KeyCode::PageUp => self.dash_scroll = self.dash_scroll.saturating_sub(10),
                KeyCode::Char('g') | KeyCode::Home => self.dash_scroll = 0,
                KeyCode::Char('G') | KeyCode::End => self.dash_scroll = 999,
                _ => {}
            },
            Tab::Processes => {
                let n = self.proc_rows().len();
                match key.code {
                    KeyCode::Down | KeyCode::Char('j') => {
                        if n > 0 { self.proc_sel = (self.proc_sel + 1).min(n - 1); }
                    }
                    KeyCode::Up | KeyCode::Char('k') => self.proc_sel = self.proc_sel.saturating_sub(1),
                    KeyCode::PageDown => { if n > 0 { self.proc_sel = (self.proc_sel + 15).min(n - 1); } }
                    KeyCode::PageUp => self.proc_sel = self.proc_sel.saturating_sub(15),
                    KeyCode::Char('g') | KeyCode::Home => self.proc_sel = 0,
                    KeyCode::Char('G') | KeyCode::End => self.proc_sel = n.saturating_sub(1),
                    KeyCode::Char('s') => {
                        self.proc_sort = self.proc_sort.next();
                        self.proc_sel = 0;
                        self.status = format!("Processes sorted by {}", self.proc_sort.label());
                    }
                    KeyCode::Char('c') => {
                        self.popup = Some(Popup::Confirm {
                            title: "Kill cached background processes".into(),
                            body: "Run `am kill-all`? Only cached/background processes are killed; background services and the foreground app stay.".into(),
                            action: Action::Shell { cmd: "am kill-all".into(), label: "Kill cached processes (am kill-all)".into() },
                        });
                    }
                    _ => {}
                }
            }
            Tab::Apps => {
                let n = self.filtered_targets().len();
                match key.code {
                    KeyCode::Down | KeyCode::Char('j') => {
                        if n > 0 { self.apps_sel = (self.apps_sel + 1).min(n - 1); }
                    }
                    KeyCode::Up | KeyCode::Char('k') => self.apps_sel = self.apps_sel.saturating_sub(1),
                    KeyCode::PageDown => { if n > 0 { self.apps_sel = (self.apps_sel + 15).min(n - 1); } }
                    KeyCode::PageUp => self.apps_sel = self.apps_sel.saturating_sub(15),
                    KeyCode::Char('g') | KeyCode::Home => self.apps_sel = 0,
                    KeyCode::Char('G') | KeyCode::End => self.apps_sel = n.saturating_sub(1),
                    KeyCode::Char('f') => {
                        self.apps_filter = self.apps_filter.next();
                        self.apps_sel = 0;
                        self.status = format!("Apps filter: {}", self.apps_filter.label());
                    }
                    KeyCode::Char('p') => {
                        self.profile = self.profile.next();
                        self.status = format!("Optimize profile: {}", self.profile.label());
                    }
                    KeyCode::Enter => self.open_app_menu(),
                    _ => {}
                }
            }
            Tab::Errors => match key.code {
                KeyCode::Down | KeyCode::Char('j') => self.errors_scroll = self.errors_scroll.saturating_add(1),
                KeyCode::Up | KeyCode::Char('k') => self.errors_scroll = self.errors_scroll.saturating_sub(1),
                KeyCode::PageDown | KeyCode::Char(' ') => self.errors_scroll = self.errors_scroll.saturating_add(15),
                KeyCode::PageUp => self.errors_scroll = self.errors_scroll.saturating_sub(15),
                KeyCode::Char('g') | KeyCode::Home => self.errors_scroll = 0,
                KeyCode::Char('G') | KeyCode::End => self.errors_scroll = 3000,
                _ => {}
            },
            Tab::Locks => match key.code {
                KeyCode::Down | KeyCode::Char('j') => self.locks_scroll = self.locks_scroll.saturating_add(1),
                KeyCode::Up | KeyCode::Char('k') => self.locks_scroll = self.locks_scroll.saturating_sub(1),
                KeyCode::PageDown | KeyCode::Char(' ') => self.locks_scroll = self.locks_scroll.saturating_add(15),
                KeyCode::PageUp => self.locks_scroll = self.locks_scroll.saturating_sub(15),
                KeyCode::Char('g') | KeyCode::Home => self.locks_scroll = 0,
                KeyCode::Char('G') | KeyCode::End => self.locks_scroll = 3000,
                _ => {}
            },
            Tab::Live => {
                if key.code == KeyCode::Char('c') {
                    self.live_hist = LiveHist::default();
                    self.live_prev_stat = None;
                    self.live = None;
                    self.status = "Live history cleared".into();
                }
            }
            Tab::Optimize => match key.code {
                KeyCode::Left | KeyCode::Char('h') | KeyCode::Char('p') => {
                    self.profile = self.profile.prev();
                    self.opt_scroll = 0;
                }
                KeyCode::Right | KeyCode::Char('l') => {
                    self.profile = self.profile.next();
                    self.opt_scroll = 0;
                }
                KeyCode::Char('d') => {
                    self.dexopt = self.dexopt.next();
                    self.opt_scroll = 0;
                }
                KeyCode::Down | KeyCode::Char('j') => self.opt_scroll = self.opt_scroll.saturating_add(1),
                KeyCode::Up | KeyCode::Char('k') => self.opt_scroll = self.opt_scroll.saturating_sub(1),
                KeyCode::PageDown => self.opt_scroll = self.opt_scroll.saturating_add(15),
                KeyCode::PageUp => self.opt_scroll = self.opt_scroll.saturating_sub(15),
                KeyCode::Char('g') => self.opt_scroll = 0,
                KeyCode::Char('v') | KeyCode::Char(' ') => {
                    if self.snap.is_none() {
                        self.status = "No snapshot yet — press r.".into();
                    } else {
                        self.start_action(Action::RunOptimize { profile: self.profile, dexopt: self.dexopt, dry: true }, tx);
                    }
                }
                KeyCode::Enter => {
                    if self.snap.is_none() {
                        self.status = "No snapshot yet — press r.".into();
                        return;
                    }
                    let plan = self.optimize_plan();
                    let mut body = format!("Profile: {}\n\n", self.profile.label());
                    body.push_str(&format!("• {} setting change(s)\n", plan.settings.len()));
                    body.push_str(&format!("• {} package(s) to disable\n", plan.disables.len()));
                    body.push_str(&format!("• {} package(s) background-restricted\n", plan.restricts.len()));
                    if !plan.stops.is_empty() {
                        body.push_str(&format!("• {} running restricted app(s) force-stopped\n", plan.stops.len()));
                    }
                    body.push_str(&format!("• Cache trim: {}\n", if plan.trim.is_some() { "yes" } else { "not needed" }));
                    body.push_str(&format!("• Kill cached processes: {}\n", if plan.killall { "yes" } else { "no" }));
                    if let Some(d) = &plan.dexopt {
                        body.push_str(&format!("• Dexopt: {d}\n"));
                    }
                    body.push_str("\nA backup is created first for package/setting changes; restore later from the Backups tab.");
                    self.popup = Some(Popup::Confirm {
                        title: format!("Apply {} profile?", self.profile.label()),
                        body,
                        action: Action::RunOptimize { profile: self.profile, dexopt: self.dexopt, dry: false },
                    });
                }
                _ => {}
            },
            Tab::Settings => match key.code {
                KeyCode::Down | KeyCode::Char('j') => {
                    self.set_sel = (self.set_sel + 1).min(SETTING_ROW_COUNT - 1);
                }
                KeyCode::Up | KeyCode::Char('k') => self.set_sel = self.set_sel.saturating_sub(1),
                KeyCode::Left | KeyCode::Right | KeyCode::Char(' ') | KeyCode::Enter if self.set_sel < SETTING_ROWS.len() => {
                    let (key, _name, opts, _rec) = SETTING_ROWS[self.set_sel];
                    let cur = self
                        .edits
                        .get(key)
                        .cloned()
                        .or_else(|| self.setting(key))
                        .unwrap_or_else(|| "1.0".into());
                    let pos = opts.iter().position(|o| *o == cur).unwrap_or(opts.len() - 1);
                    let delta: usize = if key.ends_with("animation_scale") || key.ends_with("duration_scale") {
                        match key {
                            _ => 1,
                        }
                    } else {
                        1
                    };
                    let _ = delta;
                    let next = opts[(pos + 1) % opts.len()];
                    let actual = self.setting(key).unwrap_or_else(|| "unset".into());
                    if next == actual {
                        self.edits.remove(key);
                    } else {
                        self.edits.insert(key.to_string(), next.to_string());
                    }
                    self.status = format!("{key}: {next} staged (use 'a' or row 6 to apply)");
                }
                KeyCode::Enter => match self.set_sel {
                    5 => self.apply_pending_settings(tx),
                    6 => self.reset_edits_to_defaults(),
                    7 => {
                        self.popup = Some(Popup::Confirm {
                            title: "Kill cached background processes".into(),
                            body: "Run `am kill-all`? Only cached/background processes are killed.".into(),
                            action: Action::Shell { cmd: "am kill-all".into(), label: "Kill cached processes (am kill-all)".into() },
                        });
                    }
                    8 => {
                        self.popup = Some(Popup::Confirm {
                            title: "Reboot phone?".into(),
                            body: "The phone will reboot and ADB will disconnect briefly.\nPress r to refresh once it is back.".into(),
                            action: Action::Reboot,
                        });
                    }
                    _ => {}
                },
                KeyCode::Char('a') => self.apply_pending_settings(tx),
                KeyCode::Char('d') => self.reset_edits_to_defaults(),
                _ => {}
            },
            Tab::Backups => {
                let n = self.snap.as_ref().map(|s| s.backups.len()).unwrap_or(0);
                match key.code {
                    KeyCode::Down | KeyCode::Char('j') => {
                        if n > 0 { self.backup_sel = (self.backup_sel + 1).min(n - 1); }
                    }
                    KeyCode::Up | KeyCode::Char('k') => self.backup_sel = self.backup_sel.saturating_sub(1),
                    KeyCode::Char('g') | KeyCode::Home => self.backup_sel = 0,
                    KeyCode::Char('G') | KeyCode::End => self.backup_sel = n.saturating_sub(1),
                    KeyCode::Enter => {
                        if let Some(s) = &self.snap {
                            if let Some(b) = s.backups.get(self.backup_sel) {
                                let body = format!(
                                    "Restore from backup {}?\n\nCreated: {}\nProfile: {}\nSettings to revert: {}\nPackages to revert: {}\n\nThis re-enables disabled packages and restores changed settings from this backup.",
                                    b.name, b.created, b.profile, b.n_settings, b.n_packages
                                );
                                self.popup = Some(Popup::Confirm {
                                    title: format!("Restore {}", b.name),
                                    body,
                                    action: Action::Restore { name: b.name.clone(), path: b.path.clone() },
                                });
                            }
                        }
                    }
                    _ => {}
                }
            }
            Tab::Log => match key.code {
                KeyCode::Up | KeyCode::Char('k') => self.log_back = self.log_back.saturating_add(1),
                KeyCode::Down | KeyCode::Char('j') => self.log_back = self.log_back.saturating_sub(1),
                KeyCode::PageUp => self.log_back = self.log_back.saturating_add(15),
                KeyCode::PageDown => self.log_back = self.log_back.saturating_sub(15),
                KeyCode::Char('g') | KeyCode::Home => self.log_back = 2000,
                KeyCode::Char('G') | KeyCode::Char('f') => self.log_back = 0,
                _ => {}
            },
        }
    }

    fn handle_popup_key(&mut self, key: KeyEvent, tx: &Sender<Msg>) {
        let popup = self.popup.clone().unwrap_or(Popup::Help);
        match popup {
            Popup::Help | Popup::Message { .. } => {
                if matches!(key.code, KeyCode::Esc | KeyCode::Enter | KeyCode::Char(' ') | KeyCode::Char('q') | KeyCode::Char('?')) {
                    self.popup = None;
                }
            }
            Popup::Confirm { action, .. } => match key.code {
                KeyCode::Char('y') | KeyCode::Char('Y') | KeyCode::Enter => {
                    self.popup = None;
                    self.start_action(action, tx);
                }
                KeyCode::Esc | KeyCode::Char('n') | KeyCode::Char('N') => {
                    self.popup = None;
                    self.status = "Cancelled".into();
                }
                _ => {}
            },
            Popup::AppMenu { pkg, title, sel, items } => match key.code {
                KeyCode::Up | KeyCode::Char('k') => {
                    self.popup = Some(Popup::AppMenu { pkg, title, sel: sel.saturating_sub(1), items });
                }
                KeyCode::Down | KeyCode::Char('j') => {
                    let next = (sel + 1).min(items.len().saturating_sub(1));
                    self.popup = Some(Popup::AppMenu { pkg, title, sel: next, items });
                }
                KeyCode::Enter => {
                    if let Some((label, action)) = items.get(sel).cloned() {
                        self.popup = None;
                        match action {
                            Action::Shell { cmd, label: alabel } => {
                                self.popup = Some(Popup::Confirm {
                                    title: "Confirm action".into(),
                                    body: format!("{label}\n\nPackage: {pkg}\nCommand: {cmd}\n\nRun it now?"),
                                    action: Action::Shell { cmd, label: alabel },
                                });
                            }
                            other => {
                                let _ = label;
                                self.start_action(other, tx);
                            }
                        }
                    } else {
                        self.popup = None;
                    }
                }
                KeyCode::Esc | KeyCode::Char('q') => self.popup = None,
                _ => {}
            },
        }
    }
}

pub fn planned_action_for_pub(t: &Target, profile: Profile) -> Option<&'static str> {
    planned_action_for(t, profile)
}

fn planned_action_for(t: &Target, profile: Profile) -> Option<&'static str> {
    let lvl = profile.level();
    if t.disable.map(|d| d <= lvl).unwrap_or(false) {
        Some("disable")
    } else if t.restrict.map(|r| r <= lvl).unwrap_or(false) {
        Some("restrict")
    } else {
        None
    }
}

fn push_hist(v: &mut Vec<u64>, x: u64) {
    v.push(x);
    if v.len() > 90 {
        let drop = v.len() - 80;
        v.drain(0..drop);
    }
}

pub fn now_hm() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let local = secs + local_utc_offset_secs();
    format!("{:02}:{:02}:{:02}", (local / 3600) % 24, (local / 60) % 60, local % 60)
}

fn local_utc_offset_secs() -> u64 {
    // Cheap local offset from `date +%z` would require a process; use the TZ env heuristic.
    // Only cosmetic for log timestamps in the status line.
    std::env::var("PHONE_TZ_OFFSET")
        .ok()
        .and_then(|v| v.parse::<i64>().ok())
        .map(|h| (h * 3600) as u64)
        .unwrap_or(0)
}

pub fn fmt_bytes(b: f64) -> String {
    let mut v = b.max(0.0);
    for unit in ["B", "KB", "MB", "GB", "TB"] {
        if v < 1024.0 || unit == "TB" {
            return if unit == "B" {
                format!("{v:.0} B")
            } else {
                format!("{v:.1} {unit}")
            };
        }
        v /= 1024.0;
    }
    String::new()
}

pub fn fmt_secs(sec: f64) -> String {
    if sec < 1.0 {
        return format!("{:.0}ms", sec * 1000.0);
    }
    if sec < 60.0 {
        return format!("{sec:.1}s");
    }
    if sec < 3600.0 {
        let m = (sec / 60.0) as i64;
        let s = (sec as i64) % 60;
        return format!("{m}m {s:02}s");
    }
    if sec < 86400.0 {
        let h = (sec / 3600.0) as i64;
        let m = ((sec as i64) % 3600) / 60;
        return format!("{h}h {m:02}m");
    }
    let d = (sec / 86400.0) as i64;
    let h = ((sec as i64) % 86400) / 3600;
    format!("{d}d {h}h")
}

// ───────────────────────────── main loop ─────────────────────────────
fn usage() {
    println!("phone-tui — ratatui front end for ./phone\n\nUSAGE:\n  ./phone-tui [--serial SERIAL]\n\nOPTIONS:\n  --serial <ID>   ADB serial (default: auto-detect)\n  -h, --help      show this help\n  -V, --version   show version\n\nKeys: ? for in-app help, q to quit. Run inside a real terminal.");
}

fn main() {
    let mut serial_arg: Option<String> = None;
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "-h" | "--help" => {
                usage();
                return;
            }
            "-V" | "--version" => {
                println!("phone-tui {}", env!("CARGO_PKG_VERSION"));
                return;
            }
            "--serial" => {
                serial_arg = args.next();
                if serial_arg.is_none() {
                    eprintln!("--serial requires a value");
                    std::process::exit(2);
                }
            }
            other => {
                eprintln!("unknown argument: {other}");
                usage();
                std::process::exit(2);
            }
        }
    }

    let root = backend::find_root();
    let mut app = App::new(root, serial_arg);
    let (tx, rx) = mpsc::channel::<Msg>();

    let mut terminal = ratatui::init();
    app.start_snapshot(&tx);

    let result = (|| -> std::io::Result<()> {
        let mut last_spin = Instant::now();
        loop {
            while let Ok(msg) = rx.try_recv() {
                app.handle_msg(msg, &tx);
            }
            if app.refreshing || app.busy.is_some() {
                if last_spin.elapsed() > Duration::from_millis(120) {
                    app.spinner = app.spinner.wrapping_add(1);
                    last_spin = Instant::now();
                }
            }
            app.maybe_live(&tx);
            terminal.draw(|f| ui::draw(f, &mut app))?;

            if event::poll(Duration::from_millis(60))? {
                if let Event::Key(key) = event::read()? {
                    if key.kind == KeyEventKind::Press {
                        app.handle_key(key, &tx);
                    }
                }
            }
            if app.quit {
                break;
            }
        }
        Ok(())
    })();

    ratatui::restore();
    if let Err(e) = result {
        eprintln!("phone-tui error: {e}");
        std::process::exit(1);
    }
}
