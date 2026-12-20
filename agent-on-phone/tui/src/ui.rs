//! Ratatui rendering for every tab, popup and status element.
use crate::backend::LiveSample;
use crate::model::*;
use crate::{
    fmt_bytes, fmt_secs, App, AppsFilter, DexoptMode, Popup, Profile, Tab, SETTING_ACTION_ROWS,
    SETTING_ROWS,
};
use ratatui::layout::{Alignment, Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span, Text};
use ratatui::widgets::{
    Block, BorderType, Borders, Cell, Clear, Gauge, Paragraph, Row, Sparkline, Table, Wrap,
};
use ratatui::Frame;

const C_ACCENT: Color = Color::Rgb(86, 182, 194);
const C_DIM: Color = Color::Rgb(122, 134, 148);
const C_BORDER: Color = Color::Rgb(68, 92, 118);
const C_HL: Color = Color::Rgb(28, 52, 72);
const C_GOOD: Color = Color::Rgb(126, 205, 132);
const C_WARN: Color = Color::Rgb(235, 195, 95);
const C_BAD: Color = Color::Rgb(240, 110, 110);
const C_MAG: Color = Color::Rgb(198, 140, 225);

fn sev_color(sev: &str) -> Color {
    match sev {
        "CRIT" => C_BAD,
        "WARN" => C_WARN,
        "INFO" => C_ACCENT,
        "OK" => C_GOOD,
        _ => C_DIM,
    }
}

fn grade_color(grade: &str) -> Color {
    match grade {
        "GOOD" => C_GOOD,
        "FAIR" => C_ACCENT,
        "POOR" => C_WARN,
        "CRITICAL" => C_BAD,
        _ => C_DIM,
    }
}

fn tier_color(tier: &str) -> Color {
    match tier {
        "safe" => C_GOOD,
        "balanced" => C_ACCENT,
        "aggressive" => C_WARN,
        _ => C_DIM,
    }
}

fn dim_style() -> Style {
    Style::default().fg(C_DIM)
}

fn panel(title: &str) -> Block<'static> {
    Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(C_BORDER))
        .title(Line::from(format!(" {title} ")))
        .title_style(Style::default().fg(C_ACCENT).add_modifier(Modifier::BOLD))
}

fn trunc(s: &str, n: usize) -> String {
    let count = s.chars().count();
    if count <= n {
        return s.to_string();
    }
    if n == 0 {
        return String::new();
    }
    let mut out: String = s.chars().take(n.saturating_sub(1)).collect();
    out.push('…');
    out
}

fn wrap_text(s: &str, width: usize) -> Vec<String> {
    let width = width.max(8);
    let mut out: Vec<String> = vec![];
    let mut cur = String::new();
    for word in s.split_whitespace() {
        let wlen = word.chars().count();
        let clen = cur.chars().count();
        if !cur.is_empty() && clen + 1 + wlen > width {
            out.push(std::mem::take(&mut cur));
        }
        if wlen > width {
            if !cur.is_empty() {
                out.push(std::mem::take(&mut cur));
            }
            let mut rest: Vec<char> = word.chars().collect();
            while rest.len() > width {
                out.push(rest[..width].iter().collect());
                rest = rest[width..].to_vec();
            }
            if !rest.is_empty() {
                cur = rest.into_iter().collect();
            }
            continue;
        }
        if !cur.is_empty() {
            cur.push(' ');
        }
        cur.push_str(word);
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    if out.is_empty() {
        out.push(String::new());
    }
    out
}

fn wrap_paragraphs(text: &str, width: usize) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for para in text.split('\n') {
        if para.trim().is_empty() {
            out.push(String::new());
        } else {
            out.extend(wrap_text(para, width));
        }
    }
    if out.is_empty() {
        out.push(String::new());
    }
    out
}

fn bar(pct: f64, width: usize) -> String {
    let pct = pct.clamp(0.0, 100.0);
    let filled = ((pct / 100.0) * width as f64).round() as usize;
    let filled = filled.min(width);
    format!("{}{}", "█".repeat(filled), "░".repeat(width - filled))
}

fn est_lines(lines: &[Line], width: u16) -> usize {
    let w = (width.saturating_sub(2) as usize).max(10);
    lines
        .iter()
        .map(|l| {
            let len: usize = l.spans.iter().map(|s| s.content.chars().count()).sum();
            if len == 0 {
                1
            } else {
                len.div_ceil(w)
            }
        })
        .sum()
}

fn clamp_scroll(scroll: &mut u16, lines: &[Line], width: u16, height: u16) {
    let inner_h = height.saturating_sub(2) as usize;
    let max = est_lines(lines, width).saturating_sub(inner_h);
    let cur = *scroll as usize;
    *scroll = cur.min(max) as u16;
}

fn centered(area: Rect, w: u16, h: u16) -> Rect {
    let w = w.min(area.width);
    let h = h.min(area.height);
    Rect {
        x: area.x + (area.width - w) / 2,
        y: area.y + (area.height - h) / 2,
        width: w,
        height: h,
    }
}

const SPINNER: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];

// ───────────────────────────── top-level draw ─────────────────────────────
pub fn draw(f: &mut Frame, app: &mut App) {
    let area = f.area();
    if area.width < 92 || area.height < 24 {
        let msg = format!(
            "Terminal too small ({}×{}).\nPlease resize to at least 92×24 for phone-tui.\n\nPress q to quit.",
            area.width, area.height
        );
        f.render_widget(Paragraph::new(msg).alignment(Alignment::Center), area);
        return;
    }
    let rows = Layout::vertical([
        Constraint::Length(3),
        Constraint::Min(10),
        Constraint::Length(2),
    ])
    .split(area);

    draw_header(f, app, rows[0]);

    let body = Layout::horizontal([Constraint::Length(23), Constraint::Min(50)]).split(rows[1]);
    draw_sidebar(f, app, body[0]);

    let main = body[1];
    match app.tab {
        Tab::Dashboard => draw_dashboard(f, app, main),
        Tab::Processes => draw_processes(f, app, main),
        Tab::Apps => draw_apps(f, app, main),
        Tab::Errors => draw_errors(f, app, main),
        Tab::Locks => draw_locks(f, app, main),
        Tab::Live => draw_live(f, app, main),
        Tab::Optimize => draw_optimize(f, app, main),
        Tab::Settings => draw_settings(f, app, main),
        Tab::Backups => draw_backups(f, app, main),
        Tab::Log => draw_log(f, app, main),
    }

    draw_footer(f, app, rows[2]);

    if app.popup.is_some() {
        draw_popup(f, app, area);
    }
}

fn draw_header(f: &mut Frame, app: &App, area: Rect) {
    let mut lines: Vec<Line<'static>> = vec![];
    let mut l1: Vec<Span<'static>> = vec![Span::styled(
        " PHONE TUI ",
        Style::default()
            .fg(Color::Black)
            .bg(C_ACCENT)
            .add_modifier(Modifier::BOLD),
    )];
    if let Some(s) = &app.snap {
        l1.push(Span::raw("  "));
        l1.push(Span::styled(
            format!("{} ({})", s.data.model, s.data.device),
            Style::default().fg(Color::White).add_modifier(Modifier::BOLD),
        ));
        l1.push(Span::styled(
            format!(
                "  ·  Android {} · serial {} · root: {}",
                s.data.android,
                s.serial,
                if s.data.debuggable == "0" { "no" } else { "yes" }
            ),
            dim_style(),
        ));
    } else {
        l1.push(Span::styled("  connecting…", dim_style()));
    }
    lines.push(Line::from(l1));

    let mut l2: Vec<Span<'static>> = vec![];
    if let Some(s) = &app.snap {
        let d = &s.data;
        let gc = grade_color(&s.grade);
        l2.push(Span::raw(" "));
        l2.push(Span::styled(
            format!(" HEALTH {}/100 {} ", s.score, s.grade),
            Style::default().fg(Color::Black).bg(gc).add_modifier(Modifier::BOLD),
        ));
        let avail_mb = d.mem.avail as f64 / 1024.0;
        let swap_mb = d.mem.swap_used as f64 / 1024.0;
        l2.push(Span::styled(
            format!(
                "  CPU {:.0}% · load {:.2} · RAM {:.0} MB free ({:.0}%) · swap {:.0} MB · {:.1}°C · bat {}%",
                d.cpu_busy, d.loadavg.load1, avail_mb, d.mem.avail_pct, swap_mb, d.battery.temp_c, d.battery.level
            ),
            Style::default().fg(Color::Gray),
        ));
    }
    if let Some(title) = &app.busy {
        l2.push(Span::raw("  "));
        l2.push(Span::styled(
            format!("{} RUNNING: {}", SPINNER[app.spinner % SPINNER.len()], trunc(title, 30)),
            Style::default().fg(C_WARN).add_modifier(Modifier::BOLD),
        ));
    } else if app.refreshing {
        l2.push(Span::raw("  "));
        l2.push(Span::styled(
            format!("{} collecting snapshot…", SPINNER[app.spinner % SPINNER.len()]),
            Style::default().fg(C_ACCENT),
        ));
    }
    lines.push(Line::from(l2));

    let block = Block::default()
        .borders(Borders::BOTTOM)
        .border_style(Style::default().fg(C_BORDER));
    f.render_widget(Paragraph::new(Text::from(lines)).block(block), area);
}

fn draw_sidebar(f: &mut Frame, app: &App, area: Rect) {
    let mut lines: Vec<Line<'static>> = vec![];
    for (i, tab) in Tab::ALL.iter().enumerate() {
        let key = if i == 9 { "0".to_string() } else { format!("{}", i + 1) };
        let badge = match tab {
            Tab::Apps => app
                .snap
                .as_ref()
                .map(|s| format!(" {}", s.data.packages.disabled.len()))
                .unwrap_or_default(),
            Tab::Errors => app
                .snap
                .as_ref()
                .map(|s| format!(" {}", s.data.errors.fatal_groups.len() + s.data.errors.native_groups.len()))
                .unwrap_or_default(),
            Tab::Backups => app
                .snap
                .as_ref()
                .map(|s| format!(" {}", s.backups.len()))
                .unwrap_or_default(),
            Tab::Log => format!(" {}", app.log.len()),
            _ => String::new(),
        };
        let label = format!("{key} {} {}", trunc(tab.title().trim(), 14), badge);
        let padded = format!(" {label:<19}");
        if *tab == app.tab {
            lines.push(Line::from(Span::styled(
                padded,
                Style::default()
                    .fg(Color::Black)
                    .bg(C_ACCENT)
                    .add_modifier(Modifier::BOLD),
            )));
        } else {
            lines.push(Line::from(Span::styled(
                padded,
                Style::default().fg(Color::Gray),
            )));
        }
    }
    lines.push(Line::raw(""));
    lines.push(Line::from(Span::styled(
        format!(" {:<19}", "?  Help / key map"),
        dim_style(),
    )));
    let block = panel("Sections");
    f.render_widget(Paragraph::new(Text::from(lines)).block(block), area);
}

