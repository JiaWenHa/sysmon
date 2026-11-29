//! Terminal rendering for all pages. Layout + widgets (ratatui).

use std::collections::{HashMap, VecDeque};

use ratatui::{
    layout::{Alignment, Constraint, Direction, Layout, Rect},
    style::{Color, Modifier, Style},
    symbols::Marker,
    text::{Line, Span},
    widgets::{
        Axis, Block, Borders, BorderType, Cell, Chart, Clear, Dataset, Gauge, GraphType, Paragraph, Row, Table, Tabs,
    },
};

use crate::app::{
    sorted_processes, sorted_services, App, DayPickerKind, InputMode, Popup, ProcSort, Tab,
};
use crate::snapshot::Snapshot;


// macOS design palette (dark-mode system colors).
const MAC_BLUE: Color = Color::Rgb(0x0A, 0x84, 0xFF);
const MAC_GREEN: Color = Color::Rgb(0x30, 0xD1, 0x58);
const MAC_RED: Color = Color::Rgb(0xFF, 0x45, 0x3A);
const MAC_ORANGE: Color = Color::Rgb(0xFF, 0x9F, 0x0A);
const MAC_YELLOW: Color = Color::Rgb(0xFF, 0xD6, 0x0A);
const MAC_PURPLE: Color = Color::Rgb(0xBF, 0x5A, 0xF2);
const MAC_GRAY: Color = Color::Rgb(0x98, 0x98, 0x9D);
const MAC_DIM: Color = Color::Rgb(0x63, 0x63, 0x66);
const MAC_WHITE: Color = Color::Rgb(0xF2, 0xF2, 0xF7);

// Per-core line colors (distinct, macOS-friendly).
const CORE_PALETTE: [Color; 12] = [
    MAC_BLUE,
    MAC_GREEN,
    MAC_YELLOW,
    MAC_ORANGE,
    MAC_PURPLE,
    MAC_RED,
    Color::Rgb(0x64, 0xD2, 0xFF),
    Color::Rgb(0x5A, 0xC8, 0xFA),
    Color::Rgb(0xFF, 0x69, 0xB4),
    Color::Rgb(0x00, 0xC7, 0xBE),
    Color::Rgb(0xA6, 0x9F, 0xF3),
    Color::Rgb(0xFF, 0xB3, 0x40),
];

// ---------------------------------------------------------------------------
// Main dispatcher
// ---------------------------------------------------------------------------

pub fn draw(frame: &mut ratatui::Frame<'_>, app: &mut App) {
    let area = frame.area();

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1),
            Constraint::Min(0),
            Constraint::Length(1),
        ])
        .split(area);

    // Tab bar
    let titles: Vec<Line> = Tab::ALL
        .iter()
        .map(|t| {
            let style = if *t == app.tab {
                Style::default().fg(MAC_BLUE).add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(MAC_DIM)
            };
            Line::from(Span::styled(format!(" {} ", t.title()), style))
        })
        .collect();
    let tabs = Tabs::new(titles)
        .select(app.tab.index())
        .highlight_style(Style::default().fg(MAC_BLUE).add_modifier(Modifier::BOLD))
        .divider(Span::styled(" · ", Style::default().fg(MAC_DIM)));
    frame.render_widget(tabs, chunks[0]);

    // Page content
    match app.tab {
        Tab::Overview => draw_overview(frame, chunks[1], &app.snapshot),
        Tab::Cpu => draw_cpu(frame, chunks[1], &app.snapshot),
        Tab::Memory => draw_memory(frame, chunks[1], &app.snapshot),
        Tab::Processes => draw_processes(frame, chunks[1], app),
        Tab::Services => draw_services(frame, chunks[1], app),
        Tab::Disks => draw_disks(frame, chunks[1], app),
        Tab::Network => draw_network(frame, chunks[1], app),
        Tab::Usb => draw_usb(frame, chunks[1], app),
        Tab::Logs => draw_logs(frame, chunks[1], app),
        Tab::Commands => draw_commands(frame, chunks[1], app),
    }

    // Bottom bar: input prompt while typing, transient toast, otherwise help.
    if app.input != InputMode::None {
        frame.render_widget(
            Paragraph::new(input_prompt_line(app)).style(Style::default().fg(MAC_YELLOW)),
            chunks[2],
        );
    } else {
        let toast_age = match &app.toast {
            Some(_) => app.snapshot.timestamp.saturating_sub(app.toast_at),
            None => u64::MAX,
        };
        if toast_age <= 5 {
            let (msg, is_error) = app.toast.as_ref().unwrap();
            let color = if *is_error { MAC_RED } else { MAC_GREEN };
            frame.render_widget(
                Paragraph::new(Line::from(Span::styled(
                    format!(" {msg}"),
                    Style::default().fg(color).add_modifier(Modifier::BOLD),
                ))),
                chunks[2],
            );
        } else {
            let help = Line::from(vec![
                Span::raw(" "),
                Span::styled("q", Style::default().fg(MAC_BLUE)),
                Span::raw(" 退出   "),
                Span::styled("Tab/1-0", Style::default().fg(MAC_BLUE)),
                Span::raw(" 切换   "),
                Span::styled("↑↓/j k", Style::default().fg(MAC_BLUE)),
                Span::raw(" 滚动   "),
                Span::styled("g/G", Style::default().fg(MAC_BLUE)),
                Span::raw(" 跳转   "),
                Span::styled("Enter", Style::default().fg(MAC_BLUE)),
                Span::raw(" 详情   "),
                Span::styled("/", Style::default().fg(MAC_BLUE)),
                Span::raw(" 搜索   "),
                Span::styled("?", Style::default().fg(MAC_BLUE)),
                Span::raw(" 帮助"),
            ]);
            frame.render_widget(
                Paragraph::new(help).style(Style::default().fg(MAC_GRAY)),
                chunks[2],
            );
        }
    }

    // Detail popups
    if !matches!(app.popup, Popup::None) {
        draw_popup(frame, chunks[1], app);
    }

    if app.show_help {
        draw_help(frame, area);
    }
}

// ---------------------------------------------------------------------------
// Overview
// ---------------------------------------------------------------------------

fn draw_overview(frame: &mut ratatui::Frame<'_>, area: Rect, s: &Snapshot) {
    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(3), Constraint::Min(0)])
        .split(area);

    let info = Line::from(vec![
        Span::styled(
            format!(" {} ", s.hostname),
            Style::default().fg(MAC_BLUE).add_modifier(Modifier::BOLD),
        ),
        Span::raw(format!(
            "{}  内核 {}  已运行 {}  负载 {:.2} {:.2} {:.2}  采集于 {}",
            s.os,
            s.kernel,
            fmt_dur(s.uptime_secs),
            s.loadavg[0],
            s.loadavg[1],
            s.loadavg[2],
            fmt_time(s.timestamp)
        )),
    ]);
    frame.render_widget(
        Paragraph::new(info).block(Block::default().borders(Borders::ALL).border_type(BorderType::Rounded).title(" 系统信息 ")),
        rows[0],
    );

    let cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(50), Constraint::Percentage(50)])
        .split(rows[1]);

    // Left: CPU
    let left = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(3),
            Constraint::Length(7),
            Constraint::Min(0),
        ])
        .split(cols[0]);

    let cpu_gauge = Gauge::default()
        .block(Block::default().borders(Borders::ALL).border_type(BorderType::Rounded).title(" CPU 总利用率 "))
        .gauge_style(Style::default().fg(pct_color(s.cpu_total)).bg(MAC_DIM))
        .ratio((s.cpu_total as f64 / 100.0).clamp(0.0, 1.0))
        .label(Span::raw(format!(
            "{:.1}%  ({} 核心)",
            s.cpu_total,
            s.cpu_per_core.len()
        )));
    frame.render_widget(cpu_gauge, left[0]);

    draw_history_chart(frame, left[1], " CPU 历史 (%) ", MAC_BLUE, &s.cpu_history, s.timestamp, false);

    draw_core_chart(frame, left[2], s, " 每核心利用率 (%) ");

    // Right: memory + swap + temps
    let right = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(3),
            Constraint::Length(7),
            Constraint::Length(3),
            Constraint::Min(0),
        ])
        .split(cols[1]);

    let mem_pct = pct(s.mem.used, s.mem.total);
    let mem_gauge = Gauge::default()
        .block(
            Block::default()
                .borders(Borders::ALL).border_type(BorderType::Rounded)
                .title(format!(" 内存 {} / {} ", fmt_bytes(s.mem.used), fmt_bytes(s.mem.total))),
        )
        .gauge_style(Style::default().fg(pct_color(mem_pct)).bg(MAC_DIM))
        .ratio((mem_pct as f64 / 100.0).clamp(0.0, 1.0))
        .label(Span::raw(format!("{:.1}%", mem_pct)));
    frame.render_widget(mem_gauge, right[0]);

    draw_history_chart(frame, right[1], " 内存历史 (%) ", MAC_PURPLE, &s.mem_history, s.timestamp, true);

    let swap_pct = pct(s.swap.used, s.swap.total);
    let swap_gauge = Gauge::default()
        .block(
            Block::default()
                .borders(Borders::ALL).border_type(BorderType::Rounded)
                .title(format!(" Swap {} / {} ", fmt_bytes(s.swap.used), fmt_bytes(s.swap.total))),
        )
        .gauge_style(Style::default().fg(MAC_YELLOW).bg(MAC_DIM))
        .ratio(if s.swap.total > 0 {
            (swap_pct as f64 / 100.0).clamp(0.0, 1.0)
        } else {
            0.0
        })
        .label(Span::raw(if s.swap.total > 0 {
            format!("{:.1}%", swap_pct)
        } else {
            "无 Swap".to_string()
        }));
    frame.render_widget(swap_gauge, right[2]);

    frame.render_widget(
        Paragraph::new(temp_lines(s)).block(Block::default().borders(Borders::ALL).border_type(BorderType::Rounded).title(" 温度传感器 ")),
        right[3],
    );
}

