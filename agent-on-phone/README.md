# phone — Android diagnostics, optimizer & ratatui TUI

A small, reversible toolkit for inspecting and speeding up Android phones over ADB. Built and
tested on a **Samsung Galaxy A11 (SM-A115F, Android 12, Snapdragon 450, 2 GB RAM, 32 GB storage,
not rooted)**.

Two front ends over one engine:

- **`./phone`** — zero-dependency Python 3 CLI for scripts and headless use.
- **`./phone-tui`** — Rust/ratatui full-screen TUI: dashboard, processes, apps/debloat, errors,
  locks, live graphs, optimizer, settings, backups and activity log.

`adb` (platform-tools) is bundled in `tools/platform-tools/` and found automatically.

---

## Quick start

```bash
./phone doctor        # full health check → prints report + saves reports/health-<ts>.md/.json
./phone snapshot      # one-shot machine-readable JSON of everything the TUI uses
./phone-tui           # full-screen terminal UI (prebuilt binary in tui/target/release/)
```

Requirements: USB debugging enabled and the phone authorised (unlock it if ADB reports
*unauthorized*). No root is needed — only normal `shell` permissions. `./phone` needs Python
3.10+ (stdlib only). The TUI binary is prebuilt; rebuilding needs Rust/cargo (`./phone-tui`
builds automatically if the binary is missing, or set `PHONE_TUI_REBUILD=1`).

`--serial <id>` is a global option placed **before** the subcommand, e.g.
`./phone --serial R9JNC05FY0J doctor`. With one device attached it is auto-detected.

---

## CLI (`./phone`)

| Command | What it does |
|---|---|
| `doctor` | Full health check: score/grade, findings with suggested fixes, memory/swap/ZRAM, CPU/load, storage, battery/thermal, packages/dexopt, top processes, locks, crashes/LMK kills. Saves Markdown + JSON reports to `reports/`. Boot-aware: within 3 min of boot, boot-storm observations are INFO instead of score penalties. |
| `errors` | Java crashes, native crashes, ANRs, crash/ANR exits (48 h), low-memory kill counts, events buffer, dropbox tags, filtered notable logcat E/F tags. |
| `processes [--limit N] [--save]` | RAM/CPU consumers joined with LRU state; `--save` writes the full `ps` table to `reports/`. |
| `locks [--limit N] [--save]` | Wakefulness/doze, wake locks since charge, top wakeup alarms, doze whitelist, uninterruptible (D-state) processes; `--save` writes JSON. |
| `watch [--interval S] [--duration S] [--top N]` | Live terminal monitor of load, RAM, swap, temperature, top CPU processes. |
| `bloat [--profile safe\|balanced\|aggressive]` | Lists curated bloatware targets with their state and planned action for a profile. |
| `snapshot` | Machine-readable JSON snapshot (score, findings, memory, CPU, processes, LRU, battery/thermal, storage, settings, packages, dexopt, locks/errors, targets, backups) used by the TUI. |
| `optimize [--profile safe\|balanced\|aggressive] [--dry-run] [--yes] [--dexopt] [--dexopt-mode speed-profile\|speed]` | Applies reversible tuning. Default profile is **balanced**. `--dry-run` prints the plan without changes; `--yes` skips confirmation (required when stdin is not a TTY). |
| `restore [backups/<dir>] [--yes]` | Restores a backup (default: newest in `backups/`) — undoes package disables, settings and restrictions recorded there. |

Exit code is 1 with a readable message when the phone is missing or unauthorised.

---

## TUI (`./phone-tui`)

```bash
./phone-tui                 # auto-detect the phone
./phone-tui --serial ID     # choose a device
```

Terminal size: at least **92×24** (150×46 looks best). Device work runs on background threads;
the header shows a spinner and every destructive action asks for confirmation (`y/Enter` vs
`n/Esc`). Applying an optimization writes a backup first.

### Sections (`Tab` / `Shift-Tab`, or `1`…`9`, `0`)

| Key | Section | Contents / actions |
|---|---|---|
| `1` | **Dashboard** | Health score, memory/swap/CPU/battery cards, findings + fix hints, device overview, storage, top RAM/CPU |
| `2` | **Processes** | Sortable RAM/CPU table joined with LRU state; `s` cycles sort; `c` kills cached processes (confirm) |
| `3` | **Apps / Bloat** | Curated targets with tier, current state, background-op, planned action for the selected profile; `f` filters, `p` cycles profile, `Enter` opens actions (Disable, Restrict background, Force-stop, Enable, Clear restriction) |
| `4` | **Errors** | Java/native crashes, ANRs, exits, LMK kills, events, dropbox tags, notable logcat tags |
| `5` | **Locks** | Wake/doze state, active wake locks, top holders/alarms, doze whitelist, D-state processes |
| `6` | **Live Monitor** | Sampled every ~1.4 s: sparklines for CPU %, free RAM, load, temperature; gauges, top CPU processes, crash count; `c` clears history |
| `7` | **Optimize** | Profile (Safe / Balanced / Aggressive), Dexopt mode (Off / Speed-profile / Speed), live plan; `Enter` applies after confirmation; `Space`/`v` runs a dry-run |
| `8` | **Settings** | Edit animation scales and always-on Wi-Fi/Bluetooth scanning; stage edits and apply (`a`/`Enter`); reset-to-recommended, kill cached, reboot (confirm) |
| `9` | **Backups** | Lists backups newest first with time/profile/counts; `Enter` restores after confirmation |
| `0` | **Activity Log** | Live output of every command/action; colour-coded; `↑↓` scroll, `G`/`f` follow tail |