fn draw_footer(f: &mut Frame, app: &App, area: Rect) {
    let hints = match app.tab {
        Tab::Dashboard => "↑↓/jk scroll · PgUp/PgDn · r refresh · Tab switch · ? help · q quit",
        Tab::Processes => "↑↓ select · PgUp/PgDn · s sort · c kill cached · r refresh · ? help · q quit",
        Tab::Apps => "↑↓ select · Enter actions (disable/enable/restrict/stop) · f filter · p profile · r refresh · ? help",
        Tab::Errors => "↑↓/jk scroll · PgUp/PgDn · g/G top/bottom · r refresh · ? help · q quit",
        Tab::Locks => "↑↓/jk scroll · PgUp/PgDn · g/G top/bottom · r refresh · ? help · q quit",
        Tab::Live => "auto-sampling every ~1.4 s · c clear history · Tab switch · ? help · q quit",
        Tab::Optimize => "←/→ profile · d dexopt mode · Enter apply (confirm) · Space dry-run · ↑↓ scroll · ? help",
        Tab::Settings => "↑↓ row · ←/→ edit value · Enter action row · a apply pending · d recommended defaults · ? help",
        Tab::Backups => "↑↓ select backup · Enter restore (confirm) · r refresh · ? help · q quit",
        Tab::Log => "↑↓/jk scroll · PgUp/PgDn · g top · G/f follow tail · Tab switch · ? help · q quit",
    };
    let lines = vec![
        Line::from(Span::styled(format!(" {} ", trunc(&app.status, 150)), Style::default().fg(C_ACCENT))),
        Line::from(Span::styled(format!(" {hints}"), dim_style())),
    ];
    f.render_widget(Paragraph::new(Text::from(lines)), area);
}

// ───────────────────────────── dashboard ─────────────────────────────
fn draw_dashboard(f: &mut Frame, app: &mut App, area: Rect) {
    if app.snap.is_none() {
        draw_no_snapshot(f, app, area);
        return;
    }
    let rows = Layout::vertical([Constraint::Length(7), Constraint::Min(6)]).split(area);
    draw_cards(f, app, rows[0]);
    let cols = Layout::horizontal([Constraint::Percentage(58), Constraint::Percentage(42)]).split(rows[1]);

    // findings
    let findings = build_findings(app);
    clamp_scroll(&mut app.dash_scroll, &findings, cols[0].width, cols[0].height);
    let n = app.snap.as_ref().map(|s| s.findings.len()).unwrap_or(0);
    let p = Paragraph::new(Text::from(findings))
        .block(panel(&format!("Findings ({n}) — active issues and advice")))
        .wrap(Wrap { trim: false })
        .scroll((app.dash_scroll, 0));
    f.render_widget(p, cols[0]);

    // overview
    let lines = build_overview(app);
    let p = Paragraph::new(Text::from(lines))
        .block(panel("System overview"))
        .wrap(Wrap { trim: false });
    f.render_widget(p, cols[1]);
}

fn draw_no_snapshot(f: &mut Frame, app: &App, area: Rect) {
    let mut lines: Vec<Line<'static>> = vec![
        Line::from(Span::styled(
            "Collecting the first snapshot from the phone (usually 5–10 s)…",
            Style::default().fg(C_ACCENT).add_modifier(Modifier::BOLD),
        )),
        Line::raw(""),
        Line::from(Span::styled(
            "Make sure USB debugging is enabled and the phone is unlocked and authorised.",
            dim_style(),
        )),
        Line::raw(""),
        Line::from(Span::styled("Press r to retry. Press ? for help, q to quit.", dim_style())),
    ];
    if let Some(e) = &app.error {
        lines.push(Line::raw(""));
        lines.push(Line::from(Span::styled("Last error:", Style::default().fg(C_BAD).add_modifier(Modifier::BOLD))));
        for l in wrap_text(e, area.width.saturating_sub(8) as usize) {
            lines.push(Line::from(Span::styled(format!("  {l}"), Style::default().fg(C_BAD))));
        }
    }
    let p = Paragraph::new(Text::from(lines))
        .block(panel("Phone TUI — no snapshot yet"))
        .wrap(Wrap { trim: false });
    f.render_widget(p, area);
}

fn draw_cards(f: &mut Frame, app: &App, area: Rect) {
    let Some(s) = &app.snap else { return };
    let d = &s.data;
    let cols = Layout::horizontal([
        Constraint::Percentage(16),
        Constraint::Percentage(23),
        Constraint::Percentage(21),
        Constraint::Percentage(20),
        Constraint::Percentage(20),
    ])
    .split(area);

    // score card
    let gc = grade_color(&s.grade);
    let score_lines = vec![
        Line::from(vec![
            Span::styled(format!("  {} ", s.score), Style::default().fg(gc).add_modifier(Modifier::BOLD)),
            Span::styled("/100", dim_style()),
        ]),
        Line::from(Span::styled(
            format!("  {} ", s.grade),
            Style::default().fg(Color::Black).bg(gc).add_modifier(Modifier::BOLD),
        )),
        Line::raw(""),
        Line::from(Span::styled(format!("  {} finding(s)", s.findings.len()), dim_style())),
    ];
    f.render_widget(Paragraph::new(Text::from(score_lines)).block(panel("Health")), cols[0]);

    // memory card
    let avail_mb = d.mem.avail as f64 / 1024.0;
    let total_mb = d.mem.mem_total as f64 / 1024.0;
    let used_mb = (total_mb - avail_mb).max(0.0);
    let mem_pct = d.mem.avail_pct;
    let mem_color = if mem_pct < 12.0 { C_BAD } else if mem_pct < 22.0 { C_WARN } else { C_GOOD };
    let mem_lines = vec![
        Line::from(Span::styled(
            format!(" {avail_mb:.0} MB free ({mem_pct:.0}%)"),
            Style::default().fg(mem_color).add_modifier(Modifier::BOLD),
        )),
        Line::from(Span::styled(
            format!(" {}", bar(mem_pct, 22)),
            Style::default().fg(mem_color),
        )),
        Line::from(Span::styled(format!(" Used {used_mb:.0} / {total_mb:.0} MB · RAM Plus +{} MB", d.ram_expand_mb), dim_style())),
    ];
    f.render_widget(Paragraph::new(Text::from(mem_lines)).block(panel("Memory")), cols[1]);

    // swap card
    let swap_pct = d.mem.swap_pct;
    let swap_color = if swap_pct > 30.0 { C_BAD } else if swap_pct > 20.0 { C_WARN } else { C_GOOD };
    let zram_phys = d.zram.phys_kb / 1024.0;
    let swap_lines = vec![
        Line::from(Span::styled(
            format!(" {:.0} / {:.0} MB ({swap_pct:.0}%)", d.mem.swap_used as f64 / 1024.0, d.mem.swap_total as f64 / 1024.0),
            Style::default().fg(swap_color).add_modifier(Modifier::BOLD),
        )),
        Line::from(Span::styled(format!(" {}", bar(swap_pct, 20)), Style::default().fg(swap_color))),
        Line::from(Span::styled(format!(" ZRAM {:.0} → {zram_phys:.0} MB physical", d.zram.orig_kb / 1024.0), dim_style())),
    ];
    f.render_widget(Paragraph::new(Text::from(swap_lines)).block(panel("Swap / zram")), cols[2]);

    // cpu card
    let cpu_color = if d.cpu_busy > 60.0 { C_BAD } else if d.cpu_busy > 30.0 { C_WARN } else { C_GOOD };
    let cpu_lines = vec![
        Line::from(Span::styled(
            format!(" CPU {:.0}% busy", d.cpu_busy),
            Style::default().fg(cpu_color).add_modifier(Modifier::BOLD),
        )),
        Line::from(Span::styled(
            format!(" load {:.2} / {:.2} / {:.2}", d.loadavg.load1, d.loadavg.load5, d.loadavg.load15),
            Style::default().fg(Color::Gray),
        )),
        Line::from(Span::styled(
            format!(" {} cores · {} runnable / {} tasks", d.ncpu, d.loadavg.runnable, d.loadavg.tasks),
            dim_style(),
        )),
    ];
    f.render_widget(Paragraph::new(Text::from(cpu_lines)).block(panel("CPU / load")), cols[3]);

    // battery card
    let temp_color = if d.battery.temp_c >= 40.0 { C_BAD } else if d.battery.temp_c >= 37.0 { C_WARN } else { C_GOOD };
    let health_txt = match (&d.battery_health.pct, d.battery_health.estimated_mah) {
        (Some(p), Some(est)) => format!(" health {p:.0}% ({est:.0} mAh)"),
        _ => String::new(),
    };
    let bat_lines = vec![
        Line::from(vec![
            Span::styled(format!(" {}% ", d.battery.level), Style::default().fg(Color::White).add_modifier(Modifier::BOLD)),
            Span::styled(format!("{} ", d.battery.status_text), Style::default().fg(if d.battery.usb || d.battery.ac { C_GOOD } else { C_DIM })),
        ]),
        Line::from(Span::styled(format!(" {:.1}°C · {} mV · {} mA", d.battery.temp_c, d.battery.voltage_mv, d.battery.current_ma), Style::default().fg(temp_color))),
        Line::from(Span::styled(health_txt, if d.battery_health.pct.unwrap_or(100.0) < 65.0 { Style::default().fg(C_WARN) } else { dim_style() })),
    ];
    f.render_widget(Paragraph::new(Text::from(bat_lines)).block(panel("Battery / thermal")), cols[4]);
}