// ---------------------------------------------------------------------------
// CPU
// ---------------------------------------------------------------------------

fn draw_cpu(frame: &mut ratatui::Frame<'_>, area: Rect, s: &Snapshot) {
    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(3),
            Constraint::Length(7),
            Constraint::Min(0),
        ])
        .split(area);

    let gauge = Gauge::default()
        .block(Block::default().borders(Borders::ALL).border_type(BorderType::Rounded).title(" CPU 总利用率 "))
        .gauge_style(Style::default().fg(pct_color(s.cpu_total)).bg(MAC_DIM))
        .ratio((s.cpu_total as f64 / 100.0).clamp(0.0, 1.0))
        .label(Span::raw(format!(
            "{:.1}%  负载 {:.2} {:.2} {:.2}",
            s.cpu_total, s.loadavg[0], s.loadavg[1], s.loadavg[2]
        )));
    frame.render_widget(gauge, rows[0]);

    draw_history_chart(frame, rows[1], " CPU 历史 (%) ", MAC_BLUE, &s.cpu_history, s.timestamp, false);

    let cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Percentage(45),
            Constraint::Percentage(30),
            Constraint::Percentage(25),
        ])
        .split(rows[2]);

    draw_core_chart(frame, cols[0], s, " 每核心利用率 (%) ");

    let freq_lines: Vec<Line> = s
        .cpu_freq
        .iter()
        .enumerate()
        .map(|(i, f)| {
            Line::from(vec![
                Span::styled(format!("核心 {i:>2}  "), Style::default().fg(MAC_GRAY)),
                Span::styled(
                    if *f > 0.0 {
                        format!("{:>7.0} MHz", f)
                    } else {
                        "     n/a".to_string()
                    },
                    Style::default().fg(MAC_BLUE),
                ),
            ])
        })
        .collect();
    frame.render_widget(
        Paragraph::new(freq_lines).block(Block::default().borders(Borders::ALL).border_type(BorderType::Rounded).title(" 频率 ")),
        cols[1],
    );

    frame.render_widget(
        Paragraph::new(temp_lines(s)).block(Block::default().borders(Borders::ALL).border_type(BorderType::Rounded).title(" 温度 ")),
        cols[2],
    );
}

// ---------------------------------------------------------------------------
// Memory
// ---------------------------------------------------------------------------

fn draw_memory(frame: &mut ratatui::Frame<'_>, area: Rect, s: &Snapshot) {
    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(3),
            Constraint::Min(12),
            Constraint::Length(3),
            Constraint::Length(7),
        ])
        .split(area);

    let mem_pct = pct(s.mem.used, s.mem.total);
    let mem_gauge = Gauge::default()
        .block(
            Block::default()
                .borders(Borders::ALL).border_type(BorderType::Rounded)
                .title(format!(" 内存 {} / {} ", fmt_bytes(s.mem.used), fmt_bytes(s.mem.total))),
        )
        .gauge_style(Style::default().fg(pct_color(mem_pct)).bg(MAC_DIM))
        .ratio((mem_pct as f64 / 100.0).clamp(0.0, 1.0))
        .label(Span::raw(format!("{:.1}%", mem_pct)));
    frame.render_widget(mem_gauge, rows[0]);

    draw_history_chart(frame, rows[1], " 内存历史 (%) ", MAC_PURPLE, &s.mem_history, s.timestamp, true);

    let swap_pct = pct(s.swap.used, s.swap.total);
    let swap_gauge = Gauge::default()
        .block(
            Block::default()
                .borders(Borders::ALL).border_type(BorderType::Rounded)
                .title(format!(" Swap {} / {} ", fmt_bytes(s.swap.used), fmt_bytes(s.swap.total))),
        )
        .gauge_style(Style::default().fg(MAC_YELLOW).bg(MAC_DIM))
        .ratio(if s.swap.total > 0 {
            (swap_pct as f64 / 100.0).clamp(0.0, 1.0)
        } else {
            0.0
        })
        .label(Span::raw(if s.swap.total > 0 {
            format!("{:.1}%", swap_pct)
        } else {
            "无 Swap".to_string()
        }));
    frame.render_widget(swap_gauge, rows[2]);

    frame.render_widget(
        Block::default().borders(Borders::ALL).border_type(BorderType::Rounded).title(" 内存明细 "),
        rows[3],
    );

    let detail = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(1), Constraint::Length(2), Constraint::Min(0)])
        .margin(1)
        .split(rows[3]);

    frame.render_widget(
        Paragraph::new(Line::from(Span::styled(
            format!(" 使用率  {}", bar_str(mem_pct, 30)),
            Style::default().fg(pct_color(mem_pct)),
        ))),
        detail[0],
    );

    let mem_fields = [
        ("总量", s.mem.total),
        ("已用", s.mem.used),
        ("可用", s.mem.available),
        ("空闲", s.mem.free),
        ("缓冲区", s.mem.buffers),
        ("缓存", s.mem.cached),
    ];
    let mem_table = Table::new(
        vec![
            Row::new(mem_fields.iter().map(|(k, _)| Span::styled(*k, Style::default().fg(MAC_GRAY)))),
            Row::new(mem_fields.iter().map(|(_, v)| Span::raw(fmt_bytes(*v)))),
        ],
        [Constraint::Percentage(16); 6],
    );
    frame.render_widget(mem_table, detail[1]);
}

// ---------------------------------------------------------------------------
// Processes
// ---------------------------------------------------------------------------

