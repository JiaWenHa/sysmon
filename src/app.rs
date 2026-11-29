use std::cmp::Ordering;
use std::sync::atomic::{AtomicBool, Ordering as AtomicOrdering};
use std::sync::Arc;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use crate::snapshot::{PortInfo, ProcInfo, ServiceInfo, Snapshot};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Overview,
    Cpu,
    Memory,
    Processes,
    Services,
    Disks,
    Network,
    Usb,
    Logs,
    Commands,
}

impl Tab {
    pub const ALL: [Tab; 10] = [
        Tab::Overview,
        Tab::Cpu,
        Tab::Memory,
        Tab::Processes,
        Tab::Services,
        Tab::Disks,
        Tab::Network,
        Tab::Usb,
        Tab::Logs,
        Tab::Commands,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Tab::Overview => crate::i18n::tr("概览", "Overview"),
            Tab::Cpu => "CPU",
            Tab::Memory => crate::i18n::tr("内存", "Memory"),
            Tab::Processes => crate::i18n::tr("进程", "Processes"),
            Tab::Services => crate::i18n::tr("服务", "Services"),
            Tab::Disks => crate::i18n::tr("磁盘", "Disks"),
            Tab::Network => crate::i18n::tr("网络", "Network"),
            Tab::Usb => "USB",
            Tab::Logs => crate::i18n::tr("日志", "Logs"),
            Tab::Commands => crate::i18n::tr("命令", "Commands"),
        }
    }

    pub fn index(self) -> usize {
        match self {
            Tab::Overview => 0,
            Tab::Cpu => 1,
            Tab::Memory => 2,
            Tab::Processes => 3,
            Tab::Services => 4,
            Tab::Disks => 5,
            Tab::Network => 6,
            Tab::Usb => 7,
            Tab::Logs => 8,
            Tab::Commands => 9,
        }
    }

    fn next(self) -> Tab {
        Tab::ALL[(self.index() + 1) % Tab::ALL.len()]
    }

    fn prev(self) -> Tab {
        Tab::ALL[(self.index() + Tab::ALL.len() - 1) % Tab::ALL.len()]
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ProcSort {
    Cpu,
    Mem,
    Pid,
    Name,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum DayPickerKind {
    Commands,
    Logs,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum InputMode {
    None,
    /// Filtering the services list.
    Search,
    /// Entering a signal number for a process.
    KillSignal,
    /// Entering a nice value for a process.
    Renice,
    /// Editing a network config field.
    NetField,
}

#[derive(Clone)]
pub enum Popup {
    None,
    Service {
        unit: String,
        load: String,
        active: String,
        sub: String,
        enabled: String,
        description: String,
        journal: String,
        scroll: usize,
    },
    Process {
        pid: i32,
        name: String,
        user: String,
        state: char,
        cpu_pct: f32,
        rss: u64,
        threads: u64,
        detail: String,
        scroll: usize,
    },
    NetEdit {
        iface: String,
        con: String,
        method: String,
        addresses: String,
        gateway: String,
        dns: String,
        msg: Option<String>,
    },
    DayPicker {
        days: Vec<(String, usize)>,
        selected: usize,
        kind: DayPickerKind,
        confirm: bool,
        result: Option<String>,
    },
}

/// Sort processes by the given key and apply a case-insensitive filter on
/// name / user / pid. Shared by rendering and detail-open logic.
pub fn sorted_processes(snapshot: &Snapshot, sort: ProcSort, filter: &str) -> Vec<ProcInfo> {
    let mut procs = snapshot.processes.clone();
    match sort {
        ProcSort::Cpu => procs.sort_by(|a, b| {
            b.cpu_pct.partial_cmp(&a.cpu_pct).unwrap_or(Ordering::Equal)
        }),
        ProcSort::Mem => procs.sort_by(|a, b| b.rss.cmp(&a.rss)),
        ProcSort::Pid => procs.sort_by_key(|p| p.pid),
        ProcSort::Name => procs.sort_by(|a, b| a.name.cmp(&b.name)),
    }
    if filter.is_empty() {
        return procs;
    }
    let f = filter.to_lowercase();
    procs.into_iter()
        .filter(|p| {
            p.name.to_lowercase().contains(&f)
                || p.user.to_lowercase().contains(&f)
                || p.pid.to_string().contains(&f)
        })
        .collect()
}

/// Sort services (running first) and apply the case-insensitive filter on unit/description.
pub fn sorted_services(snapshot: &Snapshot, filter: &str) -> Vec<ServiceInfo> {
    let mut svcs = snapshot.services.clone();
    svcs.sort_by(|a, b| {
        let a_run = a.active == "active";
        let b_run = b.active == "active";
        b_run.cmp(&a_run).then_with(|| a.unit.cmp(&b.unit))
    });
    if filter.is_empty() {
        return svcs;
    }
    let f = filter.to_lowercase();
    svcs.into_iter()
        .filter(|s| {
            s.unit.to_lowercase().contains(&f) || s.description.to_lowercase().contains(&f)
        })
        .collect()
}

/// Listening ports filtered case-insensitively by proto / local address / process / pid.
pub fn filtered_ports(snapshot: &Snapshot, filter: &str) -> Vec<PortInfo> {
    if filter.is_empty() {
        return snapshot.ports.clone();
    }
    let f = filter.to_lowercase();
    snapshot
        .ports
        .iter()
        .filter(|p| {
            p.proto.to_lowercase().contains(&f)
                || p.local.to_lowercase().contains(&f)
                || p.process.to_lowercase().contains(&f)
                || p.pid.to_string().contains(&f)
        })
        .cloned()
        .collect()
}

pub struct App {
    pub tab: Tab,
    pub snapshot: Snapshot,
    pub proc_sort: ProcSort,
    pub proc_scroll: usize,
    pub svc_scroll: usize,
    pub proc_selected: usize,
    pub svc_selected: usize,
    pub show_help: bool,
    pub popup: Popup,
    pub input: InputMode,
    pub input_buf: String,
    pub svc_filter: String,
    pub proc_filter: String,
    pub kill_pid: Option<i32>,
    pub logs_scroll: usize,
    pub cmds_scroll: usize,
    pub net_selected: usize,
    pub net_field: usize,
    pub port_scroll: usize,
    pub port_filter: String,
    pub log_filter: String,
    pub cmd_day_filter: Option<String>,
    pub force_logs: Arc<AtomicBool>,
    pub force_cmds: Arc<AtomicBool>,
    pub toast: Option<(String, bool)>,
    pub toast_at: u64,
}

impl App {
    pub fn new(force_logs: Arc<AtomicBool>, force_cmds: Arc<AtomicBool>) -> Self {
        App {
            tab: Tab::Overview,
            snapshot: Snapshot::default(),
            proc_sort: ProcSort::Cpu,
            proc_scroll: 0,
            svc_scroll: 0,
            proc_selected: 0,
            svc_selected: 0,
            show_help: false,
            popup: Popup::None,
            input: InputMode::None,
            input_buf: String::new(),
            svc_filter: String::new(),
            proc_filter: String::new(),
            kill_pid: None,
            logs_scroll: 0,
            cmds_scroll: 0,
            net_selected: 0,
            net_field: 0,
            port_scroll: 0,
            port_filter: String::new(),
            log_filter: String::new(),
            cmd_day_filter: None,
            force_logs,
            force_cmds,
            toast: None,
            toast_at: 0,
        }
    }

    /// Returns true when the user asked to quit.
    pub fn handle_key(&mut self, key: &KeyEvent) -> bool {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        if ctrl && key.code == KeyCode::Char('c') {
            return true;
        }
        // Help overlay is modal: Esc / q / ? close it and return to the page
        // underneath (they must NOT quit the app here).
        if self.show_help {
            match key.code {
                KeyCode::Char('q') | KeyCode::Esc | KeyCode::Char('?') => {
                    self.show_help = false;
                }
                _ => {}
            }
            return false;
        }
        if self.input != InputMode::None {
            return self.handle_input(key);
        }
        if !matches!(self.popup, Popup::None) {
            return self.handle_popup_key(key);
        }
        match key.code {
            KeyCode::Char('q') => return true,
            KeyCode::Esc => return true,
            KeyCode::Tab => self.tab = self.tab.next(),
            KeyCode::BackTab => self.tab = self.tab.prev(),
            KeyCode::Char(']') | KeyCode::Char('}') => self.tab = self.tab.next(),
            KeyCode::Char('[') | KeyCode::Char('{') => self.tab = self.tab.prev(),
            KeyCode::Right => self.tab = self.tab.next(),
            KeyCode::Left => self.tab = self.tab.prev(),
            KeyCode::Char('?') => self.show_help = !self.show_help,
            KeyCode::Char(c) if c.is_ascii_digit() => {
                let idx = match c.to_digit(10) {
                    Some(0) => 9, // '0' selects the 10th tab
                    Some(n) => (n as usize) - 1,
                    None => usize::MAX,
                };
                if idx < Tab::ALL.len() {
                    self.tab = Tab::ALL[idx];
                }
            }
            _ => match self.tab {
                Tab::Processes => self.handle_proc_key(key),
                Tab::Services => self.handle_svc_key(key),
                Tab::Network => self.handle_net_key(key),
                Tab::Logs => self.handle_logs_key(key),
                Tab::Commands => self.handle_cmds_key(key),
                _ => {}
            },
        }
        false
    }

    fn handle_proc_key(&mut self, key: &KeyEvent) {
        match key.code {
            KeyCode::Char('c') => self.proc_sort = ProcSort::Cpu,
            KeyCode::Char('m') => self.proc_sort = ProcSort::Mem,
            KeyCode::Char('p') => self.proc_sort = ProcSort::Pid,
            KeyCode::Char('n') => self.proc_sort = ProcSort::Name,
            KeyCode::Char('/') | KeyCode::Char('f') => {
                self.input = InputMode::Search;
                self.input_buf = self.proc_filter.clone();
                self.proc_selected = 0;
                self.proc_scroll = 0;
            }
            KeyCode::Up | KeyCode::Char('k') => {
                self.proc_selected = self.proc_selected.saturating_sub(1)
            }
            KeyCode::Down | KeyCode::Char('j') => {
                self.proc_selected = self.proc_selected.saturating_add(1)
            }
            KeyCode::PageUp => self.proc_selected = self.proc_selected.saturating_sub(10),
            KeyCode::PageDown => self.proc_selected = self.proc_selected.saturating_add(10),
            KeyCode::Home | KeyCode::Char('g') => self.proc_selected = 0,
            KeyCode::End | KeyCode::Char('G') => self.proc_selected = usize::MAX,
            KeyCode::Enter => self.open_proc_detail(),
            KeyCode::Char('x') => self.kill_selected(15),
            KeyCode::Char('X') => self.kill_selected(9),
            _ => {}
        }
    }

    fn handle_svc_key(&mut self, key: &KeyEvent) {
        match key.code {
            KeyCode::Char('/') | KeyCode::Char('f') => {
                self.input = InputMode::Search;
                self.input_buf = self.svc_filter.clone();
                self.svc_selected = 0;
                self.svc_scroll = 0;
            }
            KeyCode::Up | KeyCode::Char('k') => {
                self.svc_selected = self.svc_selected.saturating_sub(1)
            }
            KeyCode::Down | KeyCode::Char('j') => {
                self.svc_selected = self.svc_selected.saturating_add(1)
            }
            KeyCode::PageUp => self.svc_selected = self.svc_selected.saturating_sub(10),
            KeyCode::PageDown => self.svc_selected = self.svc_selected.saturating_add(10),
            KeyCode::Home | KeyCode::Char('g') => self.svc_selected = 0,
            KeyCode::End | KeyCode::Char('G') => self.svc_selected = usize::MAX,
            KeyCode::Enter => self.open_svc_detail(),
            KeyCode::Char('t') => self.svc_action("start"),
            KeyCode::Char('s') => self.svc_action("stop"),
            KeyCode::Char('r') => self.svc_action("restart"),
            KeyCode::Char('e') => self.svc_action("enable"),
            KeyCode::Char('d') => self.svc_action("disable"),
            _ => {}
        }
    }

    fn handle_net_key(&mut self, key: &KeyEvent) {
        let n_if = self.snapshot.net.len();
        let n_ports = filtered_ports(&self.snapshot, &self.port_filter).len();
        let total = n_if + n_ports;
        match key.code {
            KeyCode::Char('/') | KeyCode::Char('f') => {
                // Search filters the ports list (the large, scrollable table).
                self.input = InputMode::Search;
                self.input_buf = self.port_filter.clone();
                self.net_selected = n_if.min(total.saturating_sub(1));
                self.port_scroll = 0;
            }
            KeyCode::Char('e') | KeyCode::Enter => {
                if self.net_selected < n_if {
                    self.open_net_edit();
                } else {
                    self.set_toast(crate::i18n::tr("端口无需编辑（可用 / 搜索过滤）", "Ports are read-only (use / to filter)").to_string(), false);
                }
            }
            KeyCode::Up | KeyCode::Char('k') => {
                self.net_selected = self.net_selected.saturating_sub(1);
            }
            KeyCode::Down | KeyCode::Char('j') => {
                self.net_selected = (self.net_selected + 1).min(total.saturating_sub(1));
            }
            KeyCode::PageUp => {
                self.net_selected = self.net_selected.saturating_sub(10);
            }
            KeyCode::PageDown => {
                self.net_selected = (self.net_selected + 10).min(total.saturating_sub(1));
            }
            KeyCode::Home | KeyCode::Char('g') => self.net_selected = 0,
            KeyCode::End | KeyCode::Char('G') => self.net_selected = total.saturating_sub(1),
            _ => {}
        }
    }

    fn handle_logs_key(&mut self, key: &KeyEvent) {
        match key.code {
            KeyCode::Char('d') => self.open_day_picker(),
            KeyCode::Char('/') | KeyCode::Char('f') => {
                self.input = InputMode::Search;
                self.input_buf = self.log_filter.clone();
                self.logs_scroll = 0;
            }
            KeyCode::Up | KeyCode::Char('k') => {
                self.logs_scroll = self.logs_scroll.saturating_sub(1)
            }
            KeyCode::Down | KeyCode::Char('j') => {
                self.logs_scroll = self.logs_scroll.saturating_add(1)
            }
            KeyCode::PageUp => self.logs_scroll = self.logs_scroll.saturating_sub(10),
            KeyCode::PageDown => self.logs_scroll = self.logs_scroll.saturating_add(10),
            KeyCode::Home | KeyCode::Char('g') => self.logs_scroll = 0,
            KeyCode::End | KeyCode::Char('G') => self.logs_scroll = usize::MAX,
            _ => {}
        }
    }

    fn handle_cmds_key(&mut self, key: &KeyEvent) {
        match key.code {
            KeyCode::Char('d') => self.open_day_picker(),
            KeyCode::Char('a') => {
                if self.cmd_day_filter.is_some() {
                    self.cmd_day_filter = None;
                    self.cmds_scroll = 0;
                }
            }
            KeyCode::Up | KeyCode::Char('k') => {
                self.cmds_scroll = self.cmds_scroll.saturating_sub(1)
            }
            KeyCode::Down | KeyCode::Char('j') => {
                self.cmds_scroll = self.cmds_scroll.saturating_add(1)
            }
            KeyCode::PageUp => self.cmds_scroll = self.cmds_scroll.saturating_sub(10),
            KeyCode::PageDown => self.cmds_scroll = self.cmds_scroll.saturating_add(10),
            KeyCode::Home | KeyCode::Char('g') => self.cmds_scroll = 0,
            KeyCode::End | KeyCode::Char('G') => self.cmds_scroll = usize::MAX,
            _ => {}
        }
    }

    /// Show a transient status message (green = success, red = error) in the
    /// bottom bar for the next 5 seconds.
    fn set_toast(&mut self, msg: String, is_error: bool) {
        self.toast = Some((msg, is_error));
        self.toast_at = self.snapshot.timestamp;
    }

    /// Send a signal to the process currently selected in the process list.
    fn kill_selected(&mut self, sig: i32) {
        let procs = sorted_processes(&self.snapshot, self.proc_sort, &self.proc_filter);
        let Some(p) = procs.get(self.proc_selected) else {
            self.set_toast(crate::i18n::tr("没有选中的进程", "No process selected").to_string(), true);
            return;
        };
        let pid = p.pid;
        let r = unsafe { libc::kill(pid, sig) };
        let label = if sig == 9 { "SIGKILL" } else if sig == 15 { "SIGTERM" } else { crate::i18n::tr("信号", "signal") };
        let (msg, err) = if r == 0 {
            (trf!("已向 {label} ({pid}) 发送 {sig}", "Sent {sig} to {label} ({pid})"), false)
        } else {
            let e = std::io::Error::last_os_error();
            (trf!("kill {pid} 失败: {e}", "kill {pid} failed: {e}"), true)
        };
        self.set_toast(msg, err);
    }

    /// Run a systemctl action against the currently selected service.
    fn svc_action(&mut self, action: &str) {
        let svcs = sorted_services(&self.snapshot, &self.svc_filter);
        let Some(svc) = svcs.get(self.svc_selected) else {
            self.set_toast(crate::i18n::tr("没有选中的服务", "No service selected").to_string(), true);
            return;
        };
        match crate::collect::service_action(action, &svc.unit) {
            Ok(msg) => self.set_toast(msg, false),
            Err(e) => self.set_toast(trf!("{action} {} 失败: {e}", "{action} {} failed: {e}", svc.unit), true),
        }
    }

    fn open_net_edit(&mut self) {
        let Some(iface) = self
            .snapshot
            .net
            .get(self.net_selected)
            .map(|n| n.iface.clone())
        else {
            return;
        };
        self.net_field = 0;
        match crate::collect::read_nm_connection(&iface) {
            Some(c) => {
                self.popup = Popup::NetEdit {
                    iface,
                    con: c.con,
                    method: if c.method.is_empty() {
                        "auto".to_string()
                    } else {
                        c.method
                    },
                    addresses: c.addresses,
                    gateway: c.gateway,
                    dns: c.dns,
                    msg: None,
                };
            }
            None => {
                self.popup = Popup::NetEdit {
                    iface,
                    con: String::new(),
                    method: "auto".to_string(),
                    addresses: String::new(),
                    gateway: String::new(),
                    dns: String::new(),
                    msg: Some(crate::i18n::tr("该接口不由 NetworkManager 管理，无法修改", "Not managed by NetworkManager (cannot edit)").to_string()),
                };
            }
        }
    }

    fn open_svc_detail(&mut self) {
        let svcs = sorted_services(&self.snapshot, &self.svc_filter);
        if let Some(sv) = svcs.get(self.svc_selected) {
            let unit = sv.unit.clone();
            let journal = crate::collect::read_service_journal(&unit);
            self.popup = Popup::Service {
                unit: sv.unit.clone(),
                load: sv.load.clone(),
                active: sv.active.clone(),
                sub: sv.sub.clone(),
                enabled: sv.enabled.clone(),
                description: sv.description.clone(),
                journal,
                scroll: 0,
            };
        }
    }

    fn open_proc_detail(&mut self) {
        let procs = sorted_processes(&self.snapshot, self.proc_sort, &self.proc_filter);
        if let Some(p) = procs.get(self.proc_selected) {
            let pid = p.pid;
            let detail = crate::collect::read_process_detail(pid);
            self.popup = Popup::Process {
                pid,
                name: p.name.clone(),
                user: p.user.clone(),
                state: p.state,
                cpu_pct: p.cpu_pct,
                rss: p.rss,
                threads: p.threads,
                detail,
                scroll: 0,
            };
        }
    }

    fn open_day_picker(&mut self) {
        let kind = match self.tab {
            Tab::Logs => DayPickerKind::Logs,
            _ => DayPickerKind::Commands,
        };
        let entries: Vec<String> = match kind {
            DayPickerKind::Commands => self
                .snapshot
                .commands
                .iter()
                .map(|c| c.day.clone())
                .collect(),
            DayPickerKind::Logs => self.snapshot.logs.iter().map(|l| l.day.clone()).collect(),
        };
        let mut days: Vec<(String, usize)> = Vec::new();
        for d in entries {
            match days.last_mut() {
                Some((dd, n)) if *dd == d => *n += 1,
                _ => days.push((d, 1)),
            }
        }
        let selected = match kind {
            DayPickerKind::Commands => self
                .cmd_day_filter
                .as_ref()
                .and_then(|f| days.iter().position(|(d, _)| d == f))
                .unwrap_or(0),
            DayPickerKind::Logs => 0,
        };
        self.popup = Popup::DayPicker {
            days,
            selected,
            kind,
            confirm: false,
            result: None,
        };
    }

    fn handle_day_picker_key(&mut self, key: &KeyEvent) -> bool {
        if let Popup::DayPicker { confirm: true, .. } = &self.popup {
            match key.code {
                KeyCode::Char('y') | KeyCode::Enter => self.delete_selected_day(),
                KeyCode::Char('n') | KeyCode::Esc | KeyCode::Char('q') => {
                    if let Popup::DayPicker { confirm, .. } = &mut self.popup {
                        *confirm = false;
                    }
                }
                _ => {}
            }
            return false;
        }

        let (max, kind) = match &self.popup {
            Popup::DayPicker { days, kind, .. } => (days.len().saturating_sub(1), *kind),
            _ => return false,
        };
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') => self.popup = Popup::None,
            KeyCode::Char('x') | KeyCode::Delete => {
                if let Popup::DayPicker {
                    days,
                    confirm,
                    result,
                    ..
                } = &mut self.popup
                {
                    if !days.is_empty() {
                        *confirm = true;
                        *result = None;
                    }
                }
            }
            KeyCode::Up | KeyCode::Char('k') => {
                if let Popup::DayPicker { selected, .. } = &mut self.popup {
                    *selected = selected.saturating_sub(1);
                }
            }
            KeyCode::Down | KeyCode::Char('j') => {
                if let Popup::DayPicker { selected, .. } = &mut self.popup {
                    *selected = (*selected + 1).min(max);
                }
            }
            KeyCode::PageUp => {
                if let Popup::DayPicker { selected, .. } = &mut self.popup {
                    *selected = selected.saturating_sub(10);
                }
            }
            KeyCode::PageDown => {
                if let Popup::DayPicker { selected, .. } = &mut self.popup {
                    *selected = (*selected + 10).min(max);
                }
            }
            KeyCode::Home | KeyCode::Char('g') => {
                if let Popup::DayPicker { selected, .. } = &mut self.popup {
                    *selected = 0;
                }
            }
            KeyCode::End | KeyCode::Char('G') => {
                if let Popup::DayPicker { selected, .. } = &mut self.popup {
                    *selected = max;
                }
            }
            KeyCode::Enter => {
                if kind == DayPickerKind::Commands {
                    let day = match &self.popup {
                        Popup::DayPicker { days, selected, .. } => {
                            days.get(*selected).map(|(d, _)| d.clone())
                        }
                        _ => None,
                    };
                    if let Some(d) = day {
                        self.cmd_day_filter = Some(d);
                        self.cmds_scroll = 0;
                    }
                    self.popup = Popup::None;
                }
            }
            KeyCode::Char('a') => {
                if kind == DayPickerKind::Commands {
                    self.cmd_day_filter = None;
                    self.cmds_scroll = 0;
                    self.popup = Popup::None;
                }
            }
            _ => {}
        }
        false
    }

    fn delete_selected_day(&mut self) {
        let (day, kind) = match &self.popup {
            Popup::DayPicker {
                days,
                selected,
                kind,
                ..
            } => match days.get(*selected) {
                Some((d, _)) => (d.clone(), *kind),
                None => return,
            },
            _ => return,
        };
        let msg = match kind {
            DayPickerKind::Commands => match crate::collect::delete_shell_history_day(&day) {
                Ok(n) => {
                    if self.cmd_day_filter.as_deref() == Some(day.as_str()) {
                        self.cmd_day_filter = None;
                        self.cmds_scroll = 0;
                    }
                    self.force_cmds.store(true, AtomicOrdering::SeqCst);
                    if n == 0 {
                        crate::i18n::tr("该日期没有可删除的命令记录", "No command records on this date").to_string()
                    } else {
                        trf!("已删除 {} 的 {} 条命令记录", "Deleted {}: {} command records", crate::i18n::fmt_day(&day), n)
                    }
                }
                Err(e) => trf!("删除失败: {}", "Delete failed: {}", e),
            },
            DayPickerKind::Logs => match crate::collect::delete_journal_day(&day) {
                Ok(m) => {
                    self.force_logs.store(true, AtomicOrdering::SeqCst);
                    m
                }
                Err(e) => e,
            },
        };
        if let Popup::DayPicker {
            days,
            selected,
            result,
            confirm,
            ..
        } = &mut self.popup
        {
            *result = Some(msg);
            *confirm = false;
            if let Some(idx) = days.iter().position(|(d, _)| d.as_str() == day.as_str()) {
                days.remove(idx);
                *selected = if days.is_empty() {
                    0
                } else {
                    (*selected).min(days.len() - 1)
                };
            }
        }
    }

    fn handle_popup_key(&mut self, key: &KeyEvent) -> bool {
        if matches!(self.popup, Popup::NetEdit { .. }) {
            return self.handle_net_edit_key(key);
        }
        if matches!(self.popup, Popup::DayPicker { .. }) {
            return self.handle_day_picker_key(key);
        }
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') => self.popup = Popup::None,
            KeyCode::Up | KeyCode::Char('k') => self.popup_scroll_saturating_sub(1),
            KeyCode::Down | KeyCode::Char('j') => self.popup_scroll_saturating_add(1),
            KeyCode::PageUp => self.popup_scroll_saturating_sub(10),
            KeyCode::PageDown => self.popup_scroll_saturating_add(10),
            KeyCode::Home | KeyCode::Char('g') => self.popup_scroll_to(0),
            KeyCode::End | KeyCode::Char('G') => self.popup_scroll_to(usize::MAX),
            KeyCode::Char('s') => {
                if let Popup::Process { pid, .. } = &self.popup {
                    self.kill_pid = Some(*pid);
                    self.input = InputMode::KillSignal;
                    self.input_buf = "15".to_string();
                }
            }
            KeyCode::Char('r') => {
                if let Popup::Process { pid, .. } = &self.popup {
                    self.kill_pid = Some(*pid);
                    let cur = unsafe { libc::getpriority(libc::PRIO_PROCESS, *pid as libc::id_t) };
                    self.input = InputMode::Renice;
                    self.input_buf = cur.to_string();
                }
            }
            _ => {}
        }
        false
    }

    fn handle_net_edit_key(&mut self, key: &KeyEvent) -> bool {
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') => self.popup = Popup::None,
            KeyCode::Up | KeyCode::Char('k') => {
                self.net_field = self.net_field.saturating_sub(1)
            }
            KeyCode::Down | KeyCode::Char('j') => {
                self.net_field = (self.net_field + 1).min(3)
            }
            KeyCode::Enter | KeyCode::Char(' ') => {
                if self.net_field == 0 {
                    if let Popup::NetEdit { method, .. } = &mut self.popup {
                        *method = if *method == "manual" {
                            "auto".to_string()
                        } else {
                            "manual".to_string()
                        };
                    }
                } else {
                    self.start_net_field_edit();
                }
            }
            KeyCode::Char('a') => self.apply_net_edit(),
            _ => {}
        }
        false
    }

    fn start_net_field_edit(&mut self) {
        let val = match &self.popup {
            Popup::NetEdit {
                addresses,
                gateway,
                dns,
                ..
            } => match self.net_field {
                1 => addresses.clone(),
                2 => gateway.clone(),
                3 => dns.clone(),
                _ => String::new(),
            },
            _ => String::new(),
        };
        self.input = InputMode::NetField;
        self.input_buf = val;
    }

    fn apply_net_edit(&mut self) {
        let result = match &self.popup {
            Popup::NetEdit {
                iface,
                con,
                method,
                addresses,
                gateway,
                dns,
                ..
            } => {
                if con.is_empty() {
                    Err(crate::i18n::tr("该接口不由 NetworkManager 管理，无法修改", "Not managed by NetworkManager (cannot edit)").to_string())
                } else {
                    crate::collect::apply_nm_config(iface, method, addresses, gateway, dns)
                }
            }
            _ => return,
        };
        if let Popup::NetEdit { msg, .. } = &mut self.popup {
            *msg = Some(match result {
                Ok(m) => m,
                Err(e) => trf!("应用失败: {e}", "Apply failed: {e}"),
            });
        }
    }

    fn popup_scroll_saturating_sub(&mut self, n: usize) {
        match &mut self.popup {
            Popup::Service { scroll, .. } => *scroll = scroll.saturating_sub(n),
            Popup::Process { scroll, .. } => *scroll = scroll.saturating_sub(n),
            Popup::NetEdit { .. } | Popup::DayPicker { .. } => {}
            Popup::None => {}
        }
    }

    fn popup_scroll_saturating_add(&mut self, n: usize) {
        match &mut self.popup {
            Popup::Service { scroll, .. } => *scroll = scroll.saturating_add(n),
            Popup::Process { scroll, .. } => *scroll = scroll.saturating_add(n),
            Popup::NetEdit { .. } | Popup::DayPicker { .. } => {}
            Popup::None => {}
        }
    }

    fn popup_scroll_to(&mut self, n: usize) {
        match &mut self.popup {
            Popup::Service { scroll, .. } => *scroll = n,
            Popup::Process { scroll, .. } => *scroll = n,
            Popup::NetEdit { .. } | Popup::DayPicker { .. } => {}
            Popup::None => {}
        }
    }

    fn handle_input(&mut self, key: &KeyEvent) -> bool {
        match key.code {
            KeyCode::Esc => {
                if self.input == InputMode::Search {
                    match self.tab {
                        Tab::Processes => self.proc_filter.clear(),
                        Tab::Services => self.svc_filter.clear(),
                        Tab::Logs => self.log_filter.clear(),
                        Tab::Network => self.port_filter.clear(),
                        _ => {}
                    }
                }
                self.input = InputMode::None;
                self.input_buf.clear();
            }
            KeyCode::Enter => self.commit_input(),
            KeyCode::Backspace => {
                self.input_buf.pop();
                if self.input == InputMode::Search {
                    self.sync_search_filter();
                }
            }
            KeyCode::Char(c) => match self.input {
                InputMode::Search => {
                    self.input_buf.push(c);
                    self.sync_search_filter();
                }
                InputMode::KillSignal => {
                    if c.is_ascii_digit() {
                        self.input_buf.push(c);
                    }
                }
                InputMode::Renice => {
                    if c.is_ascii_digit() || c == '-' {
                        self.input_buf.push(c);
                    }
                }
                InputMode::NetField => {
                    if c.is_ascii_alphanumeric()
                        || matches!(c, '.' | '/' | ',' | '-' | ':' | ' ')
                    {
                        self.input_buf.push(c);
                    }
                }
                InputMode::None => {}
            },
            _ => {}
        }
        false
    }

    /// Copy the in-progress search buffer into the filter of whichever list
    /// (processes or services) the search was started from, resetting its
    /// selection and scroll so the first match is always visible.
    fn sync_search_filter(&mut self) {
        match self.tab {
            Tab::Processes => {
                self.proc_filter = self.input_buf.clone();
                self.proc_selected = 0;
                self.proc_scroll = 0;
            }
            Tab::Services => {
                self.svc_filter = self.input_buf.clone();
                self.svc_selected = 0;
                self.svc_scroll = 0;
            }
            Tab::Logs => {
                self.log_filter = self.input_buf.clone();
                self.logs_scroll = 0;
            }
            Tab::Network => {
                self.port_filter = self.input_buf.clone();
                self.net_selected = self.snapshot.net.len();
                self.port_scroll = 0;
            }
            _ => {}
        }
    }

    fn commit_input(&mut self) {
        match self.input {
            InputMode::Search => {
                self.sync_search_filter();
            }
            InputMode::KillSignal => {
                if let Some(pid) = self.kill_pid {
                    if let Ok(sig) = self.input_buf.trim().parse::<i32>() {
                        if (1..=64).contains(&sig) {
                            let r = unsafe { libc::kill(pid, sig) };
                            let (msg, err) = if r == 0 {
                                (trf!("已向进程 {pid} 发送信号 {sig}", "Sent signal {sig} to process {pid}"), false)
                            } else {
                                let e = std::io::Error::last_os_error();
                                (trf!("发送信号 {sig} 到进程 {pid} 失败: {e}", "Failed to send signal {sig} to process {pid}: {e}"), true)
                            };
                            self.set_toast(msg, err);
                        }
                    }
                }
                self.popup = Popup::None;
            }
            InputMode::Renice => {
                if let Some(pid) = self.kill_pid {
                    if let Ok(nice) = self.input_buf.trim().parse::<i32>() {
                        let nice = nice.clamp(-20, 19);
                        let r =
                            unsafe { libc::setpriority(libc::PRIO_PROCESS, pid as libc::id_t, nice) };
                        let (msg, err) = if r == 0 {
                            (trf!("已调整进程 {pid} 的 nice 为 {nice}", "Set process {pid} nice to {nice}"), false)
                        } else {
                            let e = std::io::Error::last_os_error();
                            (trf!("调整进程 {pid} nice 失败: {e}", "Failed to adjust process {pid} nice: {e}"), true)
                        };
                        self.set_toast(msg, err);
                    }
                }
                self.popup = Popup::None;
            }
            InputMode::NetField => {
                let val = self.input_buf.clone();
                if let Popup::NetEdit {
                    addresses,
                    gateway,
                    dns,
                    ..
                } = &mut self.popup
                {
                    match self.net_field {
                        1 => *addresses = val,
                        2 => *gateway = val,
                        3 => *dns = val,
                        _ => {}
                    }
                }
            }
            InputMode::None => {}
        }
        self.input = InputMode::None;
        self.input_buf.clear();
    }
}