fn build_findings(app: &App) -> Vec<Line<'static>> {
    let Some(s) = &app.snap else { return vec![] };
    let mut out: Vec<Line<'static>> = vec![];
    if s.findings.is_empty() {
        out.push(Line::from(Span::styled(
            "  ✔ No active findings — the system looks healthy.",
            Style::default().fg(C_GOOD).add_modifier(Modifier::BOLD),
        )));
        out.push(Line::raw(""));
    }
    for f in &s.findings {
        let col = sev_color(&f.sev);
        out.push(Line::from(vec![
            Span::raw(" "),
            Span::styled(
                format!(" {} ", f.sev),
                Style::default().fg(Color::Black).bg(col).add_modifier(Modifier::BOLD),
            ),
            Span::raw(" "),
            Span::styled(
                f.title.clone(),
                Style::default().fg(Color::White).add_modifier(Modifier::BOLD),
            ),
        ]));
        if !f.detail.is_empty() {
            for l in wrap_text(&f.detail, 84) {
                out.push(Line::from(Span::styled(format!("         {l}"), dim_style())));
            }
        }
        if !f.fix.is_empty() {
            out.push(Line::from(vec![
                Span::raw("         "),
                Span::styled("fix: ", Style::default().fg(C_ACCENT).add_modifier(Modifier::BOLD)),
                Span::styled(f.fix.clone(), Style::default().fg(C_ACCENT)),
            ]));
        }
        out.push(Line::raw(""));
    }
    out
}

fn build_overview(app: &App) -> Vec<Line<'static>> {
    let Some(s) = &app.snap else { return vec![] };
    let d = &s.data;
    let mut out: Vec<Line<'static>> = vec![];
    let hdr = |t: &str| Line::from(Span::styled(t.to_string(), Style::default().fg(C_ACCENT).add_modifier(Modifier::BOLD)));

    out.push(hdr(" Device"));
    out.push(Line::from(format!("  {} {} · Android {} (SDK {})", d.model, d.device, d.android, d.sdk)));
    out.push(Line::from(Span::styled(format!("  build {} · patch {}", d.build, d.patch), dim_style())));
    out.push(Line::from(Span::styled(
        format!("  uptime {:.0} min · {} cores · zram {:.0} MB physical", d.uptime / 60.0, d.ncpu, d.zram.phys_kb / 1024.0),
        dim_style(),
    )));
    out.push(Line::raw(""));

    out.push(hdr(" Storage"));
    let free_gb = d.disk.data_free_kb as f64 / (1024.0 * 1024.0);
    let total_gb = d.disk.data_total_kb as f64 / (1024.0 * 1024.0);
    let free_pct = if total_gb > 0.0 { 100.0 * free_gb / total_gb } else { 0.0 };
    let sc = if free_pct < 12.0 { C_BAD } else if free_pct < 20.0 { C_WARN } else { C_GOOD };
    out.push(Line::from(vec![
        Span::styled(format!("  /data {free_gb:.1} GB free / {total_gb:.1} GB ({free_pct:.0}%) "), Style::default().fg(sc)),
        Span::styled(bar(free_pct, 10), Style::default().fg(sc)),
    ]));
    out.push(Line::from(Span::styled(
        format!(
            "  apps {} · app data {} · cache {} · system {}",
            fmt_bytes(d.disk.app_size as f64),
            fmt_bytes(d.disk.app_data_size as f64),
            fmt_bytes(d.disk.app_cache_size as f64),
            fmt_bytes(d.disk.system_size as f64)
        ),
        dim_style(),
    )));
    if let Some((kb, path)) = d.sdcard.first() {
        out.push(Line::from(Span::styled(
            format!("  /sdcard biggest: {} ({})", path.rsplit('/').next().unwrap_or(path), fmt_bytes(*kb as f64 * 1024.0)),
            dim_style(),
        )));
    }
    out.push(Line::raw(""));

    out.push(hdr(" Top memory consumers (RSS)"));
    let mut procs: Vec<&PsRow> = d
        .ps
        .iter()
        .filter(|r| !r.name.starts_with('[') && r.user != "root")
        .collect();
    procs.sort_by(|a, b| b.rss.cmp(&a.rss));
    for r in procs.iter().take(6) {
        out.push(Line::from(format!(
            "  {:>5.0} MB  {}",
            r.rss as f64 / 1024.0,
            trunc(&r.name, 44)
        )));
    }
    out.push(Line::raw(""));

    out.push(hdr(" Top CPU consumers"));
    let mut cpus: Vec<&CpuProc> = d.cpuinfo.procs.iter().filter(|c| c.name != "adbd").collect();
    cpus.sort_by(|a, b| b.pct.partial_cmp(&a.pct).unwrap_or(std::cmp::Ordering::Equal));
    for c in cpus.iter().take(5) {
        out.push(Line::from(format!("  {:>5.1}%  {}", c.pct, trunc(&c.name, 44))));
    }
    out.push(Line::raw(""));

    out.push(hdr(" Quick status"));
    let fatal = d.errors.fatal_groups.len();
    let native = d.errors.native_groups.len();
    let dex_pending = d.dexopt.pkg_status.values().filter(|v| *v == "verify" || *v == "run-from-apk").count();
    out.push(Line::from(format!(
        "  crashes: {} java · {} native · {} processes · {} cached (LRU)",
        fatal, native, procs.len(), d.lru.len()
    )));
    out.push(Line::from(format!(
        "  dexopt pending: {} package(s) · disabled: {} of {} installed",
        dex_pending,
        d.packages.disabled.len(),
        d.packages.all.len()
    )));
    out.push(Line::from(Span::styled(
        format!("  battery health {:.0}% · RAM Plus +{} MB (firmware min on this model)", d.battery_health.pct.unwrap_or(0.0), d.ram_expand_mb),
        dim_style(),
    )));
    out
}

// ───────────────────────────── processes ─────────────────────────────
fn draw_processes(f: &mut Frame, app: &mut App, area: Rect) {
    if app.snap.is_none() {
        draw_no_snapshot(f, app, area);
        return;
    }
    let rows_all = app.proc_rows();
    let total = rows_all.len();
    if app.proc_sel >= total {
        app.proc_sel = total.saturating_sub(1);
    }
    let s = app.snap.as_ref().unwrap();
    let d = &s.data;
    let chunks = Layout::vertical([Constraint::Length(1), Constraint::Min(5)]).split(area);
    let summary = Line::from(vec![
        Span::styled(
            format!("  {} app/system processes · {} in LRU · sorted by {} ", total, d.lru.len(), app.proc_sort.label()),
            Style::default().fg(C_ACCENT),
        ),
        Span::styled(
            format!("· mem free {:.0} MB ({:.0}%) · swap {:.0} MB", d.mem.avail as f64 / 1024.0, d.mem.avail_pct, d.mem.swap_used as f64 / 1024.0),
            dim_style(),
        ),
    ]);
    f.render_widget(Paragraph::new(summary), chunks[0]);

    let t = chunks[1];
    let visible = t.height.saturating_sub(3) as usize;
    let start = if visible == 0 || total == 0 {
        0
    } else if app.proc_sel >= visible {
        app.proc_sel + 1 - visible
    } else {
        0
    };
    let end = (start + visible).min(total);
    let mut rows: Vec<Row<'static>> = vec![];
    for (i, r) in rows_all.iter().enumerate().skip(start).take(end.saturating_sub(start)) {
        let selected = i == app.proc_sel;
        let rss_mb = r.rss_kb as f64 / 1024.0;
        let rss_col = if rss_mb >= 100.0 { C_BAD } else if rss_mb >= 60.0 { C_WARN } else { Color::Gray };
        let cpu_col = match r.cpu {
            Some(c) if c >= 10.0 => C_BAD,
            Some(c) if c >= 3.0 => C_WARN,
            _ => Color::Gray,
        };
        let cpu_txt = r.cpu.map(|c| format!("{c:.1}%")).unwrap_or_else(|| "-".into());
        let cells = vec![
            Cell::from(Span::styled(format!("{:>6}", r.pid), dim_style())),
            Cell::from(Span::styled(format!("{rss_mb:>6.1}"), Style::default().fg(rss_col))),
            Cell::from(Span::styled(format!("{cpu_txt:>6}"), Style::default().fg(cpu_col))),
            Cell::from(Span::styled(format!("{:<9}", trunc(&r.user, 9)), dim_style())),
            Cell::from(Span::styled(format!("{:<7}", trunc(&r.state, 7)), Style::default().fg(C_MAG))),
            Cell::from(trunc(&r.name, 56)),
        ];
        let row = Row::new(cells);
        rows.push(if selected {
            row.style(Style::default().bg(C_HL).fg(Color::White).add_modifier(Modifier::BOLD))
        } else {
            row
        });
    }
    let widths = [
        Constraint::Length(6),
        Constraint::Length(6),
        Constraint::Length(6),
        Constraint::Length(9),
        Constraint::Length(7),
        Constraint::Min(20),
    ];
    let title = format!(
        "Processes — rows {}–{} of {}",
        if total == 0 { 0 } else { start + 1 },
        end,
        total
    );
    let table = Table::new(rows, widths)
        .header(Row::new([
            Cell::from(Span::styled("   PID", Style::default().fg(C_ACCENT).add_modifier(Modifier::BOLD))),
            Cell::from(Span::styled(" RSS MB", Style::default().fg(C_ACCENT).add_modifier(Modifier::BOLD))),
            Cell::from(Span::styled("  CPU%", Style::default().fg(C_ACCENT).add_modifier(Modifier::BOLD))),
            Cell::from(Span::styled(" USER", Style::default().fg(C_ACCENT).add_modifier(Modifier::BOLD))),
            Cell::from(Span::styled(" STATE", Style::default().fg(C_ACCENT).add_modifier(Modifier::BOLD))),
            Cell::from(Span::styled(" PROCESS", Style::default().fg(C_ACCENT).add_modifier(Modifier::BOLD))),
        ]))
        .block(panel(&title))
        .column_spacing(1);
    f.render_widget(table, t);
}