fn draw_processes(frame: &mut ratatui::Frame<'_>, area: Rect, app: &mut App) {
    let procs = sorted_processes(&app.snapshot, app.proc_sort, &app.proc_filter);
    let total_mem = app.snapshot.mem.total.max(1);

    if procs.is_empty() {
        let (msg, title) = if app.proc_filter.is_empty() {
            ("未读取到任何进程。", " 进程 ")
        } else {
            ("没有匹配的进程。", " 进程（过滤中） ")
        };
        let p = Paragraph::new(msg)
            .block(Block::default().borders(Borders::ALL).border_type(BorderType::Rounded).title(title))
            .alignment(Alignment::Center);
        frame.render_widget(p, area);
        return;
    }

    let block = Block::default().borders(Borders::ALL).border_type(BorderType::Rounded).title(if app.proc_filter.is_empty() {
        format!(
            " 进程 ({} 个 · 按 {} 排序)  c/m/p/n 排序  /=搜索  Enter=详情  x/X kill  ",
            procs.len(),
            sort_label(app.proc_sort)
        )
    } else {
        format!(
            " 进程 ({} 个 · 按 {} 排序)  c/m/p/n 排序  过滤: {}  /=搜索  Enter=详情  x/X kill  ",
            procs.len(),
            sort_label(app.proc_sort),
            app.proc_filter
        )
    });
    let inner = block.inner(area);
    let visible = inner.height.saturating_sub(1) as usize;
    let list_len = procs.len();

    // Clamp selection and keep it visible.
    if list_len == 0 {
        app.proc_selected = 0;
        app.proc_scroll = 0;
    } else {
        app.proc_selected = app.proc_selected.min(list_len - 1);
        let max_scroll = list_len.saturating_sub(visible.max(1));
        if app.proc_selected < app.proc_scroll {
            app.proc_scroll = app.proc_selected;
        } else if app.proc_selected >= app.proc_scroll + visible.max(1) {
            app.proc_scroll = app.proc_selected - visible.max(1) + 1;
        }
        app.proc_scroll = app.proc_scroll.min(max_scroll);
    }
    let scroll = app.proc_scroll;
    let selected = app.proc_selected;

    let header = Row::new(vec![
        "PID", "用户", "CPU%", "内存%", "RSS", "状态", "线程", "命令",
    ])
    .style(header_style());
    let widths = [
        Constraint::Length(7),
        Constraint::Length(10),
        Constraint::Length(7),
        Constraint::Length(7),
        Constraint::Length(10),
        Constraint::Length(4),
        Constraint::Length(5),
        Constraint::Min(10),
    ];
    let rows: Vec<Row> = procs
        .iter()
        .skip(scroll)
        .take(visible)
        .enumerate()
        .map(|(idx, p)| {
            let mem_p = p.rss as f64 / total_mem as f64 * 100.0;
            let row = Row::new(vec![
                Cell::from(p.pid.to_string()),
                Cell::from(p.user.clone()),
                Cell::from(Span::styled(
                    format!("{:.1}", p.cpu_pct),
                    Style::default().fg(pct_color(p.cpu_pct)),
                )),
                Cell::from(format!("{:.1}", mem_p)),
                Cell::from(fmt_bytes(p.rss)),
                Cell::from(Span::styled(
                    p.state.to_string(),
                    Style::default().fg(state_color(p.state)),
                )),
                Cell::from(p.threads.to_string()),
                Cell::from(p.name.clone()),
            ]);
            if scroll + idx == selected {
                row.style(Style::default().bg(MAC_BLUE).fg(MAC_WHITE))
            } else {
                row
            }
        })
        .collect();

    let table = Table::new(rows, widths).header(header).block(block);
    frame.render_widget(table, area);
}

// ---------------------------------------------------------------------------
// Services
// ---------------------------------------------------------------------------

fn draw_services(frame: &mut ratatui::Frame<'_>, area: Rect, app: &mut App) {
    let svcs = sorted_services(&app.snapshot, &app.svc_filter);
    if svcs.is_empty() {
        let (msg, title) = if app.svc_filter.is_empty() {
            ("systemd 不可用，或未返回任何服务。", " 服务 ")
        } else {
            ("没有匹配的服务。", " 服务（过滤中） ")
        };
        let p = Paragraph::new(msg)
            .block(Block::default().borders(Borders::ALL).border_type(BorderType::Rounded).title(title))
            .alignment(Alignment::Center);
        frame.render_widget(p, area);
        return;
    }

    let block = Block::default().borders(Borders::ALL).border_type(BorderType::Rounded).title(if app.svc_filter.is_empty() {
        format!(" 服务 ({} 个)  /=搜索  Enter=详情  t/s/r/e/d 操作  ", svcs.len())
    } else {
        format!(
            " 服务 ({} 个)  过滤: {}  /=搜索  Enter=详情  t/s/r/e/d 操作  ",
            svcs.len(),
            app.svc_filter
        )
    });
    let inner = block.inner(area);
    let visible = inner.height.saturating_sub(1) as usize;
    let list_len = svcs.len();

    // Clamp selection and keep it visible.
    app.svc_selected = app.svc_selected.min(list_len - 1);
    let max_scroll = list_len.saturating_sub(visible.max(1));
    if app.svc_selected < app.svc_scroll {
        app.svc_scroll = app.svc_selected;
    } else if app.svc_selected >= app.svc_scroll + visible.max(1) {
        app.svc_scroll = app.svc_selected - visible.max(1) + 1;
    }
    app.svc_scroll = app.svc_scroll.min(max_scroll);
    let scroll = app.svc_scroll;
    let selected = app.svc_selected;

    let header = Row::new(vec![
        "单元", "加载", "激活", "子状态", "自启", "描述",
    ])
    .style(header_style());
    let widths = [
        Constraint::Length(30),
        Constraint::Length(10),
        Constraint::Length(8),
        Constraint::Length(12),
        Constraint::Length(9),
        Constraint::Min(20),
    ];
    let rows: Vec<Row> = svcs
        .iter()
        .skip(scroll)
        .take(visible)
        .enumerate()
        .map(|(idx, sv)| {
            let row = Row::new(vec![
                Cell::from(sv.unit.clone()),
                Cell::from(Span::styled(sv.load.clone(), Style::default().fg(load_color(&sv.load)))),
                Cell::from(Span::styled(sv.active.clone(), Style::default().fg(active_color(&sv.active)))),
                Cell::from(sv.sub.clone()),
                Cell::from(Span::styled(sv.enabled.clone(), Style::default().fg(enabled_color(&sv.enabled)))),
                Cell::from(sv.description.clone()),
            ]);
            if scroll + idx == selected {
                row.style(Style::default().bg(MAC_BLUE).fg(MAC_WHITE))
            } else {
                row
            }
        })
        .collect();

    let table = Table::new(rows, widths).header(header).block(block);
    frame.render_widget(table, area);
}

// ---------------------------------------------------------------------------
// Disks
// ---------------------------------------------------------------------------

fn draw_disks(frame: &mut ratatui::Frame<'_>, area: Rect, app: &App) {
    let s = &app.snapshot;
    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Percentage(60), Constraint::Percentage(40)])
        .split(area);

    let header = Row::new(vec!["挂载点", "文件系统", "总量", "已用", "可用", "使用率"]).style(header_style());
    let mounts: Vec<Row> = s
        .disks
        .iter()
        .map(|d| {
            Row::new(vec![
                Cell::from(d.mount.clone()),
                Cell::from(d.fs.clone()),
                Cell::from(fmt_bytes(d.total)),
                Cell::from(fmt_bytes(d.used)),
                Cell::from(fmt_bytes(d.avail)),
                Cell::from(Span::styled(
                    bar_str(d.used_pct, 12),
                    Style::default().fg(pct_color(d.used_pct)),
                )),
            ])
        })
        .collect();
    let mounts_table = Table::new(
        mounts,
        [
            Constraint::Min(20),
            Constraint::Length(12),
            Constraint::Length(10),
            Constraint::Length(10),
            Constraint::Length(10),
            Constraint::Length(18),
        ],
    )
    .header(header)
    .block(Block::default().borders(Borders::ALL).border_type(BorderType::Rounded).title(format!(" 挂载点 ({} 个) ", s.disks.len())));
    frame.render_widget(mounts_table, rows[0]);

    let mut ios = s.disk_io.clone();
    ios.sort_by(|a, b| a.name.cmp(&b.name));
    let io_header = Row::new(vec!["设备", "读速率", "写速率"]).style(header_style());
    let io_rows: Vec<Row> = ios
        .iter()
        .map(|d| {
            Row::new(vec![
                Cell::from(d.name.clone()),
                Cell::from(Span::styled(fmt_rate(d.read_bytes_s), Style::default().fg(MAC_GREEN))),
                Cell::from(Span::styled(fmt_rate(d.write_bytes_s), Style::default().fg(MAC_YELLOW))),
            ])
        })
        .collect();
    let io_table = Table::new(
        io_rows,
        [
            Constraint::Length(16),
            Constraint::Length(16),
            Constraint::Length(16),
        ],
    )
    .header(io_header)
    .block(Block::default().borders(Borders::ALL).border_type(BorderType::Rounded).title(" 磁盘 I/O 速率 "));
    frame.render_widget(io_table, rows[1]);
}

