//! All device interaction happens on background threads; results arrive on a channel.
use crate::model::Snapshot;
use std::io::{BufRead, BufReader, Read};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::mpsc::Sender;
use std::thread;

#[derive(Debug, Clone)]
pub enum Msg {
    /// One line of a running job's stdout/stderr.
    Line(String),
    /// A background job ended.
    JobDone {
        title: String,
        ok: bool,
        refresh: bool,
        reboot: bool,
    },
    /// Result of `phone snapshot`.
    Snapshot(Result<Snapshot, String>),
    /// One live-monitor sample (None if the adb call failed).
    Live(Option<LiveSample>),
}

#[derive(Debug, Clone, Default)]
pub struct LiveSample {
    pub load1: f64,
    pub load5: f64,
    pub load15: f64,
    pub total: u64,
    pub idle: u64,
    pub mem_total_kb: i64,
    pub mem_avail_kb: i64,
    pub swap_total_kb: i64,
    pub swap_used_kb: i64,
    pub temp_c: f64,
    pub level: i64,
    pub status_text: String,
    pub current_ma: i64,
    pub charging: bool,
    pub top: Vec<(String, f64)>,
    pub crashes: i64,
    pub cpu_pct: Option<f64>,
}

fn read_stream<R: Read + Send + 'static>(r: R, tx: Sender<Msg>) -> thread::JoinHandle<()> {
    thread::spawn(move || {
        for line in BufReader::new(r).lines().map_while(Result::ok) {
            if tx.send(Msg::Line(line.replace('\r', ""))).is_err() {
                break;
            }
        }
    })
}

fn run_stream(
    mut cmd: Command,
    tx: Sender<Msg>,
    title: String,
    refresh: bool,
    reboot: bool,
) {
    cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    match cmd.spawn() {
        Ok(mut child) => {
            let h1 = child.stdout.take().map(|o| read_stream(o, tx.clone()));
            let h2 = child.stderr.take().map(|e| read_stream(e, tx.clone()));
            let status = child.wait();
            if let Some(h) = h1 {
                let _ = h.join();
            }
            if let Some(h) = h2 {
                let _ = h.join();
            }
            let ok = status.map(|s| s.success()).unwrap_or(false);
            let _ = tx.send(Msg::JobDone { title, ok, refresh, reboot });
        }
        Err(e) => {
            let _ = tx.send(Msg::Line(format!("✘ failed to start process: {e}")));
            let _ = tx.send(Msg::JobDone { title, ok: false, refresh, reboot });
        }
    }
}

/// Run `./phone <args>` and stream its output.
#[allow(clippy::too_many_arguments)]
pub fn spawn_phone(
    root: PathBuf,
    args: Vec<String>,
    serial: Option<String>,
    tx: Sender<Msg>,
    title: String,
    refresh: bool,
    reboot: bool,
) {
    thread::spawn(move || {
        let mut cmd = Command::new(root.join("phone"));
        cmd.current_dir(&root).args(&args);
        if let Some(s) = serial {
            cmd.env("ANDROID_SERIAL", s);
        }
        run_stream(cmd, tx, title, refresh, reboot);
    });
}

/// Run `adb -s <serial> shell <cmd>` and stream its output.
#[allow(clippy::too_many_arguments)]
pub fn spawn_adb_shell(
    adb: String,
    serial: String,
    shell_cmd: String,
    tx: Sender<Msg>,
    title: String,
    refresh: bool,
    reboot: bool,
) {
    thread::spawn(move || {
        let mut cmd = Command::new(adb);
        cmd.args(["-s", &serial, "shell", &shell_cmd]);
        run_stream(cmd, tx, title, refresh, reboot);
    });
}

/// Run `./phone snapshot` and parse the JSON.
pub fn spawn_snapshot(root: PathBuf, serial: Option<String>, tx: Sender<Msg>) {
    thread::spawn(move || {
        let mut cmd = Command::new(root.join("phone"));
        cmd.current_dir(&root).arg("snapshot");
        if let Some(s) = serial {
            cmd.env("ANDROID_SERIAL", s);
        }
        cmd.stdin(Stdio::null());
        match cmd.output() {
            Ok(out) if out.status.success() => {
                let txt = String::from_utf8_lossy(&out.stdout);
                match serde_json::from_str::<Snapshot>(&txt) {
                    Ok(s) => {
                        let _ = tx.send(Msg::Snapshot(Ok(s)));
                    }
                    Err(e) => {
                        let head: String = txt.chars().take(400).collect();
                        let _ = tx.send(Msg::Snapshot(Err(format!(
                            "Invalid snapshot JSON: {e}\n{head}"
                        ))));
                    }
                }
            }
            Ok(out) => {
                let err = String::from_utf8_lossy(&out.stderr);
                let stdout = String::from_utf8_lossy(&out.stdout);
                let msg = format!(
                    "{}{}",
                    err.trim(),
                    if stdout.trim().is_empty() {
                        String::new()
                    } else {
                        format!("\n{}", stdout.trim())
                    }
                );
                let _ = tx.send(Msg::Snapshot(Err(if msg.trim().is_empty() {
                    "snapshot failed".into()
                } else {
                    msg
                })));
            }
            Err(e) => {
                let _ = tx.send(Msg::Snapshot(Err(format!("Could not run ./phone: {e}"))));
            }
        }
    });
}

const LIVE_CMD: &str = "echo @@stat; grep '^cpu ' /proc/stat; \
echo @@load; cat /proc/loadavg; \
echo @@mem; cat /proc/meminfo; \
echo @@bat; dumpsys battery; \
echo @@cpu; dumpsys cpuinfo 2>/dev/null | head -40; \
echo @@crash; logcat -d -b crash -v brief 2>/dev/null | grep -c 'FATAL EXCEPTION' || true";