// ───────────────────────────── apps / bloat ─────────────────────────────
fn draw_apps(f: &mut Frame, app: &mut App, area: Rect) {
    if app.snap.is_none() {
        draw_no_snapshot(f, app, area);
        return;
    }
    let targets: Vec<Target> = app.filtered_targets().into_iter().cloned().collect();
    let total = targets.len();
    if app.apps_sel >= total {
        app.apps_sel = total.saturating_sub(1);
    }
    let s = app.snap.as_ref().unwrap();
    let d = &s.data;
    let chunks = Layout::vertical([Constraint::Length(1), Constraint::Min(5)]).split(area);
    let summary = Line::from(vec![
        Span::styled(format!("  profile {}  ", app.profile.label()), Style::default().fg(C_ACCENT).add_modifier(Modifier::BOLD)),
        Span::styled(format!("· filter {} · {} targets · {} disabled installed", app.apps_filter.label(), total, d.packages.disabled.len()), dim_style()),
        Span::styled("  · p cycle profile · Enter action menu", Style::default().fg(C_WARN)),
    ]);
    f.render_widget(Paragraph::new(summary), chunks[0]);

    let t = chunks[1];
    let visible = t.height.saturating_sub(3) as usize;
    let start = if visible == 0 || total == 0 {
        0
    } else if app.apps_sel >= visible {
        app.apps_sel + 1 - visible
    } else {
        0
    };
    let end = (start + visible).min(total);
    let mut rows: Vec<Row<'static>> = vec![];
    for (i, tg) in targets.iter().enumerate().skip(start).take(end.saturating_sub(start)) {
        let selected = i == app.apps_sel;
        let now = if !tg.enabled {
            "disabled".to_string()
        } else if tg.running_kb > 0 {
            format!("run {:.0}MB", tg.running_kb as f64 / 1024.0)
        } else {
            "stopped".into()
        };
        let now_col = if !tg.enabled { C_DIM } else if tg.running_kb > 0 { C_GOOD } else { Color::Gray };
        let bg = match tg.op.as_str() {
            "ignore" | "deny" => "restrict",
            "default" => "allow",
            "allow" => "allow",
            "foreground" => "fg-only",
            other => other,
        };
        let bg_col = if matches!(tg.op.as_str(), "ignore" | "deny") { C_MAG } else { C_DIM };
        let act = match crate::planned_action_for_pub(tg, app.profile).unwrap_or("") {
            "disable" => ("disable", C_WARN),
            "restrict" => ("restrict bg", C_MAG),
            _ => ("—", C_DIM),
        };
        let cells = vec![
            Cell::from(Span::styled(format!("{:<10}", tg.tier), Style::default().fg(tier_color(&tg.tier)))),
            Cell::from(trunc(&tg.pkg, 36)),
            Cell::from(Span::styled(format!("{now:<10}"), Style::default().fg(now_col))),
            Cell::from(Span::styled(format!("{bg:<8}"), Style::default().fg(bg_col))),
            Cell::from(Span::styled(format!("{:<11}", act.0), Style::default().fg(act.1))),
            Cell::from(Span::styled(trunc(&tg.label, 44), dim_style())),
        ];
        let row = Row::new(cells);
        rows.push(if selected {
            row.style(Style::default().bg(C_HL).fg(Color::White).add_modifier(Modifier::BOLD))
        } else {
            row
        });
    }
    let widths = [
        Constraint::Length(10),
        Constraint::Length(36),
        Constraint::Length(10),
        Constraint::Length(8),
        Constraint::Length(11),
        Constraint::Min(14),
    ];
    let title = format!("Apps — rows {}–{} of {} (installed targets)", if total == 0 { 0 } else { start + 1 }, end, total);
    let table = Table::new(rows, widths)
        .header(Row::new([
            Cell::from(Span::styled(" TIER", Style::default().fg(C_ACCENT).add_modifier(Modifier::BOLD))),
            Cell::from(Span::styled(" PACKAGE", Style::default().fg(C_ACCENT).add_modifier(Modifier::BOLD))),
            Cell::from(Span::styled(" NOW", Style::default().fg(C_ACCENT).add_modifier(Modifier::BOLD))),
            Cell::from(Span::styled(" BG OPS", Style::default().fg(C_ACCENT).add_modifier(Modifier::BOLD))),
            Cell::from(Span::styled(" ACTION", Style::default().fg(C_ACCENT).add_modifier(Modifier::BOLD))),
            Cell::from(Span::styled(" WHAT IT IS", Style::default().fg(C_ACCENT).add_modifier(Modifier::BOLD))),
        ]))
        .block(panel(&title))
        .column_spacing(1);
    f.render_widget(table, t);
}

// ───────────────────────────── errors ─────────────────────────────
fn section_line(text: &str, extra: &str) -> Line<'static> {
    Line::from(vec![
        Span::raw(" "),
        Span::styled(text.to_string(), Style::default().fg(C_ACCENT).add_modifier(Modifier::BOLD)),
        Span::styled(format!("  {extra}"), dim_style()),
    ])
}

fn build_errors(app: &App) -> Vec<Line<'static>> {
    let Some(s) = &app.snap else { return vec![] };
    let d = &s.data;
    let e = &d.errors;
    let mut out: Vec<Line<'static>> = vec![];

    out.push(Line::from(Span::styled(
        format!(
            "  logcat scanned: {} lines · events: {} lines · dropbox: {} entries · device time {}",
            e.lines_scanned, e.events_lines, d.dropbox.len(), s.time.replace('T', " ")
        ),
        dim_style(),
    )));
    out.push(Line::raw(""));

    // java crashes
    out.push(section_line("JAVA CRASHES (crash buffer)", &format!("{} fatal block(s)", e.fatal_total)));
    if e.fatal_groups.is_empty() {
        out.push(Line::from(Span::styled("  ✔ none in the current logcat buffer", Style::default().fg(C_GOOD))));
    }
    for g in &e.fatal_groups {
        out.push(Line::from(vec![
            Span::raw("  "),
            Span::styled("FATAL ", Style::default().fg(C_BAD).add_modifier(Modifier::BOLD)),
            Span::styled(format!("{} ×{}", g.process, g.count), Style::default().fg(Color::White).add_modifier(Modifier::BOLD)),
            Span::styled(format!("  last {}", g.last), dim_style()),
        ]));
        for l in wrap_text(&g.exception, 88) {
            out.push(Line::from(Span::styled(format!("        {l}"), Style::default().fg(C_BAD))));
        }
        if !g.caused.is_empty() {
            for l in wrap_text(&g.caused, 86) {
                out.push(Line::from(Span::styled(format!("        {l}"), dim_style())));
            }
        }
    }
    out.push(Line::raw(""));

    // native
    out.push(section_line("NATIVE CRASHES", &format!("{} group(s)", e.native_groups.len())));
    if e.native_groups.is_empty() {
        out.push(Line::from(Span::styled("  ✔ none in the current buffer", Style::default().fg(C_GOOD))));
    }
    for g in &e.native_groups {
        out.push(Line::from(vec![
            Span::raw("  "),
            Span::styled("SIGNAL ", Style::default().fg(C_BAD).add_modifier(Modifier::BOLD)),
            Span::styled(format!("{} ×{} ", g.name, g.count), Style::default().fg(Color::White)),
            Span::styled(format!("proc {}  last {}", g.proc, g.last), dim_style()),
        ]));
    }
    out.push(Line::raw(""));

    // ANRs
    out.push(section_line("ANRs", &format!("{} log line(s) · {} event(s)", e.anr_lines.len(), e.ev_anrs.len())));
    if e.anr_lines.is_empty() && e.ev_anrs.is_empty() {
        out.push(Line::from(Span::styled("  ✔ no ANRs recorded", Style::default().fg(C_GOOD))));
    }
    for l in e.anr_lines.iter().rev().take(6) {
        out.push(Line::from(Span::styled(format!("  {}", trunc(l, 110)), Style::default().fg(C_WARN))));
    }
    for a in e.ev_anrs.iter().rev().take(6) {
        out.push(Line::from(Span::styled(
            format!("  {} {}  {}", a.time, a.pkg, trunc(&a.detail, 90)),
            Style::default().fg(C_WARN),
        )));
    }
    out.push(Line::raw(""));

    // exits
    out.push(section_line("PROCESS EXITS", "crash/ANR exits in last 48h, then low-memory kills in last 6h"));
    let crashes: Vec<&ExitInfo> = d.exits.crashes.iter().filter(|c| matches!(c.code, 4 | 5 | 6 | 7 | 11)).collect();
    if crashes.is_empty() {
        out.push(Line::from(Span::styled("  ✔ no CRASH / NATIVE_CRASH / ANR exits recorded", Style::default().fg(C_GOOD))));
    }
    for c in crashes.iter().take(16) {
        out.push(Line::from(vec![
            Span::raw("  "),
            Span::styled(format!("{}  ", c.ts.chars().skip(5).take(14).collect::<String>()), dim_style()),
            Span::styled(format!("{:<38}", trunc(&c.pkg, 38)), Style::default().fg(Color::White)),
            Span::styled(format!("{:<22}", trunc(&c.reason, 22)), Style::default().fg(C_BAD)),
            Span::styled(trunc(&c.subreason, 30), dim_style()),
        ]));
    }
    let lmks = &d.exits.lmk;
    if !lmks.is_empty() {
        let mut counts: std::collections::BTreeMap<&str, i64> = std::collections::BTreeMap::new();
        for c in lmks {
            *counts.entry(c.pkg.as_str()).or_insert(0) += 1;
        }
        let mut sorted: Vec<(&str, i64)> = counts.into_iter().collect();
        sorted.sort_by(|a, b| b.1.cmp(&a.1));
        out.push(Line::from(vec![
            Span::raw("  "),
            Span::styled(format!("{} low-memory kill(s) in last 6h: ", lmks.len()), Style::default().fg(C_WARN).add_modifier(Modifier::BOLD)),
            Span::styled(
                sorted.iter().take(6).map(|(p, n)| format!("{p} ×{n}")).collect::<Vec<_>>().join(", "),
                dim_style(),
            ),
        ]));
    }
    out.push(Line::raw(""));

    // events
    out.push(section_line("EVENTS BUFFER", "am_crash / am_anr / am_kill"));
    if e.ev_crashes.is_empty() {
        out.push(Line::from(Span::styled("  ✔ no am_crash events", Style::default().fg(C_GOOD))));
    } else {
        for c in e.ev_crashes.iter().rev().take(6) {
            out.push(Line::from(Span::styled(
                format!("  {}  {:<36} {}", c.time, trunc(&c.pkg, 36), trunc(&c.detail, 70)),
                Style::default().fg(C_WARN),
            )));
        }
    }
    if !e.kill_reasons.is_empty() {
        out.push(Line::from(Span::styled(
            format!(
                "  kill reasons: {}",
                e.kill_reasons.iter().take(5).map(|(r, n)| format!("{r} ×{n}")).collect::<Vec<_>>().join(", ")
            ),
            dim_style(),
        )));
    }
    if !e.kill_pkgs.is_empty() {
        out.push(Line::from(Span::styled(
            format!(
                "  most killed:  {}",
                e.kill_pkgs.iter().take(5).map(|(r, n)| format!("{r} ×{n}")).collect::<Vec<_>>().join(", ")
            ),
            dim_style(),
        )));
    }
    out.push(Line::raw(""));

    // dropbox
    out.push(section_line("DROPBOX", &format!("{} persistent failure record(s)", d.dropbox.len())));
    if d.dropbox.is_empty() {
        out.push(Line::from(Span::styled("  ✔ empty", Style::default().fg(C_GOOD))));
    } else {
        let mut counts: std::collections::BTreeMap<&str, i64> = std::collections::BTreeMap::new();
        for e2 in &d.dropbox {
            *counts.entry(e2.tag.as_str()).or_insert(0) += 1;
        }
        let mut sorted: Vec<(&str, i64)> = counts.into_iter().collect();
        sorted.sort_by(|a, b| b.1.cmp(&a.1));
        out.push(Line::from(Span::styled(
            format!("  tags: {}", sorted.iter().take(8).map(|(t, n)| format!("{t} ×{n}")).collect::<Vec<_>>().join(", ")),
            dim_style(),
        )));
        for e2 in d.dropbox.iter().rev().take(8) {
            out.push(Line::from(Span::styled(
                format!("  {}  {:<38} ({})", e2.time, trunc(&e2.tag, 38), e2.meta),
                Style::default().fg(Color::Gray),
            )));
        }
    }
    out.push(Line::raw(""));

    // logcat tags
    out.push(section_line("LOGCAT E/F TAGS (noise filtered)", "top notable error/warning tags"));
    let mut any = false;
    for t in e.notable_tags.iter().take(18) {
        if t.count <= t.noise {
            continue;
        }
        any = true;
        out.push(Line::from(vec![
            Span::raw("  "),
            Span::styled(format!("{:<2}", t.level), Style::default().fg(C_BAD).add_modifier(Modifier::BOLD)),
            Span::raw(" "),
            Span::styled(format!("{:<34}", trunc(&t.tag, 34)), Style::default().fg(Color::White)),
            Span::styled(format!("×{:<5}", t.count), Style::default().fg(C_WARN)),
            Span::styled(trunc(&t.sample, 70), dim_style()),
        ]));
    }
    if !any {
        out.push(Line::from(Span::styled("  ✔ no notable errors", Style::default().fg(C_GOOD))));
    }
    let noise_total: i64 = e.noise_tags.iter().map(|t| t.noise).sum();
    out.push(Line::from(Span::styled(
        format!("  benign spam filtered: {noise_total} lines"),
        dim_style(),
    )));
    out.push(Line::raw(""));
    out
}