// ---------------------------------------------------------------------------
// Network
// ---------------------------------------------------------------------------

fn draw_network(frame: &mut ratatui::Frame<'_>, area: Rect, app: &mut App) {
    let s = &app.snapshot;
    let focus_ports = app.net_focus_ports;

    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Min(8), Constraint::Min(8)])
        .split(area);

    // Top: interfaces.
    let if_border = if focus_ports {
        Style::default().fg(MAC_DIM)
    } else {
        Style::default().fg(MAC_BLUE).add_modifier(Modifier::BOLD)
    };
    let if_title = if focus_ports {
        format!(" 网络接口 ({} 个) ", s.net.len())
    } else {
        format!("▶ 网络接口 ({} 个) ", s.net.len())
    };
    let header = Row::new(vec!["接口", "IP地址", "接收", "发送", "接收累计", "发送累计", "RX错误", "TX错误"])
        .style(header_style());
    let if_rows: Vec<Row> = s
        .net
        .iter()
        .enumerate()
        .map(|(i, n)| {
            let ip = if n.ip.is_empty() {
                Span::styled("—", Style::default().fg(MAC_DIM))
            } else {
                Span::styled(n.ip.clone(), Style::default().fg(MAC_YELLOW))
            };
            let row = Row::new(vec![
                Cell::from(Span::styled(n.iface.clone(), Style::default().fg(MAC_BLUE))),
                Cell::from(ip),
                Cell::from(Span::styled(fmt_rate(n.rx_bytes_s), Style::default().fg(MAC_GREEN))),
                Cell::from(Span::styled(fmt_rate(n.tx_bytes_s), Style::default().fg(MAC_YELLOW))),
                Cell::from(fmt_bytes(n.rx_total)),
                Cell::from(fmt_bytes(n.tx_total)),
                Cell::from(n.rx_errors.to_string()),
                Cell::from(n.tx_errors.to_string()),
            ]);
            if !focus_ports && i == app.net_selected {
                row.style(Style::default().bg(MAC_BLUE).fg(MAC_WHITE))
            } else {
                row
            }
        })
        .collect();
    let table = Table::new(
        if_rows,
        [
            Constraint::Length(12),
            Constraint::Length(26),
            Constraint::Length(12),
            Constraint::Length(12),
            Constraint::Length(12),
            Constraint::Length(12),
            Constraint::Length(8),
            Constraint::Length(8),
        ],
    )
    .header(header)
    .block(
        Block::default()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(if_border)
            .title(if_title),
    );
    frame.render_widget(table, rows[0]);

    // Bottom: listening ports + owning process.
    let port_border = if focus_ports {
        Style::default().fg(MAC_BLUE).add_modifier(Modifier::BOLD)
    } else {
        Style::default().fg(MAC_DIM)
    };
    let port_title = if focus_ports {
        format!("▶ 监听端口 ({} 个) ", s.ports.len())
    } else {
        format!(" 监听端口 ({} 个) ", s.ports.len())
    };
    let port_block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(port_border)
        .title(port_title);
    let port_inner = port_block.inner(rows[1]);
    let port_visible = port_inner.height.saturating_sub(1) as usize;
    let n_ports = s.ports.len();

    // Clamp selection and keep it visible (ports only — interfaces rarely overflow).
    app.port_selected = app.port_selected.min(n_ports.saturating_sub(1));
    let max_scroll = n_ports.saturating_sub(port_visible.max(1));
    if app.port_selected < app.port_scroll {
        app.port_scroll = app.port_selected;
    } else if app.port_selected >= app.port_scroll + port_visible.max(1) {
        app.port_scroll = app.port_selected - port_visible.max(1) + 1;
    }
    app.port_scroll = app.port_scroll.min(max_scroll);

    let port_header = Row::new(vec!["协议", "本地地址", "进程", "PID"]).style(header_style());
    let port_rows: Vec<Row> = s
        .ports
        .iter()
        .skip(app.port_scroll)
        .take(port_visible)
        .enumerate()
        .map(|(i, p)| {
            let process = if p.process.is_empty() {
                Span::styled("—", Style::default().fg(MAC_DIM))
            } else {
                Span::styled(p.process.clone(), Style::default().fg(MAC_GREEN))
            };
            let pid = if p.pid == 0 {
                Span::styled("—", Style::default().fg(MAC_DIM))
            } else {
                Span::raw(p.pid.to_string())
            };
            let row = Row::new(vec![
                Cell::from(Span::styled(p.proto.clone(), Style::default().fg(MAC_BLUE))),
                Cell::from(Span::styled(p.local.clone(), Style::default().fg(MAC_YELLOW))),
                Cell::from(process),
                Cell::from(pid),
            ]);
            if focus_ports && app.port_scroll + i == app.port_selected {
                row.style(Style::default().bg(MAC_BLUE).fg(MAC_WHITE))
            } else {
                row
            }
        })
        .collect();
    let port_table = Table::new(
        port_rows,
        [
            Constraint::Length(8),
            Constraint::Length(26),
            Constraint::Min(20),
            Constraint::Length(8),
        ],
    )
    .header(port_header)
    .block(port_block);
    frame.render_widget(port_table, rows[1]);
}

// ---------------------------------------------------------------------------
// USB
// ---------------------------------------------------------------------------

fn draw_usb(frame: &mut ratatui::Frame<'_>, area: Rect, app: &App) {
    let s = &app.snapshot;
    if s.usb.is_empty() {
        let p = Paragraph::new("未读取到 USB 设备（/sys/bus/usb/devices 不可用）。")
            .block(Block::default().borders(Borders::ALL).border_type(BorderType::Rounded).title(" USB "))
            .alignment(Alignment::Center);
        frame.render_widget(p, area);
        return;
    }

    let header = Row::new(vec![
        "总线", "端口", "设备", "厂商:产品", "制造商", "产品", "速率", "功耗", "实时RX", "实时TX",
    ])
    .style(header_style());
    let rows: Vec<Row> = s
        .usb
        .iter()
        .map(|u| {
            let id = if u.vendor.is_empty() && u.product_id.is_empty() {
                "—".to_string()
            } else {
                format!("{}:{}", u.vendor, u.product_id)
            };
            let port = if u.port == "0" {
                "root".to_string()
            } else {
                u.port.clone()
            };
            let manufacturer = if u.manufacturer.is_empty() {
                "—".to_string()
            } else {
                u.manufacturer.clone()
            };
            let product = if u.product.is_empty() {
                "—".to_string()
            } else {
                u.product.clone()
            };
            let power = if u.max_power.is_empty() {
                "—".to_string()
            } else {
                u.max_power.clone()
            };
            let (rx, tx) = if s.usbmon_ok {
                let r = s.usb_rate.iter().find(|r| r.bus == u.bus && r.dev == u.dev);
                (
                    fmt_rate(r.map(|r| r.rx_bytes_s).unwrap_or(0.0)),
                    fmt_rate(r.map(|r| r.tx_bytes_s).unwrap_or(0.0)),
                )
            } else {
                ("—".to_string(), "—".to_string())
            };
            Row::new(vec![
                Cell::from(u.bus.to_string()),
                Cell::from(Span::styled(port, Style::default().fg(MAC_BLUE))),
                Cell::from(u.dev.to_string()),
                Cell::from(Span::styled(id, Style::default().fg(MAC_YELLOW))),
                Cell::from(manufacturer),
                Cell::from(product),
                Cell::from(Span::styled(
                    fmt_usb_speed(&u.speed),
                    Style::default().fg(usb_speed_color(&u.speed)),
                )),
                Cell::from(power),
                Cell::from(Span::styled(rx, Style::default().fg(MAC_GREEN))),
                Cell::from(Span::styled(tx, Style::default().fg(MAC_YELLOW))),
            ])
        })
        .collect();

    let title = if s.usbmon_ok {
        format!(" USB 设备 ({} 个 · 实时吞吐已启用) ", s.usb.len())
    } else {
        format!(" USB 设备 ({} 个 · 实时吞吐需 root: 用 sudo 运行) ", s.usb.len())
    };

    let table = Table::new(
        rows,
        [
            Constraint::Length(5),
            Constraint::Length(6),
            Constraint::Length(5),
            Constraint::Length(11),
            Constraint::Length(16),
            Constraint::Min(14),
            Constraint::Length(19),
            Constraint::Length(8),
            Constraint::Length(13),
            Constraint::Length(13),
        ],
    )
    .header(header)
    .block(Block::default().borders(Borders::ALL).border_type(BorderType::Rounded).title(title));
    frame.render_widget(table, area);
}