Global keys: `Tab`/`Shift-Tab` switch section · `1…9, 0` jump · `r` refresh snapshot · `?`
help · `Esc` close popup · `q` quit when idle · `Ctrl-C` force quit.

The TUI parses `./phone snapshot` JSON into typed Rust structs (`tui/src/model.rs`). Actions
run `./phone optimize …`, `./phone restore …`, or direct `adb shell` commands via a background
runner (`tui/src/backend.rs`).

---

## What `optimize` changes

Everything is reversible. Before changing settings/packages the tool writes
`backups/<timestamp>/` containing `backup.json` and `restore.sh`.

**Settings (all profiles):** animation scales → `0.5×` only if currently at `1.0×` (a
deliberate `0.5×` or `0.0×` is left alone); `wifi_scan_always_enabled` and
`ble_scan_always_enabled` → `0` (if not already `0`).

**Disabled packages (`pm disable-user --user 0`):**

- **safe** — Facebook preinstalled junk (`com.facebook.appmanager`, `com.facebook.services`,
  `com.facebook.system`), Samsung telemetry/Device Care (`com.dti.samsung`,
  `com.samsung.android.dqagent`, `com.sec.android.sdhms`, `com.samsung.android.lool`,
  `com.samsung.android.sm.policy`), `com.amazon.appmanager`.
- **balanced** (adds) — Samsung updater/extras (`soagent`, `wssyncmldm`, `updatecenter`,
  `kidsinstaller`, `dressroom`, `watchmanagerstub`, `sdm.config`, `smartswitchassistant`),
  Android Auto (`com.google.android.projection.gearhead`), Google Restore
  (`com.google.android.apps.restore`).
- **aggressive** (adds) — Play Store, Google app/Assistant, Maps, YouTube, Meet/Duo,
  Location History, Device Health Services, feedback/partner setup, Galaxy Store, Samsung
  Weather, Beacon Manager, Samsung Account sync service/Cloud, Find My Mobile, Samsung Finder,
  Samsung Video, all Edge panels, Bixby settings, Modes & Routines, Digital Wellbeing, Smart
  View, Quick Share, Multi control, AllShare, Hiya caller ID, Knox agents, factory/test apps
  (`DataCreate`, `bluetoothtest`, `epdgtestapp`, `networkdiagnostic`) and Samsung Push Service.

`com.osp.app.signin` is intentionally **not** disabled: disabling it makes Settings → Samsung
Account crash with `ActivityNotFoundException`.

**Background-restricted (`appops set … RUN_ANY_IN_BACKGROUND ignore`):**

- safe: Play Store, Google app, Maps, YouTube
- balanced: + Samsung Internet
- aggressive: + Gmail

**Housekeeping:** force-stop restricted apps still running, `pm trim-caches` (when app cache
> 100 MB and free space < 60%), `am kill-all`, and cleanup of leftover disabled processes.
Optional `--dexopt` runs `cmd package compile` for `verify` / `run-from-apk` packages (10–25
minutes for a full batch on the A11).

### Firmware limits found on this Galaxy A11

- **RAM Plus cannot be turned off via ADB:** the UI only offers 2 GB or 4 GB
  (`ram_expand_size_list=2,4`), `ramplus` service is unreachable from shell, and
  `persist.sys.zram.*` is not writable by `adb shell`. The toolkit leaves the 2 GB minimum
  (`persist.sys.zram.ram_expand_size=2048`, 3 GB total swap).
- **Cached-app freezer setting is ignored** (`use_freezer=false` for every value).
- **`com.sec.android.sdhms`** is disabled but still runs as a system-UID persistent service
  (~15–30 MB) and refuses `am force-stop`.
- **Battery gauge is unreliable:** `batterystats` estimated 1,828 mAh (46%) right after one
  boot, then 3,929 / 4,010 mAh (98%) after charging. Treat it as an estimate only.

---

## Saved state on this phone

### Latest health report — `reports/health-20261220-123110.md` / `.json`