fn draw_errors(f: &mut Frame, app: &mut App, area: Rect) {
    if app.snap.is_none() {
        draw_no_snapshot(f, app, area);
        return;
    }
    let lines = build_errors(app);
    clamp_scroll(&mut app.errors_scroll, &lines, area.width, area.height);
    let p = Paragraph::new(Text::from(lines))
        .block(panel("Errors & crashes — full scan"))
        .wrap(Wrap { trim: false })
        .scroll((app.errors_scroll, 0));
    f.render_widget(p, area);
}

// ───────────────────────────── locks ─────────────────────────────
fn build_locks(app: &App) -> Vec<Line<'static>> {
    let Some(s) = &app.snap else { return vec![] };
    let d = &s.data;
    let l = &d.locks;
    let mut out: Vec<Line<'static>> = vec![];

    out.push(Line::from(vec![
        Span::styled("  State: ", Style::default().fg(C_ACCENT).add_modifier(Modifier::BOLD)),
        Span::styled(format!("{}", l.wakefulness), Style::default().fg(Color::White).add_modifier(Modifier::BOLD)),
        Span::styled(
            format!(
                " · screen_on={:?} · charging={:?} · doze {}/{} · freezer? n/a · stats period {}",
                l.screen_on.unwrap_or(false),
                l.charging.unwrap_or(false),
                l.doze_state,
                l.light_state,
                l.battery_period
            ),
            dim_style(),
        ),
    ]));
    let deep = l.deep_enabled.unwrap_or(false);
    let light = l.light_enabled.unwrap_or(false);
    out.push(Line::from(Span::styled(format!("  Doze enabled: light={light} deep={deep}"), dim_style())));
    out.push(Line::raw(""));

    out.push(section_line("ACTIVE WAKE LOCKS (held right now)", ""));
    if l.wake_locks_active.is_empty() {
        out.push(Line::from(Span::styled("  ✔ none held at this moment", Style::default().fg(C_GOOD))));
    }
    for w in &l.wake_locks_active {
        out.push(Line::from(Span::styled(format!("  {}", trunc(w, 120)), Style::default().fg(C_WARN))));
    }
    out.push(Line::raw(""));

    out.push(section_line("TOP WAKE LOCK HOLDERS", "since last charge — time held, count, package, lock name"));
    out.push(Line::from(Span::styled(
        format!("  {:<9} {:>6}  {:<38} {}", "HELD", "COUNT", "PACKAGE (by uid)", "LOCK NAME"),
        dim_style(),
    )));
    if l.wake_locks.is_empty() {
        out.push(Line::from(Span::styled(
            "  (no wake locks recorded in this stats period — battery stats were just reset/charged)",
            dim_style(),
        )));
    }
    let mut wls: Vec<&WakeLock> = l.wake_locks.iter().collect();
    wls.sort_by(|a, b| b.seconds.partial_cmp(&a.seconds).unwrap_or(std::cmp::Ordering::Equal));
    for w in wls.iter().take(20) {
        let col = if w.seconds > 300.0 { C_BAD } else if w.seconds > 60.0 { C_WARN } else { Color::Gray };
        out.push(Line::from(vec![
            Span::raw("  "),
            Span::styled(format!("{:<9}", fmt_secs(w.seconds)), Style::default().fg(col)),
            Span::styled(format!("{:>6}  ", w.count), dim_style()),
            Span::styled(format!("{:<38}", trunc(&w.pkg, 38)), Style::default().fg(Color::White)),
            Span::styled(trunc(&w.name, 60), dim_style()),
        ]));
    }
    out.push(Line::raw(""));

    out.push(section_line("ALARM / WAKEUP CONSUMERS", "dumpsys alarm Alarm Stats"));
    out.push(Line::from(Span::styled(
        format!("  {:>7} {:>10}  {:<40} {}", "WAKEUPS", "ALARM TIME", "PACKAGE", "UID"),
        dim_style(),
    )));
    let mut als: Vec<&Alarm> = l.alarms.iter().collect();
    als.sort_by(|a, b| b.wakeups.cmp(&a.wakeups).then(b.seconds.partial_cmp(&a.seconds).unwrap_or(std::cmp::Ordering::Equal)));
    for a in als.iter().take(16) {
        let col = if a.wakeups >= 10 || a.seconds > 60.0 { C_WARN } else { Color::Gray };
        out.push(Line::from(vec![
            Span::raw("  "),
            Span::styled(format!("{:>7}", a.wakeups), Style::default().fg(col)),
            Span::styled(format!(" {:>10}  ", fmt_secs(a.seconds)), Style::default().fg(col)),
            Span::styled(format!("{:<40}", trunc(&a.pkg, 40)), Style::default().fg(Color::White)),
            Span::styled(a.uid.clone(), dim_style()),
        ]));
    }
    out.push(Line::raw(""));

    let user_wl: Vec<&WhitelistEntry> = l.whitelist.iter().filter(|w| w.kind == "user").collect();
    out.push(section_line("DOZE WHITELIST", &format!("{} system · {} user-whitelisted", l.whitelist.len().saturating_sub(user_wl.len()), user_wl.len())));
    if user_wl.is_empty() {
        out.push(Line::from(Span::styled("  (no user-whitelisted apps)", dim_style())));
    } else {
        for w in user_wl {
            out.push(Line::from(Span::styled(format!("  • {} (uid {})", w.pkg, w.uid), Style::default().fg(C_WARN))));
        }
    }
    out.push(Line::raw(""));

    out.push(section_line("BLOCKED ON I/O (uninterruptible D state)", ""));
    let dstate: Vec<&PsRow> = d.ps.iter().filter(|r| r.stat.starts_with('D')).collect();
    if dstate.is_empty() {
        out.push(Line::from(Span::styled("  ✔ no processes currently blocked on I/O", Style::default().fg(C_GOOD))));
    }
    for r in dstate {
        let is_kernel = r.name.starts_with('[');
        out.push(Line::from(vec![
            Span::raw("  "),
            Span::styled(format!("{:<4}", r.stat), Style::default().fg(C_WARN)),
            Span::styled(format!(" pid {:<6} ", r.pid), dim_style()),
            Span::styled(trunc(&r.name, 48), Style::default().fg(Color::White)),
            Span::styled(
                if is_kernel { "  (kernel thread — normal)" } else { "  ← app blocked on I/O" },
                dim_style(),
            ),
        ]));
    }
    out.push(Line::raw(""));
    out
}

fn draw_locks(f: &mut Frame, app: &mut App, area: Rect) {
    if app.snap.is_none() {
        draw_no_snapshot(f, app, area);
        return;
    }
    let lines = build_locks(app);
    clamp_scroll(&mut app.locks_scroll, &lines, area.width, area.height);
    let p = Paragraph::new(Text::from(lines))
        .block(panel("System locks, wakelocks & wakeups"))
        .wrap(Wrap { trim: false })
        .scroll((app.locks_scroll, 0));
    f.render_widget(p, area);
}