// ---------------------------------------------------------------------------
// Logs
// ---------------------------------------------------------------------------

fn draw_logs(frame: &mut ratatui::Frame<'_>, area: Rect, app: &mut App) {
    let s = &app.snapshot;
    let filter = app.log_filter.to_lowercase();

    // Collect matching indices first (cheap pass; no Line building yet).
    let idxs: Vec<usize> = s
        .logs
        .iter()
        .enumerate()
        .filter(|(_, l)| {
            filter.is_empty()
                || l.unit.to_lowercase().contains(&filter)
                || l.message.to_lowercase().contains(&filter)
        })
        .map(|(i, _)| i)
        .collect();

    let title = if filter.is_empty() {
        format!(
            " 系统日志（本次开机 · {} 条 · 新→旧）  /=搜索  g/G 跳转  ↑↓/jk 滚动 ",
            s.logs.len()
        )
    } else {
        format!(
            " 系统日志（{} / {} 条）  过滤: {}  /=搜索  g/G 跳转  ↑↓/jk 滚动 ",
            idxs.len(),
            s.logs.len(),
            app.log_filter
        )
    };
    let block = Block::default().borders(Borders::ALL).border_type(BorderType::Rounded).title(title);
    let inner = block.inner(area);
    let visible = inner.height as usize;

    let mut lines: Vec<Line> = Vec::new();
    if idxs.is_empty() {
        if filter.is_empty() {
            lines.push(Line::from("未读取到日志（journald 不可用或当前用户无权限）。"));
        } else {
            lines.push(Line::from(format!("没有匹配「{}」的日志。", app.log_filter)));
        }
        frame.render_widget(Paragraph::new(lines).block(block), area);
        return;
    }

    let max_scroll = idxs.len().saturating_sub(visible);
    app.logs_scroll = app.logs_scroll.min(max_scroll);

    // Build only the visible window (skip + take), keeping a day header on top.
    let mut prev_day: Option<&str> = None;
    for &idx in idxs.iter().skip(app.logs_scroll).take(visible) {
        let l = &s.logs[idx];
        if prev_day != Some(l.day.as_str()) {
            prev_day = Some(l.day.as_str());
            lines.push(Line::from(Span::styled(
                format!(" ── {} ── ", l.day),
                Style::default().fg(MAC_YELLOW).add_modifier(Modifier::BOLD),
            )));
        }
        lines.push(Line::from(vec![
            Span::styled(format!(" {} ", l.time), Style::default().fg(MAC_DIM)),
            Span::styled(format!("{:<28} ", l.unit), Style::default().fg(MAC_BLUE)),
            Span::raw(l.message.clone()),
        ]));
    }

    frame.render_widget(Paragraph::new(lines).block(block), area);
}

// ---------------------------------------------------------------------------
// Commands
// ---------------------------------------------------------------------------

fn draw_commands(frame: &mut ratatui::Frame<'_>, area: Rect, app: &mut App) {
    let s = &app.snapshot;
    let mut counts: HashMap<&str, usize> = HashMap::new();
    for c in &s.commands {
        *counts.entry(c.day.as_str()).or_insert(0) += 1;
    }
    let mut lines: Vec<Line> = Vec::new();
    let mut cur_day = String::new();
    let mut matched = 0usize;
    for c in &s.commands {
        if let Some(f) = &app.cmd_day_filter {
            if *f != c.day {
                continue;
            }
        }
        matched += 1;
        if c.day != cur_day {
            cur_day = c.day.clone();
            let n = counts.get(c.day.as_str()).copied().unwrap_or(0);
            lines.push(Line::from(Span::styled(
                format!(" ── {} ({} 条) ── ", c.day, n),
                Style::default().fg(MAC_YELLOW).add_modifier(Modifier::BOLD),
            )));
        }
        lines.push(Line::from(vec![
            Span::styled(format!(" {} ", c.time), Style::default().fg(MAC_DIM)),
            Span::styled(format!("{:<10} ", c.user), Style::default().fg(MAC_PURPLE)),
            Span::raw(c.command.clone()),
        ]));
    }
    if lines.is_empty() {
        if app.cmd_day_filter.is_none() {
            lines.push(Line::from("未读取到命令历史（无 .bash_history / .zsh_history 或权限不足）。"));
        } else {
            lines.push(Line::from("该日期没有命令记录。"));
        }
    }

    let title = match &app.cmd_day_filter {
        None => format!(
            " 命令历史（按天 · {} 条 · 新→旧）  d=选择日期  g/G 跳转  ↑↓/jk 滚动 ",
            s.commands.len()
        ),
        Some(day) => format!(
            " 命令历史（仅 {} · {} 条）  d=选择日期  a=显示全部  ↑↓/jk 滚动 ",
            day,
            matched
        ),
    };
    let block = Block::default().borders(Borders::ALL).border_type(BorderType::Rounded).title(title);
    let inner = block.inner(area);
    let visible = inner.height as usize;
    let max_scroll = lines.len().saturating_sub(visible);
    app.cmds_scroll = app.cmds_scroll.min(max_scroll);
    frame.render_widget(
        Paragraph::new(lines)
            .block(block)
            .scroll((app.cmds_scroll as u16, 0)),
        area,
    );
}

// ---------------------------------------------------------------------------
// Help overlay
// ---------------------------------------------------------------------------

fn draw_help(frame: &mut ratatui::Frame<'_>, area: Rect) {
    let lines = vec![
        Line::from(Span::styled(
            "键盘快捷键",
            Style::default().fg(MAC_YELLOW).add_modifier(Modifier::BOLD),
        )),
        Line::from(""),
        Line::from(vec![key("q / Esc / Ctrl-C"), Span::raw("  退出")]),
        Line::from(vec![key("Tab / ← → / 1-0"), Span::raw("  切换页面")]),
        Line::from(vec![key("?"), Span::raw("  显示 / 隐藏帮助")]),
        Line::from(vec![key("↑ ↓ / j k"), Span::raw("  滚动 / 移动选中项")]),
        Line::from(vec![key("PgUp / PgDn / Home / End"), Span::raw("  翻页 / 跳转")]),
        Line::from(vec![key("g / G"), Span::raw("  跳转到开头 / 结尾")]),
        Line::from(vec![key("Enter"), Span::raw("  打开选中项详情")]),
        Line::from(vec![key("进程/服务/日志页 / 或 f"), Span::raw("  搜索过滤当前列表")]),
        Line::from(vec![key("命令/日志页 d"), Span::raw("  按日期筛选 / 选择删除日期")]),
        Line::from(vec![key("日期弹窗 x"), Span::raw("  删除选中日期（需确认）")]),
        Line::from(vec![key("进程页 c / m / p / n"), Span::raw("  按 CPU / 内存 / PID / 名称 排序")]),
        Line::from(vec![key("进程详情 s / r"), Span::raw("  发送信号 / 调整 nice 优先级")]),
        Line::from(vec![key("进程页 x / X"), Span::raw("  一键 SIGTERM / SIGKILL")]),
        Line::from(vec![key("服务页 t / s / r / e / d"), Span::raw("  启动/停止/重启/启用/禁用")]),
        Line::from(vec![key("网络页 e"), Span::raw("  编辑网络配置（需 sudo）")]),
        Line::from(vec![key("网络页 空格"), Span::raw("  切换接口/端口焦点，↑↓ 选择")]),
    ];
    let h = lines.len() as u16 + 2;
    let popup = centered_rect(60, h, area);
    frame.render_widget(Clear, popup);
    frame.render_widget(
        Paragraph::new(lines)
            .block(
                Block::default()
                    .borders(Borders::ALL).border_type(BorderType::Rounded)
                    .title(" 帮助 ")
                    .border_style(Style::default().fg(MAC_YELLOW)),
            )
            .alignment(Alignment::Left),
        popup,
    );
}