/// One live sample via adb (background thread).
pub fn spawn_live(adb: String, serial: String, tx: Sender<Msg>) {
    thread::spawn(move || {
        let out = Command::new(&adb)
            .args(["-s", &serial, "shell", LIVE_CMD])
            .stdin(Stdio::null())
            .output();
        let sample = match out {
            Ok(o) if o.status.success() => {
                parse_live(&String::from_utf8_lossy(&o.stdout).replace('\r', ""))
            }
            _ => None,
        };
        let _ = tx.send(Msg::Live(sample));
    });
}

fn parse_live(text: &str) -> Option<LiveSample> {
    let mut sections: std::collections::HashMap<&str, String> = std::collections::HashMap::new();
    let mut cur = "";
    for line in text.lines() {
        if let Some(name) = line.strip_prefix("@@") {
            cur = match name.trim() {
                "stat" => "stat",
                "load" => "load",
                "mem" => "mem",
                "bat" => "bat",
                "cpu" => "cpu",
                "crash" => "crash",
                _ => "",
            };
            continue;
        }
        if !cur.is_empty() {
            sections.entry(cur).or_default().push_str(line);
            sections.entry(cur).or_default().push('\n');
        }
    }
    let mut s = LiveSample::default();

    // /proc/stat
    if let Some(stat) = sections.get("stat") {
        let vals: Vec<u64> = stat
            .split_whitespace()
            .skip(1)
            .filter_map(|x| x.parse::<u64>().ok())
            .collect();
        if vals.len() >= 4 {
            s.total = vals.iter().sum();
            s.idle = vals[3] + vals.get(4).copied().unwrap_or(0);
        }
    }
    // loadavg
    if let Some(load) = sections.get("load") {
        let p: Vec<&str> = load.split_whitespace().collect();
        if p.len() >= 3 {
            s.load1 = p[0].parse().unwrap_or(0.0);
            s.load5 = p[1].parse().unwrap_or(0.0);
            s.load15 = p[2].parse().unwrap_or(0.0);
        }
    }
    // meminfo
    if let Some(mem) = sections.get("mem") {
        for line in mem.lines() {
            let Some((k, v)) = line.split_once(':') else { continue };
            let n: i64 = v
                .split_whitespace()
                .next()
                .and_then(|x| x.parse().ok())
                .unwrap_or(0);
            match k.trim() {
                "MemTotal" => s.mem_total_kb = n,
                "MemAvailable" => s.mem_avail_kb = n,
                "SwapTotal" => s.swap_total_kb = n,
                "SwapFree" => s.swap_used_kb = n, // temporarily store SwapFree
                _ => {}
            }
        }
        s.swap_used_kb = (s.swap_total_kb - s.swap_used_kb).max(0);
    }
    // battery
    if let Some(bat) = sections.get("bat") {
        let mut level = 0i64;
        let mut temp = 0.0f64;
        let mut status = 0i64;
        let mut cur_ma = 0i64;
        let mut ac = false;
        let mut usb = false;
        for line in bat.lines() {
            let Some((k, v)) = line.split_once(':') else { continue };
            let k = k.trim();
            let v = v.trim();
            match k {
                "level" => level = v.parse().unwrap_or(0),
                "temperature" => temp = v.parse::<f64>().unwrap_or(0.0) / 10.0,
                "status" => status = v.parse().unwrap_or(0),
                "current now" => cur_ma = v.parse::<i64>().unwrap_or(0) / 1000,
                "AC powered" => ac = v == "true",
                "USB powered" => usb = v == "true",
                _ => {}
            }
        }
        s.level = level;
        s.temp_c = temp;
        s.current_ma = cur_ma;
        s.charging = ac || usb;
        s.status_text = match status {
            2 => "charging",
            3 => "discharging",
            4 => "not charging",
            5 => "full",
            _ => "unknown",
        }
        .to_string();
    }
    // cpuinfo top
    if let Some(cpu) = sections.get("cpu") {
        for line in cpu.lines() {
            let l = line.trim_start();
            let Some(pct_end) = l.find('%') else { continue };
            let Ok(pct) = l[..pct_end].trim().parse::<f64>() else { continue };
            let rest = l[pct_end + 1..].trim_start();
            let Some((pid, name)) = rest.split_once('/') else { continue };
            if pid.is_empty() || !pid.chars().all(|c| c.is_ascii_digit()) {
                continue;
            }
            let name = name.split(':').next().unwrap_or(name).trim();
            if name == "adbd" {
                continue;
            }
            s.top.push((name.to_string(), pct));
            if s.top.len() >= 6 {
                break;
            }
        }
    }
    if let Some(c) = sections.get("crash") {
        s.crashes = c
            .lines()
            .rev()
            .find_map(|l| l.trim().parse::<i64>().ok())
            .unwrap_or(0);
    }
    if s.total == 0 || s.mem_total_kb == 0 {
        return None;
    }
    Some(s)
}

/// Find the toolkit root: $PHONE_ROOT, else walk up from the executable, else cwd.
pub fn find_root() -> PathBuf {
    if let Ok(r) = std::env::var("PHONE_ROOT") {
        let p = PathBuf::from(r);
        if p.join("phone").exists() {
            return p;
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        let mut dir = exe.parent().map(|p| p.to_path_buf());
        while let Some(d) = dir {
            if d.join("phone").exists() && d.join("phone").is_file() {
                return d;
            }
            dir = d.parent().map(|p| p.to_path_buf());
        }
    }
    std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
}