// ───────────────────────────── live monitor ─────────────────────────────
fn draw_live(f: &mut Frame, app: &App, area: Rect) {
    if app.snap.is_none() {
        draw_no_snapshot(f, app, area);
        return;
    }
    let Some(live) = &app.live else {
        let msg = vec![
            Line::from(Span::styled(
                format!(" {} Sampling phone every ~1.4 s …", SPINNER[app.spinner % SPINNER.len()]),
                Style::default().fg(C_ACCENT).add_modifier(Modifier::BOLD),
            )),
            Line::raw(""),
            Line::from(Span::styled(
                "Shows CPU%, free RAM, load and temperature history while this tab is open.\nPress c to clear history; switch tabs to stop sampling.",
                dim_style(),
            )),
        ];
        f.render_widget(
            Paragraph::new(Text::from(msg)).block(panel("Live monitor")).wrap(Wrap { trim: false }),
            area,
        );
        return;
    };

    let rows = Layout::vertical([
        Constraint::Length(6),
        Constraint::Length(3),
        Constraint::Min(5),
        Constraint::Length(1),
    ])
    .split(area);

    // sparklines
    let sparks = Layout::horizontal([
        Constraint::Percentage(25),
        Constraint::Percentage(25),
        Constraint::Percentage(25),
        Constraint::Percentage(25),
    ])
    .split(rows[0]);
    let cpu_max = 100u64;
    let mem_max = (live.mem_total_kb / 1024).max(1) as u64;
    let load_max = (app.snap.as_ref().map(|s| s.data.ncpu).unwrap_or(8).max(1) * 10) as u64;
    let temp_max = 600u64;
    f.render_widget(
        Sparkline::default()
            .block(panel("CPU % (0–100)"))
            .data(&app.live_hist.cpu)
            .max(cpu_max)
            .style(Style::default().fg(C_ACCENT)),
        sparks[0],
    );
    f.render_widget(
        Sparkline::default()
            .block(panel(&format!("Free RAM MB (max {mem_max})")))
            .data(&app.live_hist.mem)
            .max(mem_max.max(1))
            .style(Style::default().fg(C_GOOD)),
        sparks[1],
    );
    f.render_widget(
        Sparkline::default()
            .block(panel(&format!("Load ×10 (max {:.0})", load_max as f64 / 10.0)))
            .data(&app.live_hist.load)
            .max(load_max)
            .style(Style::default().fg(C_WARN)),
        sparks[2],
    );
    f.render_widget(
        Sparkline::default()
            .block(panel("Temp °C ×10 (max 60°C)"))
            .data(&app.live_hist.temp)
            .max(temp_max)
            .style(Style::default().fg(C_MAG)),
        sparks[3],
    );

    // gauges
    let gauges = Layout::horizontal([
        Constraint::Percentage(25),
        Constraint::Percentage(25),
        Constraint::Percentage(25),
        Constraint::Percentage(25),
    ])
    .split(rows[1]);
    let cpu_pct = live.cpu_pct.unwrap_or(0.0).round().clamp(0.0, 100.0) as u16;
    let mem_used_pct = if live.mem_total_kb > 0 {
        (100.0 * (live.mem_total_kb - live.mem_avail_kb) as f64 / live.mem_total_kb as f64).clamp(0.0, 100.0) as u16
    } else {
        0
    };
    let swap_pct = if live.swap_total_kb > 0 {
        (100.0 * live.swap_used_kb as f64 / live.swap_total_kb as f64).clamp(0.0, 100.0) as u16
    } else {
        0
    };
    let bat_pct = live.level.clamp(0, 100) as u16;
    let gblock = |t: &str| {
        Block::default()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(C_BORDER))
            .title(Line::from(format!(" {t} ")))
            .title_style(dim_style())
    };
    let gauge = |pct: u16, col: Color, label: String| {
        Gauge::default()
            .percent(pct)
            .gauge_style(Style::default().fg(col).bg(Color::Rgb(32, 42, 52)))
            .label(Span::styled(label, Style::default().fg(Color::White).add_modifier(Modifier::BOLD)))
    };
    f.render_widget(gauge(cpu_pct, C_ACCENT, format!("CPU {cpu_pct}%")).block(gblock("CPU")), gauges[0]);
    f.render_widget(gauge(mem_used_pct, C_GOOD, format!("used {mem_used_pct}%")).block(gblock("Memory")), gauges[1]);
    f.render_widget(gauge(swap_pct, C_WARN, format!("swap {swap_pct}%")).block(gblock("Swap / zram")), gauges[2]);
    f.render_widget(gauge(bat_pct, if live.charging { C_GOOD } else { C_WARN }, format!("battery {bat_pct}%")).block(gblock("Battery")), gauges[3]);

    // top cpu table
    let mut top: Vec<&(String, f64)> = live.top.iter().collect();
    top.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
    let table_rows: Vec<Row<'static>> = top
        .iter()
        .take(rows[2].height.saturating_sub(3).max(1) as usize)
        .map(|(name, pct)| {
            let col = if *pct >= 10.0 { C_BAD } else if *pct >= 3.0 { C_WARN } else { Color::Gray };
            Row::new(vec![
                Cell::from(Span::styled(format!("{pct:>6.1}%"), Style::default().fg(col))),
                Cell::from(trunc(name, 70)),
            ])
        })
        .collect();
    let table = Table::new(
        table_rows,
        [Constraint::Length(8), Constraint::Min(30)],
    )
    .header(Row::new([
        Cell::from(Span::styled("    CPU", Style::default().fg(C_ACCENT).add_modifier(Modifier::BOLD))),
        Cell::from(Span::styled(" PROCESS (live dumpsys cpuinfo)", Style::default().fg(C_ACCENT).add_modifier(Modifier::BOLD))),
    ]))
    .block(panel("Top CPU processes"))
    .column_spacing(1);
    f.render_widget(table, rows[2]);

    // bottom status
    let status = Line::from(vec![
        Span::styled(
            format!(
                "  load {:.2}/{:.2}/{:.2} · CPU {:.0}% · free RAM {:.0} MB · swap {:.0}/{:.0} MB · {:.1}°C · bat {}% {} {} mA · crashes {} ",
                live.load1, live.load5, live.load15, live.cpu_pct.unwrap_or(0.0),
                live.mem_avail_kb as f64 / 1024.0, live.swap_used_kb as f64 / 1024.0,
                live.swap_total_kb as f64 / 1024.0, live.temp_c, live.level,
                live.status_text, live.current_ma, live.crashes
            ),
            dim_style(),
        ),
    ]);
    f.render_widget(Paragraph::new(status), rows[3]);
}

// ───────────────────────────── optimize ─────────────────────────────
fn build_opt_preview(app: &App) -> Vec<Line<'static>> {
    let Some(_) = &app.snap else { return vec![] };
    let plan = app.optimize_plan();
    let mut out: Vec<Line<'static>> = vec![];

    out.push(section_line("SETTINGS", &format!("{} change(s)", plan.settings.len())));
    if plan.settings.is_empty() {
        out.push(Line::from(Span::styled("  ✔ all recommended settings already applied", Style::default().fg(C_GOOD))));
    }
    for s in &plan.settings {
        out.push(Line::from(Span::styled(format!("  • {s}"), Style::default().fg(Color::Gray))));
    }
    out.push(Line::raw(""));

    out.push(section_line("DISABLE PACKAGES FOR USER 0", &format!("{} package(s)", plan.disables.len())));
    if plan.disables.is_empty() {
        out.push(Line::from(Span::styled("  ✔ nothing left to disable at this profile", Style::default().fg(C_GOOD))));
    }
    for (pkg, label, tier) in &plan.disables {
        out.push(Line::from(vec![
            Span::raw("  "),
            Span::styled(format!("{:<10}", tier), Style::default().fg(tier_color(tier))),
            Span::styled(format!("{:<42}", trunc(pkg, 42)), Style::default().fg(Color::White)),
            Span::styled(trunc(label, 50), dim_style()),
        ]));
    }
    out.push(Line::raw(""));

    out.push(section_line("RESTRICT BACKGROUND (appops ignore)", &format!("{} package(s)", plan.restricts.len())));
    if plan.restricts.is_empty() {
        out.push(Line::from(Span::styled("  ✔ none", dim_style())));
    }
    for (pkg, label) in &plan.restricts {
        out.push(Line::from(vec![
            Span::raw("  "),
            Span::styled(format!("{:<42}", trunc(pkg, 42)), Style::default().fg(Color::White)),
            Span::styled(trunc(label, 54), dim_style()),
        ]));
    }
    if !plan.stops.is_empty() {
        out.push(Line::from(Span::styled(
            format!("  force-stop after apply (still running): {}", plan.stops.join(", ")),
            dim_style(),
        )));
    }
    out.push(Line::raw(""));

    out.push(section_line("HOUSEKEEPING", ""));
    match &plan.trim {
        Some(t) => out.push(Line::from(Span::styled(format!("  • {t}"), Style::default().fg(Color::Gray)))),
        None => out.push(Line::from(Span::styled("  ✔ cache trim not needed (storage free enough)", Style::default().fg(C_GOOD)))),
    }
    if plan.killall {
        out.push(Line::from(Span::styled("  • Kill cached background processes (am kill-all)", Style::default().fg(Color::Gray))));
    }
    match &plan.dexopt {
        Some(d) => out.push(Line::from(Span::styled(format!("  • {d}"), Style::default().fg(C_WARN)))),
        None => out.push(Line::from(Span::styled("  • Dexopt: off (press d to enable the optional one-time compile)", dim_style()))),
    }
    out.push(Line::raw(""));
    out.push(Line::from(Span::styled(
        "  A backup is written before settings/packages change; undo later from the Backups tab.",
        dim_style(),
    )));
    out
}