// ---------------------------------------------------------------------------
// Input prompt + detail popups
// ---------------------------------------------------------------------------

fn input_prompt_line(app: &App) -> Line<'static> {
    match app.input {
        InputMode::Search => {
            let label = match app.tab {
                Tab::Processes => " 搜索进程: ",
                Tab::Logs => " 搜索日志: ",
                _ => " 搜索服务: ",
            };
            Line::from(vec![
                Span::styled(label, Style::default().fg(MAC_YELLOW)),
                Span::raw(app.input_buf.clone()),
                Span::raw("   (Enter 确认 / Esc 取消)"),
            ])
        }
        InputMode::KillSignal => Line::from(vec![
            Span::styled(" 发送信号 (默认 15=SIGTERM): ", Style::default().fg(MAC_YELLOW)),
            Span::raw(app.input_buf.clone()),
            Span::raw("   (Enter 发送 / Esc 取消)"),
        ]),
        InputMode::Renice => Line::from(vec![
            Span::styled(" 调整 nice 优先级 (-20..19): ", Style::default().fg(MAC_YELLOW)),
            Span::raw(app.input_buf.clone()),
            Span::raw("   (Enter 确认 / Esc 取消)"),
        ]),
        InputMode::NetField => {
            let label = match app.net_field {
                1 => " 编辑地址: ",
                2 => " 编辑网关: ",
                3 => " 编辑DNS: ",
                _ => " 编辑: ",
            };
            Line::from(vec![
                Span::styled(label, Style::default().fg(MAC_YELLOW)),
                Span::raw(app.input_buf.clone()),
                Span::raw("   (Enter 确认 / Esc 取消)"),
            ])
        }
        InputMode::None => Line::from(""),
    }
}

fn draw_popup(frame: &mut ratatui::Frame<'_>, area: Rect, app: &App) {
    match &app.popup {
        Popup::Service { .. } => draw_service_popup(frame, area, app),
        Popup::Process { .. } => draw_process_popup(frame, area, app),
        Popup::NetEdit { .. } => draw_net_edit_popup(frame, area, app),
        Popup::DayPicker { .. } => draw_day_picker_popup(frame, area, app),
        Popup::None => {}
    }
}

fn draw_day_picker_popup(frame: &mut ratatui::Frame<'_>, area: Rect, app: &App) {
    let Popup::DayPicker {
        days,
        selected,
        kind,
        confirm,
        result,
    } = &app.popup
    else {
        return;
    };

    if let Some(msg) = result {
        let color = if msg.starts_with("已") {
            MAC_GREEN
        } else {
            MAC_RED
        };
        let block = Block::default()
            .borders(Borders::ALL).border_type(BorderType::Rounded)
            .title(" 操作结果 ")
            .border_style(Style::default().fg(color));
        let lines = vec![
            Line::from(Span::styled(
                msg.clone(),
                Style::default().fg(color).add_modifier(Modifier::BOLD),
            )),
            Line::from(""),
            Line::from(Span::styled(
                "Esc / q 关闭",
                Style::default().fg(MAC_DIM),
            )),
        ];
        let popup_area = centered_rect(54, 5.min(area.height), area);
        frame.render_widget(Clear, popup_area);
        frame.render_widget(Paragraph::new(lines).block(block), popup_area);
        return;
    }

    if *confirm {
        let is_logs = *kind == DayPickerKind::Logs;
        let (day, n) = match days.get(*selected) {
            Some((d, n)) => (d.clone(), *n),
            None => return,
        };
        let mut lines = vec![Line::from(Span::styled(
            format!("确认删除 {} 的 {} 条记录？", day, n),
            Style::default().fg(MAC_RED).add_modifier(Modifier::BOLD),
        ))];
        lines.push(Line::from(Span::styled(
            if is_logs {
                "将删除该天及更早的日志（不可恢复，需 sudo）"
            } else {
                "将永久改写 shell 历史文件（不可恢复）"
            },
            Style::default().fg(MAC_YELLOW),
        )));
        lines.push(Line::from(""));
        lines.push(Line::from(vec![
            Span::styled(" y", Style::default().fg(MAC_GREEN)),
            Span::raw(" 确认    "),
            Span::styled("n", Style::default().fg(MAC_RED)),
            Span::raw(" 取消"),
        ]));
        let block = Block::default()
            .borders(Borders::ALL).border_type(BorderType::Rounded)
            .title(" 确认删除 ")
            .border_style(Style::default().fg(MAC_RED));
        let popup_area = centered_rect(54, 6.min(area.height), area);
        frame.render_widget(Clear, popup_area);
        frame.render_widget(Paragraph::new(lines).block(block), popup_area);
        return;
    }

    let mut lines: Vec<Line> = Vec::new();
    if days.is_empty() {
        lines.push(Line::from(if *kind == DayPickerKind::Logs {
            "未读取到日志。"
        } else {
            "未读取到命令历史。"
        }));
    } else {
        for (i, (d, n)) in days.iter().enumerate() {
            let style = if i == *selected {
                Style::default().bg(MAC_BLUE).fg(MAC_WHITE)
            } else {
                Style::default().fg(MAC_WHITE)
            };
            lines.push(Line::from(Span::styled(
                format!(
                    "{}{} ({} 条)",
                    if i == *selected { "◀ " } else { "  " },
                    d,
                    n
                ),
                style,
            )));
        }
    }

    let title = if *kind == DayPickerKind::Logs {
        format!(
            " 选择日志日期（{} 天）  x 删除  Esc 取消 ",
            days.len()
        )
    } else {
        format!(
            " 选择日期（{} 天）  Enter 筛选  a 全部  x 删除  Esc 取消 ",
            days.len()
        )
    };
    let block = Block::default()
        .borders(Borders::ALL).border_type(BorderType::Rounded)
        .title(title)
        .border_style(Style::default().fg(MAC_BLUE));
    let h = (days.len() as u16 + 2).min(area.height);
    let popup_area = centered_rect(46, h, area);
    let inner = block.inner(popup_area);
    let visible = inner.height as usize;
    let eff_scroll = if days.len() > visible {
        selected
            .saturating_sub(visible / 2)
            .min(days.len() - visible)
    } else {
        0
    };
    let shown: Vec<Line> = lines.into_iter().skip(eff_scroll).take(visible).collect();
    frame.render_widget(Clear, popup_area);
    frame.render_widget(Paragraph::new(shown).block(block), popup_area);
}

fn draw_service_popup(frame: &mut ratatui::Frame<'_>, area: Rect, app: &App) {
    let Popup::Service {
        unit,
        load,
        active,
        sub,
        enabled,
        description,
        journal,
        scroll,
    } = &app.popup
    else {
        return;
    };

    let mut lines: Vec<Line> = vec![
        Line::from(vec![
            Span::styled(" 单元: ", Style::default().fg(MAC_GRAY)),
            Span::styled(
                unit.clone(),
                Style::default().fg(MAC_BLUE).add_modifier(Modifier::BOLD),
            ),
        ]),
        Line::from(vec![
            Span::styled(
                format!(" 状态: {} / {}   自启: {}   加载: {}", active, sub, enabled, load),
                Style::default().fg(active_color(active)),
            ),
        ]),
        Line::from(vec![
            Span::styled(" 描述: ", Style::default().fg(MAC_GRAY)),
            Span::raw(description.clone()),
        ]),
        Line::from(""),
        Line::from(Span::styled(
            " ── journal 日志 (↑↓/jk 滚动, Esc 关闭) ── ",
            Style::default().fg(MAC_YELLOW),
        )),
    ];
    for l in journal.lines() {
        lines.push(Line::from(l.to_string()));
    }

    let block = Block::default()
        .borders(Borders::ALL).border_type(BorderType::Rounded)
        .title(format!(" 服务详情: {} ", unit))
        .border_style(Style::default().fg(MAC_BLUE));
    let popup_area = centered_rect(92, area.height.saturating_sub(2), area);
    let inner = block.inner(popup_area);
    let visible = inner.height as usize;
    let eff_scroll = (*scroll).min(lines.len().saturating_sub(visible));
    let shown: Vec<Line> = lines.into_iter().skip(eff_scroll).take(visible).collect();

    frame.render_widget(Clear, popup_area);
    frame.render_widget(Paragraph::new(shown).block(block), popup_area);
}