Snapshot `2026-12-20T12:31:10` · **90/100 GOOD** · SM-A115F · Android 12
(`SP1A.210812.016.A115FXXS6CWK2`, patch 2023-11-01) · not rooted.

| Area | Value |
|---|---|
| RAM | 1810 MB total, **858 MB available (47%)**, swap 467 / 3072 MB used, RAM Plus +2048 MB |
| Storage | 23.49 GB total, **11.26 GB free**, app cache ~780 MB |
| Battery | 100% full, 30.8 °C, health estimate 3929 / 4010 mAh (98%), thermal status 0 |
| CPU | load 3.75 / 3.48 / 3.50 on 8 cores · sampled busy **2.7%** · 139 app/system processes + 646 kernel threads · LRU 19 |
| Packages | 314 installed · 9 third-party · **71 disabled** |
| Dexopt | 202 speed-profile · 67 speed · 9 verify · 5 unknown |
| Top RAM | `system_server` 123 MB · Google Play services 101 MB · `systemui` 65 MB · launcher 57 MB · media 31 MB · Samsung keyboard 31 MB |
| Findings | 10 crash/ANR exits in 48 h (`sdhms` ×9, settings ×1) · 55 low-memory kills since boot (top: `com.google.android.gsf` ×9, Chrome ×6) · RAM Plus active · load avg 3.8 while CPU idle |
| Settings | animations 0.0× · Wi-Fi/BT always-scan off · `ram_expand_size=2048` · `low_power=0` |

### Before / after history

| | Before (Dec 19 evening) | After optimization (Dec 20) |
|---|---|---|
| Health score | 43/100 POOR | **90–91/100 GOOD** |
| Disabled packages | 8 | 71–74 (owner later uninstalled 9 third-party apps and removed more bloat) |
| App cache / free storage | 2.5 GB cache | trimmed ~3.2 GB + ~1.0 GB (free 10.3 → 11.26 GB) |
| LRU processes | 41–43 | 19–21 |
| Swap / LMK kills | 725 MB used, 396 kills / 6 h | ~467 MB, 10–55 kills since boot |
| AOT compiled | 5 of 293 packages | 269 compiled (202 speed-profile + 67 speed) |
| Animations / scans | 1.0×, always-scan on | 0.0× (owner choice), scans off |

### Backups (`backups/<timestamp>/`)

| Backup | Profile | Recorded changes |
|---|---|---|
| `20261220-123058` | balanced | 2 settings (`wifi_scan_always_enabled`, `ble_scan_always_enabled` → 0; 0 packages) |
| `20261220-002045` | aggressive | 2 packages (incl. reverted `com.osp.app.signin`) |
| `20261219-235813` | aggressive | 46 packages + scan settings |
| `20261219-234237` | balanced | 24 packages + 4 settings |
| `20261219-234012` | balanced | initial backup (same original state) |

Restore the newest with `./phone restore` or a specific one with
`./phone restore backups/20261220-123058` (add `--yes` for non-interactive use).

### Reports directory

Retained for reference: `health-20261220-123110.{md,json}` (latest full report),
`phone-snapshot-20261220-1232.json` (raw `./phone snapshot`),
`phone-summary-20261220-1232.json` (compact summary), `errors-20261220-002335.txt` (latest
error scan), and `optimize-<timestamp>.log` for each optimize run. Earlier intermediate
health/error reports were pruned during cleanup; backups were left untouched.

---

## Project layout

```
agent-on-phone/
├── phone                 Python 3 CLI engine (stdlib only; includes snapshot)
├── phone-tui             launcher for the Rust TUI (builds on first run if binary missing)
├── README.md
├── tui/
│   ├── Cargo.toml        ratatui 0.29 + crossterm + serde + serde_json
│   ├── src/main.rs       app state, key handling, profiles, actions, live sampler
│   ├── src/model.rs      typed snapshot structs
│   ├── src/backend.rs    background command runner + live sample parser
│   ├── src/ui.rs         every tab, table, card, gauge, sparkline, popup
│   └── target/release/phone-tui   prebuilt binary (run `cargo build --release` to rebuild)
├── tools/platform-tools/ bundled adb
├── reports/              latest health/error reports, snapshot, summary, optimize logs
└── backups/<timestamp>/  backup.json + restore.sh per optimization
```

## Requirements & troubleshooting

- Python 3.10+ for `./phone`; Rust/cargo only to rebuild the TUI (prebuilt binary included).
- Enable **Developer options → USB debugging**, connect by USB and accept the RSA prompt.
  Unlock the phone if `phone` reports *unauthorized*.
- Phone disconnected → CLI exits 1 with a message; TUI shows the error on the Dashboard and
  retries on `r`.
- `Ctrl-C` immediately quits the TUI; use `q` for a clean exit when idle.
- Shell globbing is not used by the CLI — pass backup paths relative to the toolkit, e.g.
  `./phone restore backups/20261220-123058`.