fn draw_optimize(f: &mut Frame, app: &mut App, area: Rect) {
    if app.snap.is_none() {
        draw_no_snapshot(f, app, area);
        return;
    }
    let rows = Layout::vertical([
        Constraint::Length(4),
        Constraint::Length(2),
        Constraint::Min(6),
        Constraint::Length(2),
    ])
    .split(area);

    // profile selector
    let mut spans: Vec<Span<'static>> = vec![Span::raw(" ")];
    for (i, p) in [Profile::Safe, Profile::Balanced, Profile::Aggressive].iter().enumerate() {
        let selected = *p == app.profile;
        let text = format!("{} {}", if selected { "●" } else { "○" }, p.label());
        if selected {
            spans.push(Span::styled(
                format!(" {text} "),
                Style::default().fg(Color::Black).bg(C_ACCENT).add_modifier(Modifier::BOLD),
            ));
        } else {
            spans.push(Span::styled(format!(" {text} "), Style::default().fg(Color::Gray)));
        }
        if i < 2 {
            spans.push(Span::raw("  "));
        }
    }
    let desc = match app.profile {
        Profile::Safe => "zero-risk: animations, scans, Facebook/Samsung telemetry, cache trim, restrict heavy Google apps",
        Profile::Balanced => "+ Samsung updater/store extras, Android Auto, Restore, Samsung Internet restricted",
        Profile::Aggressive => "+ Play Store/Google app/Maps/YouTube disabled, Gmail restricted, Galaxy Store, Weather, Account sync, Cloud, FMM, Finder, Edge, Bixby, Knox/MDM, Smart View, Quick Share, test apps",
    };
    let desc_lines = wrap_text(desc, area.width.saturating_sub(6) as usize);
    let mut sel_lines = vec![Line::from(spans)];
    for l in desc_lines.into_iter().take(1) {
        sel_lines.push(Line::from(Span::styled(format!("  {l}"), dim_style())));
    }
    f.render_widget(
        Paragraph::new(Text::from(sel_lines)).block(panel("Optimization profile  (←/→ or p to change)")),
        rows[0],
    );

    // dexopt selector
    let mut dspans: Vec<Span<'static>> = vec![Span::styled(" Dexopt: ", Style::default().fg(C_ACCENT).add_modifier(Modifier::BOLD))];
    for m in [DexoptMode::Off, DexoptMode::SpeedProfile, DexoptMode::Speed] {
        let selected = m == app.dexopt;
        let label = m.label();
        if selected {
            dspans.push(Span::styled(
                format!(" {label} "),
                Style::default().fg(Color::Black).bg(C_WARN).add_modifier(Modifier::BOLD),
            ));
        } else {
            dspans.push(Span::styled(format!(" {label} "), Style::default().fg(Color::Gray)));
        }
        dspans.push(Span::raw(" "));
    }
    dspans.push(Span::styled(" (d cycles) — one-time AOT compile; 80+ packages can take 10–25 min on charger", dim_style()));
    f.render_widget(Paragraph::new(Line::from(dspans)), rows[1]);

    // preview
    let lines = build_opt_preview(app);
    clamp_scroll(&mut app.opt_scroll, &lines, rows[2].width, rows[2].height);
    let p = Paragraph::new(Text::from(lines))
        .block(panel("Plan preview"))
        .wrap(Wrap { trim: false })
        .scroll((app.opt_scroll, 0));
    f.render_widget(p, rows[2]);

    // bottom actions
    let plan = app.optimize_plan();
    let dex_txt = if plan.dexopt.is_some() { "yes (slow)" } else { "off" };
    let bottom = vec![
        Line::from(vec![
            Span::styled(" ▶ ", Style::default().fg(C_ACCENT)),
            Span::styled("Enter", Style::default().fg(C_GOOD).add_modifier(Modifier::BOLD)),
            Span::raw(" Apply (confirm)   "),
            Span::styled("Space/v", Style::default().fg(C_ACCENT).add_modifier(Modifier::BOLD)),
            Span::raw(" Dry-run preview   "),
            Span::styled("←/→", Style::default().fg(C_ACCENT).add_modifier(Modifier::BOLD)),
            Span::raw(" Profile   "),
            Span::styled("d", Style::default().fg(C_ACCENT).add_modifier(Modifier::BOLD)),
            Span::raw(" Dexopt   "),
            Span::styled("↑↓", Style::default().fg(C_ACCENT).add_modifier(Modifier::BOLD)),
            Span::raw(" Scroll"),
        ]),
        Line::from(Span::styled(
            format!(
                "  {} settings · {} disable · {} restrict · trim {} · dexopt {}  (RAM Plus/freezer are firmware-limited on this model)",
                plan.settings.len(),
                plan.disables.len(),
                plan.restricts.len(),
                if plan.trim.is_some() { "yes" } else { "no" },
                dex_txt
            ),
            dim_style(),
        )),
    ];
    f.render_widget(Paragraph::new(Text::from(bottom)), rows[3]);
}

// ───────────────────────────── settings ─────────────────────────────
fn draw_settings(f: &mut Frame, app: &mut App, area: Rect) {
    if app.snap.is_none() {
        draw_no_snapshot(f, app, area);
        return;
    }
    let chunks = Layout::vertical([Constraint::Min(12), Constraint::Length(5)]).split(area);
    let mut lines: Vec<Line<'static>> = vec![
        Line::from(Span::styled(
            "  Edit a value with ←/→ (or Space/Enter). Stage several edits, then apply with 'a' or row 6.",
            dim_style(),
        )),
        Line::raw(""),
    ];
    for (i, (key, name, _opts, rec)) in SETTING_ROWS.iter().enumerate() {
        let selected = app.set_sel == i;
        let cur = app.setting(key).unwrap_or_else(|| "unset".into());
        let pending = app.edits.get(*key).cloned();
        let mut spans: Vec<Span<'static>> = vec![
            Span::raw(if selected { " ▶ " } else { "   " }),
            Span::styled(
                format!("{} ", if pending.is_some() { "◉" } else { "○" }),
                Style::default().fg(if pending.is_some() { C_WARN } else { C_DIM }),
            ),
            Span::styled(format!("{:<58}", format!("{name} ({key})")), Style::default().fg(Color::White)),
        ];
        match pending {
            Some(p) => {
                spans.push(Span::styled(format!("{cur} → {p}"), Style::default().fg(C_WARN).add_modifier(Modifier::BOLD)));
                spans.push(Span::styled("  pending", Style::default().fg(C_WARN)));
            }
            None => {
                spans.push(Span::styled(format!("{cur:<6}"), Style::default().fg(C_ACCENT).add_modifier(Modifier::BOLD)));
                spans.push(Span::styled(format!(" recommended: {rec}"), dim_style()));
            }
        }
        let mut line = Line::from(spans);
        if selected {
            line = line.style(Style::default().bg(C_HL));
        }
        lines.push(line);
    }
    lines.push(Line::raw(""));
    let n_edits = app.edits.len();
    for (j, label) in SETTING_ACTION_ROWS.iter().enumerate() {
        let idx = SETTING_ROWS.len() + j;
        let selected = app.set_sel == idx;
        let mark = if selected { " ▶ " } else { "   " };
        let text = match j {
            0 => format!("{mark}[ {label} ]  — {n_edits} pending change(s)"),
            1 => format!("{mark}[ Reset edits to recommended defaults ]  (d)"),
            2 => format!("{mark}[ Kill all cached background processes (am kill-all) ]"),
            3 => format!("{mark}[ Reboot phone ]  (asks for confirmation)"),
            _ => format!("{mark}{label}"),
        };
        let col = match j {
            0 if n_edits == 0 => C_DIM,
            0 => C_GOOD,
            3 => C_WARN,
            _ => Color::Gray,
        };
        let mut line = Line::from(Span::styled(
            format!("{text:<78}"),
            Style::default().fg(col).add_modifier(if selected { Modifier::BOLD } else { Modifier::empty() }),
        ));
        if selected {
            line = line.style(Style::default().bg(C_HL).fg(Color::White).add_modifier(Modifier::BOLD));
        }
        lines.push(line);
    }
    f.render_widget(
        Paragraph::new(Text::from(lines))
            .block(panel("Settings & device controls"))
            .wrap(Wrap { trim: false }),
        chunks[0],
    );

    // facts box
    let s = app.snap.as_ref().unwrap();
    let d = &s.data;
    let facts = vec![
        Line::from(Span::styled(
            " Firmware limits found on this phone (not fixable via ADB without root):",
            Style::default().fg(C_ACCENT).add_modifier(Modifier::BOLD),
        )),
        Line::from(Span::styled(
            format!(
                "  • RAM Plus: +{} MB zram active (persist prop); RAM Plus UI only offers 2 GB or 4 GB — no Off option.",
                d.ram_expand_mb
            ),
            dim_style(),
        )),
        Line::from(Span::styled(
            format!(
                "  • Battery gauge ~{:.0}% ({} mAh est. vs {} mAh learned){}",
                d.battery_health.pct.unwrap_or(0.0),
                d.battery_health.estimated_mah.unwrap_or(0.0),
                d.battery_health.learned_mah.unwrap_or(0.0),
                if d.battery_health.pct.unwrap_or(100.0) < 65.0 {
                    " — appears worn; a replacement may help."
                } else {
                    " — reading fluctuates between charge cycles; treat as an estimate only."
                }
            ),
            dim_style(),
        )),
        Line::from(Span::styled(
            "  • Settings below are applied with `settings put global` via ADB — immediate, no reboot required.",
            dim_style(),
        )),
    ];
    f.render_widget(
        Paragraph::new(Text::from(facts)).block(panel("Notes")).wrap(Wrap { trim: false }),
        chunks[1],
    );
}