fn draw_process_popup(frame: &mut ratatui::Frame<'_>, area: Rect, app: &App) {
    let Popup::Process {
        pid,
        name,
        user,
        state,
        cpu_pct,
        rss,
        threads,
        detail,
        scroll,
    } = &app.popup
    else {
        return;
    };

    let mut lines: Vec<Line> = vec![
        Line::from(vec![
            Span::styled(" 进程: ", Style::default().fg(MAC_GRAY)),
            Span::styled(
                format!("{} (PID {})", name, pid),
                Style::default().fg(MAC_BLUE).add_modifier(Modifier::BOLD),
            ),
        ]),
        Line::from(vec![
            Span::styled(
                format!(" 用户: {}   状态: {}   线程: {}", user, state, threads),
                Style::default().fg(MAC_GRAY),
            ),
            Span::styled(
                format!(
                    "   CPU: {:.1}%   内存: {}",
                    cpu_pct,
                    fmt_bytes(*rss)
                ),
                Style::default().fg(MAC_YELLOW),
            ),
        ]),
        Line::from(""),
        Line::from(Span::styled(
            " ── 进程详情 (↑↓/jk 滚动, s=发信号, r=renice, Esc 关闭) ── ",
            Style::default().fg(MAC_YELLOW),
        )),
    ];
    for l in detail.lines() {
        lines.push(Line::from(l.to_string()));
    }

    let block = Block::default()
        .borders(Borders::ALL).border_type(BorderType::Rounded)
        .title(format!(" 进程详情: {} ", name))
        .border_style(Style::default().fg(MAC_BLUE));
    let popup_area = centered_rect(92, area.height.saturating_sub(2), area);
    let inner = block.inner(popup_area);
    let visible = inner.height as usize;
    let eff_scroll = (*scroll).min(lines.len().saturating_sub(visible));
    let shown: Vec<Line> = lines.into_iter().skip(eff_scroll).take(visible).collect();

    frame.render_widget(Clear, popup_area);
    frame.render_widget(Paragraph::new(shown).block(block), popup_area);
}

fn net_field_row(
    label: &'static str,
    value: String,
    idx: usize,
    selected_idx: usize,
    editing: bool,
) -> Line<'static> {
    let selected = idx == selected_idx && !editing;
    let style = if selected {
        Style::default().bg(MAC_BLUE).fg(MAC_WHITE)
    } else {
        Style::default().fg(MAC_WHITE)
    };
    Line::from(vec![
        Span::styled(format!(" {label} "), style),
        Span::styled(if value.is_empty() { "—".to_string() } else { value }, style),
        if selected {
            Span::styled(" ◀", style)
        } else {
            Span::raw("")
        },
    ])
}

fn draw_net_edit_popup(frame: &mut ratatui::Frame<'_>, area: Rect, app: &App) {
    let Popup::NetEdit {
        iface,
        con,
        method,
        addresses,
        gateway,
        dns,
        msg,
    } = &app.popup
    else {
        return;
    };
    let editing = app.input == InputMode::NetField;

    let method_label = if method == "manual" {
        "manual (静态)"
    } else if method == "auto" {
        "auto (DHCP)"
    } else {
        method.as_str()
    };

    let gray = Style::default().fg(MAC_GRAY);
    let mut lines: Vec<Line> = vec![
        Line::from(vec![
            Span::styled(" 接口: ", gray),
            Span::styled(
                iface.clone(),
                Style::default().fg(MAC_BLUE).add_modifier(Modifier::BOLD),
            ),
            Span::styled("   连接: ", gray),
            Span::styled(con.clone(), Style::default().fg(MAC_BLUE)),
        ]),
        Line::from(""),
        Line::from(Span::styled(
            " 选中字段后回车编辑；方式字段回车切换；a 应用；Esc 关闭 ",
            Style::default().fg(MAC_YELLOW),
        )),
        Line::from(""),
        net_field_row("方式", method_label.to_string(), 0, app.net_field, editing),
        net_field_row("地址", addresses.clone(), 1, app.net_field, editing),
        net_field_row("网关", gateway.clone(), 2, app.net_field, editing),
        net_field_row("DNS ", dns.clone(), 3, app.net_field, editing),
    ];
    if let Some(m) = msg {
        lines.push(Line::from(""));
        let color = if m.starts_with("应用失败") {
            MAC_RED
        } else {
            MAC_GREEN
        };
        lines.push(Line::from(Span::styled(
            format!(" {m}"),
            Style::default().fg(color),
        )));
    }
    if editing {
        lines.push(Line::from(""));
        lines.push(Line::from(vec![
            Span::styled(" 输入: ", Style::default().fg(MAC_YELLOW)),
            Span::raw(app.input_buf.clone()),
        ]));
    }

    let block = Block::default()
        .borders(Borders::ALL).border_type(BorderType::Rounded)
        .title(format!(" 编辑网络: {} ", iface))
        .border_style(Style::default().fg(MAC_BLUE));
    let h = (lines.len() as u16 + 2).min(area.height);
    let popup_area = centered_rect(72, h, area);
    frame.render_widget(Clear, popup_area);
    frame.render_widget(Paragraph::new(lines).block(block), popup_area);
}

// ---------------------------------------------------------------------------
// Widget builders / helpers
// ---------------------------------------------------------------------------

fn draw_history_chart(
    frame: &mut ratatui::Frame<'_>,
    area: Rect,
    title: &str,
    color: Color,
    hist: &VecDeque<f64>,
    timestamp: u64,
    fixed_max: bool,
) {
    let n = hist.len().max(1);
    let points: Vec<(f64, f64)> = hist.iter().enumerate().map(|(i, v)| (i as f64, *v)).collect();

    let data_max = hist.iter().copied().fold(0.0f64, |acc, v| acc.max(v)).max(10.0);
    let y_max = if fixed_max { 100.0 } else { (data_max * 1.15).ceil().max(10.0) };
    let y_mid = y_max / 2.0;

    let x_max = (n as f64 - 1.0).max(1.0);
    let newest = timestamp;
    let oldest = newest.saturating_sub((n as u64).saturating_sub(1));
    let mid_ts = oldest + (newest - oldest) / 2;

    let dataset = Dataset::default()
        .marker(Marker::Braille)
        .graph_type(GraphType::Line)
        .style(Style::default().fg(color))
        .data(&points);

    let chart = Chart::new(vec![dataset])
        .x_axis(
            Axis::default().bounds([0.0, x_max]).labels(vec![
                Span::raw(fmt_time(oldest)),
                Span::raw(fmt_time(mid_ts)),
                Span::raw(fmt_time(newest)),
            ]),
        )
        .y_axis(
            Axis::default().bounds([0.0, y_max]).labels(vec![
                Span::raw("0"),
                Span::raw(format!("{y_mid:.0}")),
                Span::raw(format!("{y_max:.0}")),
            ]),
        )
        .legend_position(None)
        .block(
            Block::default()
                .borders(Borders::ALL)
                .border_type(BorderType::Rounded)
                .title(title.to_string()),
        );

    frame.render_widget(chart, area);
}