// ───────────────────────────── backups ─────────────────────────────
fn draw_backups(f: &mut Frame, app: &mut App, area: Rect) {
    if app.snap.is_none() {
        draw_no_snapshot(f, app, area);
        return;
    }
    let backups: Vec<Backup> = app.snap.as_ref().unwrap().backups.clone();
    let total = backups.len();
    if app.backup_sel >= total {
        app.backup_sel = total.saturating_sub(1);
    }
    let rows_layout = Layout::vertical([Constraint::Min(5), Constraint::Length(4)]).split(area);
    let t = rows_layout[0];
    if total == 0 {
        f.render_widget(
            Paragraph::new("  No backups found in ./backups.\n\n  Backups are created by Optimize whenever settings or packages change.\n  They live in backups/<timestamp>/ as backup.json + restore.sh.")
                .block(panel("Backups"))
                .wrap(Wrap { trim: false }),
            t,
        );
        return;
    }
    let visible = t.height.saturating_sub(3) as usize;
    let start = if visible == 0 {
        0
    } else if app.backup_sel >= visible {
        app.backup_sel + 1 - visible
    } else {
        0
    };
    let end = (start + visible).min(total);
    let mut rows: Vec<Row<'static>> = vec![];
    for (i, b) in backups.iter().enumerate().skip(start).take(end.saturating_sub(start)) {
        let selected = i == app.backup_sel;
        let cells = vec![
            Cell::from(Span::styled(format!(" {} ", if selected { "▶" } else { " " }), Style::default().fg(C_ACCENT))),
            Cell::from(Span::styled(b.name.clone(), Style::default().fg(Color::White).add_modifier(Modifier::BOLD))),
            Cell::from(Span::styled(format!(" {:<19}", b.created.replace('T', " ")), dim_style())),
            Cell::from(Span::styled(b.profile.clone(), Style::default().fg(C_ACCENT))),
            Cell::from(Span::styled(format!("{}", b.n_settings), Style::default().fg(C_WARN))),
            Cell::from(Span::styled(format!("{}", b.n_packages), Style::default().fg(C_WARN))),
        ];
        let row = Row::new(cells);
        rows.push(if selected {
            row.style(Style::default().bg(C_HL).fg(Color::White))
        } else {
            row
        });
    }
    let table = Table::new(
        rows,
        [
            Constraint::Length(3),
            Constraint::Length(20),
            Constraint::Length(20),
            Constraint::Length(11),
            Constraint::Length(7),
            Constraint::Length(6),
        ],
    )
    .header(Row::new([
        Cell::from("   "),
        Cell::from(Span::styled(" BACKUP", Style::default().fg(C_ACCENT).add_modifier(Modifier::BOLD))),
        Cell::from(Span::styled(" CREATED", Style::default().fg(C_ACCENT).add_modifier(Modifier::BOLD))),
        Cell::from(Span::styled(" PROFILE", Style::default().fg(C_ACCENT).add_modifier(Modifier::BOLD))),
        Cell::from(Span::styled(" SET", Style::default().fg(C_ACCENT).add_modifier(Modifier::BOLD))),
        Cell::from(Span::styled(" PKGS", Style::default().fg(C_ACCENT).add_modifier(Modifier::BOLD))),
    ]))
    .block(panel(&format!("Backups — {} found (newest first)", total)))
    .column_spacing(1);
    f.render_widget(table, t);

    let note = vec![
        Line::from(Span::styled(
            "  Enter restores the selected backup: re-enables packages it disabled, resets app-ops and restores its settings via `./phone restore`.",
            Style::default().fg(C_ACCENT),
        )),
        Line::from(Span::styled(
            "  Backups are layered: restoring the newest undoes the last Optimize pass; newer entries appear on top.",
            dim_style(),
        )),
    ];
    f.render_widget(
        Paragraph::new(Text::from(note)).block(panel("Restore")).wrap(Wrap { trim: false }),
        rows_layout[1],
    );
}

// ───────────────────────────── log ─────────────────────────────
fn style_log_line(l: &str) -> Line<'static> {
    let color = if l.starts_with('✔') {
        C_GOOD
    } else if l.starts_with('✘') || l.contains("Traceback") || l.contains("Error") || l.contains("failed") {
        C_BAD
    } else if l.starts_with('▶') {
        C_ACCENT
    } else if l.starts_with("──") {
        C_MAG
    } else if l.starts_with('…') || l.starts_with('!') || l.starts_with("Note:") || l.starts_with("note:") {
        C_WARN
    } else if l.starts_with("  RESULT") || l.starts_with("  Applying") || l.starts_with("  Actions") {
        Color::White
    } else {
        Color::Gray
    };
    let style = if l.starts_with("  RESULT") || l.starts_with("  Applying") {
        Style::default().fg(color).add_modifier(Modifier::BOLD)
    } else {
        Style::default().fg(color)
    };
    Line::from(Span::styled(l.to_string(), style))
}

fn draw_log(f: &mut Frame, app: &mut App, area: Rect) {
    let lines: Vec<Line<'static>> = app.log.iter().map(|l| style_log_line(l)).collect();
    let est = est_lines(&lines, area.width);
    let view = area.height.saturating_sub(2) as usize;
    let max_scroll = est.saturating_sub(view);
    let y = if app.log_back == 0 {
        max_scroll
    } else {
        max_scroll.saturating_sub(app.log_back.min(max_scroll))
    };
    let follow_txt = if app.log_back == 0 {
        "following tail".to_string()
    } else {
        format!("scrolled back {} line(s)", app.log_back.min(max_scroll))
    };
    let title = format!("Activity Log — {} lines · {} · ↑↓ scroll, G tail", app.log.len(), follow_txt);
    let p = Paragraph::new(Text::from(lines))
        .block(panel(&title))
        .wrap(Wrap { trim: false })
        .scroll((y.min(u16::MAX as usize) as u16, 0));
    f.render_widget(p, area);
}

// ───────────────────────────── popups ─────────────────────────────
fn draw_popup(f: &mut Frame, app: &App, area: Rect) {
    let Some(popup) = &app.popup else { return };
    match popup {
        Popup::Help => draw_help(f, area),
        Popup::Message { title, body } => {
            let body_lines = wrap_paragraphs(body, 72);
            let h = (body_lines.len() as u16 + 5).min(area.height.saturating_sub(2)).max(7);
            let rect = centered(area, 78, h);
            f.render_widget(Clear, rect);
            let mut lines: Vec<Line<'static>> = vec![];
            for l in body_lines {
                lines.push(Line::from(l));
            }
            lines.push(Line::raw(""));
            lines.push(Line::from(Span::styled("  [Enter / Esc] close", Style::default().fg(C_ACCENT))));
            f.render_widget(
                Paragraph::new(Text::from(lines))
                    .block(panel(title))
                    .wrap(Wrap { trim: false }),
                rect,
            );
        }
        Popup::Confirm { title, body, .. } => {
            let body_lines = wrap_paragraphs(body, 74);
            let h = (body_lines.len() as u16 + 7).min(area.height.saturating_sub(2)).max(9);
            let rect = centered(area, 80, h);
            f.render_widget(Clear, rect);
            let mut lines: Vec<Line<'static>> = vec![];
            for l in &body_lines {
                lines.push(Line::from(Span::raw(l.clone())));
            }
            lines.push(Line::raw(""));
            lines.push(Line::from(vec![
                Span::styled("  [y / Enter] ", Style::default().fg(C_GOOD).add_modifier(Modifier::BOLD)),
                Span::raw("Confirm      "),
                Span::styled("[n / Esc] ", Style::default().fg(C_BAD).add_modifier(Modifier::BOLD)),
                Span::raw("Cancel"),
            ]));
            let block = panel(title).border_style(Style::default().fg(C_WARN));
            f.render_widget(
                Paragraph::new(Text::from(lines)).block(block).wrap(Wrap { trim: false }),
                rect,
            );
        }
        Popup::AppMenu { title, items, sel, .. } => {
            let h = (items.len() as u16 + 6).min(area.height.saturating_sub(2)).max(8);
            let rect = centered(area, 84, h);
            f.render_widget(Clear, rect);
            let mut lines: Vec<Line<'static>> = vec![];
            for (i, (label, _)) in items.iter().enumerate() {
                let chosen = i == *sel;
                let text = format!("  {} {:<74}", if chosen { "▶" } else { " " }, trunc(label, 74));
                let mut line = Line::from(Span::styled(
                    text,
                    if chosen {
                        Style::default().fg(Color::Black).bg(C_ACCENT).add_modifier(Modifier::BOLD)
                    } else {
                        Style::default().fg(Color::Gray)
                    },
                ));
                if chosen {
                    line = line.style(Style::default().bg(C_HL).fg(Color::White).add_modifier(Modifier::BOLD));
                }
                lines.push(line);
            }
            lines.push(Line::raw(""));
            lines.push(Line::from(Span::styled("  ↑↓ choose · Enter run · Esc cancel", dim_style())));
            f.render_widget(
                Paragraph::new(Text::from(lines))
                    .block(panel(title))
                    .wrap(Wrap { trim: false }),
                rect,
            );
        }
    }
}

fn draw_help(f: &mut Frame, area: Rect) {
    let rect = centered(area, 92, area.height.saturating_sub(2).min(38));
    f.render_widget(Clear, rect);
    let h = |t: &str| Line::from(Span::styled(t.to_string(), Style::default().fg(C_ACCENT).add_modifier(Modifier::BOLD)));
    let k = |key: &str, desc: &str| {
        Line::from(vec![
            Span::styled(format!("  {key:<16}"), Style::default().fg(C_WARN).add_modifier(Modifier::BOLD)),
            Span::raw(desc.to_string()),
        ])
    };
    let lines: Vec<Line<'static>> = vec![
        h("Global"),
        k("Tab / Shift-Tab", "next / previous section"),
        k("1 … 9, 0", "jump directly to a section (0 = Activity Log)"),
        k("r / R", "refresh the device snapshot (R even while idle)"),
        k("? / Esc", "open this help / close menus and popups"),
        k("q / Ctrl-C", "quit (q is blocked while a job runs; Ctrl-C force-quits)"),
        h("Sections"),
        k("1 Dashboard", "health score, cards, findings, overview"),
        k("2 Processes", "sort by RSS / CPU / name, kill cached processes"),
        k("3 Apps", "bloatware targets: filter, profile preview, Enter action menu (disable/enable/restrict/stop)"),
        k("4 Errors", "crashes, native crashes, ANRs, exits, LMK kills, dropbox, logcat tags"),
        k("5 Locks", "wakelocks, wakeup alarms, doze whitelist, D-state processes"),
        k("6 Live Monitor", "auto-sampled sparklines + gauges + top CPU every ~1.4 s; c clears history"),
        k("7 Optimize", "←/→ profile, d dexopt mode, Space dry-run, Enter apply (asks confirmation)"),
        k("8 Settings", "←/→ edit a value, Enter action rows, a apply, d recommended defaults"),
        k("9 Backups", "Enter restore selected backup (asks confirmation)"),
        k("0 Activity Log", "streamed output of every command; G/f follow tail"),
        h("Safety"),
        Line::from(Span::styled("  • All optimize/restore changes are reversible; a backup is written to backups/<timestamp>/.", dim_style())),
        Line::from(Span::styled("  • Device actions run on background threads — the UI stays responsive (spinner in header).", dim_style())),
        Line::from(Span::styled("  • RAM Plus Off and the cached-app freezer are not supported by this Samsung firmware (see Settings notes).", dim_style())),
        Line::raw(""),
        Line::from(Span::styled("  [Esc / Enter / ?] close help", Style::default().fg(C_ACCENT))),
    ];
    f.render_widget(
        Paragraph::new(Text::from(lines))
            .block(panel("Help — key bindings"))
            .wrap(Wrap { trim: false }),
        rect,
    );
}

// re-export helper used by ui/app
pub fn _unused(_: &LiveSample, _: &AppsFilter, _: &DexoptMode, _: &Tab) {}