fn draw_core_chart(frame: &mut ratatui::Frame<'_>, area: Rect, s: &Snapshot, title: &str) {
    let n = s.core_history.iter().map(|h| h.len()).max().unwrap_or(0).max(1);

    let points: Vec<Vec<(f64, f64)>> = s
        .core_history
        .iter()
        .map(|h| h.iter().enumerate().map(|(j, v)| (j as f64, *v)).collect())
        .collect();

    let datasets: Vec<Dataset> = points
        .iter()
        .enumerate()
        .map(|(i, pts)| {
            Dataset::default()
                .marker(Marker::Braille)
                .graph_type(GraphType::Line)
                .style(Style::default().fg(CORE_PALETTE[i % CORE_PALETTE.len()]))
                .data(pts)
        })
        .collect();

    // 自适应 y 轴上限：取历史最大值留 15% 余量，下限 25%（避免 12 条线挤在底部）
    let core_max = s
        .core_history
        .iter()
        .flat_map(|h| h.iter())
        .fold(0.0f64, |acc, v| acc.max(*v))
        .max(25.0);
    let y_max = (core_max * 1.15).ceil().max(25.0);
    let y_mid = y_max / 2.0;

    let chart = Chart::new(datasets)
        .x_axis(Axis::default().bounds([0.0, n as f64]))
        .y_axis(
            Axis::default().bounds([0.0, y_max]).labels(vec![
                Span::raw("0"),
                Span::raw(format!("{y_mid:.0}")),
                Span::raw(format!("{y_max:.0}")),
            ]),
        )
        .legend_position(None)
        .block(
            Block::default()
                .borders(Borders::ALL)
                .border_type(BorderType::Rounded)
                .title(title.to_string()),
        );

    if area.height >= 7 {
        let chunks = Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Min(5), Constraint::Length(2)])
            .split(area);
        frame.render_widget(chart, chunks[0]);
        frame.render_widget(core_legend(s, chunks[1].width), chunks[1]);
    } else {
        frame.render_widget(chart, area);
    }
}

fn core_legend(s: &Snapshot, width: u16) -> Paragraph<'static> {
    let spans: Vec<Span> = s
        .cpu_per_core
        .iter()
        .enumerate()
        .map(|(i, p)| {
            Span::styled(
                format!("{i:>2}:{p:>3.0}% "),
                Style::default().fg(CORE_PALETTE[i % CORE_PALETTE.len()]),
            )
        })
        .collect();

    // 手动按可用宽度换行（Paragraph 对单 Line 的软换行会把后半截截断），确保全部核都显示
    let max_w = (width as usize).saturating_sub(1).max(8);
    let mut lines: Vec<Line> = Vec::new();
    let mut cur: Vec<Span> = Vec::new();
    let mut cur_w = 0usize;
    for sp in spans {
        let w = sp.content.len();
        if cur_w + w > max_w && !cur.is_empty() {
            lines.push(Line::from(std::mem::take(&mut cur)));
            cur_w = 0;
        }
        cur_w += w;
        cur.push(sp);
    }
    if !cur.is_empty() {
        lines.push(Line::from(cur));
    }
    if lines.is_empty() {
        lines.push(Line::from(""));
    }
    Paragraph::new(lines)
}

fn temp_lines(s: &Snapshot) -> Vec<Line<'static>> {
    if s.temps.is_empty() {
        return vec![Line::from("无传感器数据")];
    }
    s.temps
        .iter()
        .map(|t| {
            Line::from(vec![
                Span::styled(format!("{:<22} ", t.label), Style::default().fg(MAC_GRAY)),
                Span::styled(fmt_temp(t.millideg), Style::default().fg(temp_color(t.millideg))),
            ])
        })
        .collect()
}

fn key(s: &'static str) -> Span<'static> {
    Span::styled(s, Style::default().fg(MAC_BLUE))
}

fn centered_rect(width_pct: u16, height: u16, r: Rect) -> Rect {
    let w = ((r.width as u32 * width_pct as u32) / 100) as u16;
    let h = height.min(r.height);
    let x = r.x + r.width.saturating_sub(w) / 2;
    let y = r.y + r.height.saturating_sub(h) / 2;
    Rect::new(x, y, w, h)
}

fn header_style() -> Style {
    Style::default().fg(MAC_BLUE).add_modifier(Modifier::BOLD)
}

fn sort_label(s: ProcSort) -> &'static str {
    match s {
        ProcSort::Cpu => "CPU",
        ProcSort::Mem => "内存",
        ProcSort::Pid => "PID",
        ProcSort::Name => "名称",
    }
}

fn pct(used: u64, total: u64) -> f32 {
    if total == 0 {
        0.0
    } else {
        used as f32 / total as f32 * 100.0
    }
}

fn pct_color(p: f32) -> Color {
    if p >= 90.0 {
        MAC_RED
    } else if p >= 70.0 {
        MAC_YELLOW
    } else if p >= 50.0 {
        MAC_ORANGE
    } else {
        MAC_GREEN
    }
}

fn temp_color(md: i32) -> Color {
    let c = md as f64 / 1000.0;
    if c >= 90.0 {
        MAC_RED
    } else if c >= 80.0 {
        MAC_YELLOW
    } else if c >= 70.0 {
        MAC_ORANGE
    } else {
        MAC_GREEN
    }
}

fn state_color(c: char) -> Color {
    match c {
        'R' => MAC_GREEN,
        'D' => MAC_RED,
        'Z' => MAC_PURPLE,
        'S' | 'I' => MAC_GRAY,
        _ => MAC_WHITE,
    }
}

fn active_color(a: &str) -> Color {
    match a {
        "active" => MAC_GREEN,
        "failed" => MAC_RED,
        "activating" | "deactivating" => MAC_YELLOW,
        "inactive" => MAC_DIM,
        _ => MAC_GRAY,
    }
}

fn load_color(l: &str) -> Color {
    match l {
        "loaded" => MAC_GREEN,
        "not-found" => MAC_RED,
        _ => MAC_GRAY,
    }
}

fn enabled_color(e: &str) -> Color {
    match e {
        "enabled" => MAC_GREEN,
        "masked" => MAC_RED,
        "static" => MAC_BLUE,
        "disabled" => MAC_DIM,
        _ => MAC_GRAY,
    }
}

fn fmt_usb_speed(raw: &str) -> String {
    match raw {
        "1.5" => "1.5 Mbps (Low)".to_string(),
        "12" => "12 Mbps (Full)".to_string(),
        "480" => "480 Mbps (High)".to_string(),
        "5000" => "5 Gbps (Super)".to_string(),
        "10000" => "10 Gbps (Super+)".to_string(),
        "20000" => "20 Gbps (3.2 2x2)".to_string(),
        "25000" => "25 Gbps".to_string(),
        "" | "unknown" => "未知".to_string(),
        other => format!("{} Mbps", other),
    }
}

fn usb_speed_color(raw: &str) -> Color {
    match raw {
        "5000" => MAC_GREEN,
        "10000" => MAC_BLUE,
        "20000" | "25000" => MAC_PURPLE,
        "480" => MAC_YELLOW,
        "12" | "1.5" => MAC_DIM,
        _ => MAC_GRAY,
    }
}

fn fmt_bytes(b: u64) -> String {
    const U: [&str; 6] = ["B", "KiB", "MiB", "GiB", "TiB", "PiB"];
    let mut v = b as f64;
    let mut i = 0;
    while v >= 1024.0 && i < U.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 {
        format!("{b} B")
    } else {
        format!("{:.1} {}", v, U[i])
    }
}

fn fmt_rate(b: f64) -> String {
    const U: [&str; 6] = ["B/s", "KiB/s", "MiB/s", "GiB/s", "TiB/s", "PiB/s"];
    let mut v = b;
    let mut i = 0;
    while v >= 1024.0 && i < U.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    format!("{:>9.1} {}", v, U[i])
}

fn fmt_dur(secs: u64) -> String {
    let d = secs / 86400;
    let h = (secs % 86400) / 3600;
    let m = (secs % 3600) / 60;
    let s = secs % 60;
    if d > 0 {
        format!("{d}天{:02}时{:02}分", h, m)
    } else if h > 0 {
        format!("{h}时{:02}分{:02}秒", m, s)
    } else if m > 0 {
        format!("{m}分{:02}秒", s)
    } else {
        format!("{s}秒")
    }
}

fn fmt_temp(md: i32) -> String {
    format!("{:.1}°C", md as f64 / 1000.0)
}

fn fmt_time(secs: u64) -> String {
    unsafe {
        let t = secs as libc::time_t;
        let mut tm: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&t, &mut tm).is_null() {
            return "-".to_string();
        }
        format!("{:02}:{:02}:{:02}", tm.tm_hour, tm.tm_min, tm.tm_sec)
    }
}

fn bar_str(pct: f32, width: usize) -> String {
    let width = width.max(1);
    let filled = ((pct.clamp(0.0, 100.0) / 100.0) * width as f32).round() as usize;
    let filled = filled.min(width);
    format!(
        "{}{} {:5.1}%",
        "█".repeat(filled),
        "░".repeat(width - filled),
        pct
    )
}
