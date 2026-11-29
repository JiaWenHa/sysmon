//! Shared snapshot model + the background collector thread that produces it.

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::collect;

#[derive(Clone, Default)]
pub struct MemStats {
    pub total: u64,
    pub used: u64,
    pub available: u64,
    pub free: u64,
    pub buffers: u64,
    pub cached: u64,
}

#[derive(Clone, Default)]
pub struct SwapStats {
    pub total: u64,
    pub used: u64,
    pub free: u64,
}

#[derive(Clone)]
pub struct TempSensor {
    pub label: String,
    pub millideg: i32,
}

#[derive(Clone)]
pub struct ProcInfo {
    pub pid: i32,
    pub name: String,
    pub user: String,
    pub state: char,
    pub cpu_pct: f32,
    pub rss: u64,
    pub threads: u64,
}

#[derive(Clone)]
pub struct ServiceInfo {
    pub unit: String,
    pub load: String,
    pub active: String,
    pub sub: String,
    pub description: String,
    pub enabled: String,
}

#[derive(Clone)]
pub struct DiskInfo {
    pub mount: String,
    pub fs: String,
    pub total: u64,
    pub used: u64,
    pub avail: u64,
    pub used_pct: f32,
}

#[derive(Clone)]
pub struct DiskIo {
    pub name: String,
    pub read_bytes_s: f64,
    pub write_bytes_s: f64,
}

#[derive(Clone)]
pub struct NetInfo {
    pub iface: String,
    pub ip: String,
    pub rx_bytes_s: f64,
    pub tx_bytes_s: f64,
    pub rx_total: u64,
    pub tx_total: u64,
    pub rx_errors: u64,
    pub tx_errors: u64,
}

#[derive(Clone)]
pub struct UsbDevice {
    pub bus: u32,
    pub dev: u32,
    pub port: String,
    pub speed: String,
    pub vendor: String,
    pub product_id: String,
    pub manufacturer: String,
    pub product: String,
    pub max_power: String,
}

#[derive(Clone)]
pub struct UsbRate {
    pub bus: u32,
    pub dev: u32,
    pub rx_bytes_s: f64,
    pub tx_bytes_s: f64,
}

#[derive(Clone)]
pub struct LogEntry {
    pub day: String,
    pub time: String,
    pub unit: String,
    pub message: String,
}

#[derive(Clone)]
pub struct CmdEntry {
    pub day: String,
    pub time: String,
    pub user: String,
    pub command: String,
}

#[derive(Clone)]
pub struct PortInfo {
    pub proto: String,
    pub local: String,
    pub pid: i32,
    pub process: String,
}

#[derive(Clone, Default)]
pub struct Snapshot {
    pub hostname: String,
    pub kernel: String,
    pub os: String,
    pub uptime_secs: u64,
    pub timestamp: u64,
    pub loadavg: [f64; 3],

    pub cpu_total: f32,
    pub cpu_per_core: Vec<f32>,
    pub cpu_freq: Vec<f64>,
    pub cpu_history: VecDeque<f64>,
    pub core_history: Vec<VecDeque<f64>>,

    pub mem: MemStats,
    pub swap: SwapStats,
    pub mem_history: VecDeque<f64>,

    pub temps: Vec<TempSensor>,
    pub processes: Vec<ProcInfo>,
    pub services: Vec<ServiceInfo>,
    pub disks: Vec<DiskInfo>,
    pub disk_io: Vec<DiskIo>,
    pub net: Vec<NetInfo>,
    pub usb: Vec<UsbDevice>,
    pub usb_rate: Vec<UsbRate>,
    pub usbmon_ok: bool,

    pub logs: Vec<LogEntry>,
    pub commands: Vec<CmdEntry>,
    pub ports: Vec<PortInfo>,
}

const HISTORY_LEN: usize = 120;
const SERVICE_INTERVAL: u64 = 20; // seconds
const DISK_INTERVAL: u64 = 10; // seconds
const PASSWD_INTERVAL: u64 = 60; // seconds
const USB_INTERVAL: u64 = 5; // seconds
const LOG_INTERVAL: u64 = 10; // seconds
const CMD_INTERVAL: u64 = 30; // seconds
const NET_IP_INTERVAL: u64 = 30; // seconds
const PORT_INTERVAL: u64 = 10; // seconds

pub fn run_collector(
    shared: Arc<RwLock<Snapshot>>,
    usbmon: Arc<collect::UsbMonStats>,
    usbmon_avail: Arc<AtomicBool>,
    force_logs: Arc<AtomicBool>,
    force_cmds: Arc<AtomicBool>,
) {
    let mut c = Collector::new(usbmon, usbmon_avail, force_logs, force_cmds);
    loop {
        let snap = c.collect();
        if let Ok(mut w) = shared.write() {
            *w = snap;
        }
        // One-second cadence: rate fields below are per-second deltas.
        std::thread::sleep(std::time::Duration::from_millis(1000));
    }
}

struct Collector {
    hostname: String,
    kernel: String,
    os: String,

    prev_total: u64,
    prev_idle: u64,
    prev_core: Vec<(u64, u64)>,
    cpu_delta: f64,

    prev_proc: HashMap<i32, u64>,
    page_size: u64,
    uid_cache: HashMap<u32, String>,
    uid_cache_at: u64,

    prev_net: HashMap<String, (u64, u64)>,
    prev_disk: HashMap<String, (u64, u64)>,
    net_ip_at: u64,
    last_net_ip: HashMap<String, String>,

    cpu_history: VecDeque<f64>,
    core_history: Vec<VecDeque<f64>>,
    mem_history: VecDeque<f64>,

    service_at: u64,
    last_services: Vec<ServiceInfo>,
    disk_at: u64,
    last_disks: Vec<DiskInfo>,
    usb_at: u64,
    last_usb: Vec<UsbDevice>,
    log_at: u64,
    last_logs: Vec<LogEntry>,
    cmd_at: u64,
    last_cmds: Vec<CmdEntry>,
    port_at: u64,
    last_ports: Vec<PortInfo>,
    usbmon: Arc<collect::UsbMonStats>,
    usbmon_avail: Arc<AtomicBool>,
    force_logs: Arc<AtomicBool>,
    force_cmds: Arc<AtomicBool>,
    usbmon_seen: bool,
    prev_usb_rx: HashMap<(u32, u32), u64>,
    prev_usb_tx: HashMap<(u32, u32), u64>,
}

impl Collector {
    fn new(
        usbmon: Arc<collect::UsbMonStats>,
        usbmon_avail: Arc<AtomicBool>,
        force_logs: Arc<AtomicBool>,
        force_cmds: Arc<AtomicBool>,
    ) -> Self {
        let page_size = unsafe { libc::sysconf(libc::_SC_PAGESIZE) }.max(1) as u64;
        Collector {
            hostname: collect::hostname(),
            kernel: collect::kernel(),
            os: collect::os_release(),
            prev_total: 0,
            prev_idle: 0,
            prev_core: Vec::new(),
            cpu_delta: 0.0,
            prev_proc: HashMap::new(),
            page_size,
            uid_cache: HashMap::new(),
            uid_cache_at: 0,
            prev_net: HashMap::new(),
            prev_disk: HashMap::new(),
            net_ip_at: 0,
            last_net_ip: HashMap::new(),
            cpu_history: VecDeque::new(),
            core_history: Vec::new(),
            mem_history: VecDeque::new(),
            service_at: 0,
            last_services: Vec::new(),
            disk_at: 0,
            last_disks: Vec::new(),
            usb_at: 0,
            last_usb: Vec::new(),
            log_at: 0,
            last_logs: Vec::new(),
            cmd_at: 0,
            last_cmds: Vec::new(),
            port_at: 0,
            last_ports: Vec::new(),
            usbmon,
            usbmon_avail,
            force_logs,
            force_cmds,
            usbmon_seen: false,
            prev_usb_rx: HashMap::new(),
            prev_usb_tx: HashMap::new(),
        }
    }

    fn collect(&mut self) -> Snapshot {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();

        let mut snap = Snapshot {
            hostname: self.hostname.clone(),
            kernel: self.kernel.clone(),
            os: self.os.clone(),
            timestamp: now,
            ..Default::default()
        };
        snap.uptime_secs = collect::uptime_secs();
        snap.loadavg = collect::loadavg();

        self.collect_cpu(&mut snap);
        snap.cpu_freq = collect::read_cpu_freq_mhz();

        self.collect_memory(&mut snap);
        snap.temps = collect::read_temps()
            .into_iter()
            .map(|(label, millideg)| TempSensor { label, millideg })
            .collect();

        self.collect_processes(&mut snap, now);
        self.collect_services(&mut snap, now);
        self.collect_disks(&mut snap, now);
        self.collect_io(&mut snap, now);
        self.collect_usb(&mut snap, now);
        self.collect_logs(&mut snap, now);
        self.collect_commands(&mut snap, now);
        self.collect_ports(&mut snap, now);

        snap
    }

    fn collect_cpu(&mut self, snap: &mut Snapshot) {
        let ct = collect::read_cpu_times();
        if self.prev_total > 0 {
            let dt = ct.total.saturating_sub(self.prev_total) as f64;
            let di = ct.idle.saturating_sub(self.prev_idle) as f64;
            if dt > 0.0 {
                snap.cpu_total = ((1.0 - di / dt) * 100.0).clamp(0.0, 100.0) as f32;
            }
            self.cpu_delta = dt;
        }
        snap.cpu_per_core = ct
            .per_core
            .iter()
            .enumerate()
            .map(|(i, (t, id))| {
                if let Some((pt, pid)) = self.prev_core.get(i) {
                    let dt = t.saturating_sub(*pt) as f64;
                    let di = id.saturating_sub(*pid) as f64;
                    if dt > 0.0 {
                        ((1.0 - di / dt) * 100.0).clamp(0.0, 100.0) as f32
                    } else {
                        0.0
                    }
                } else {
                    0.0
                }
            })
            .collect();
        self.prev_total = ct.total;
        self.prev_idle = ct.idle;
        self.prev_core = ct.per_core;

        push_history(&mut self.cpu_history, snap.cpu_total as f64);
        snap.cpu_history = self.cpu_history.clone();

        if self.core_history.len() != snap.cpu_per_core.len() {
            self.core_history = vec![VecDeque::new(); snap.cpu_per_core.len()];
        }
        for (i, v) in snap.cpu_per_core.iter().enumerate() {
            push_history(&mut self.core_history[i], *v as f64);
        }
        snap.core_history = self.core_history.clone();
    }

    fn collect_memory(&mut self, snap: &mut Snapshot) {
        let mr = collect::read_meminfo();
        snap.mem.total = mr.total;
        snap.mem.available = mr.available;
        snap.mem.free = mr.free;
        snap.mem.buffers = mr.buffers;
        snap.mem.cached = mr.cached;
        snap.mem.used = mr.total.saturating_sub(mr.available);
        snap.swap.total = mr.swap_total;
        snap.swap.free = mr.swap_free;
        snap.swap.used = mr.swap_total.saturating_sub(mr.swap_free);

        let pct = if mr.total > 0 {
            snap.mem.used as f64 / mr.total as f64 * 100.0
        } else {
            0.0
        };
        push_history(&mut self.mem_history, pct);
        snap.mem_history = self.mem_history.clone();
    }

    fn collect_processes(&mut self, snap: &mut Snapshot, now: u64) {
        if now.saturating_sub(self.uid_cache_at) >= PASSWD_INTERVAL {
            self.uid_cache = collect::load_passwd();
            self.uid_cache_at = now;
        }

        let raws = collect::read_processes();
        let mut new_prev = HashMap::with_capacity(raws.len());
        let mut procs = Vec::with_capacity(raws.len());
        for r in raws {
            let jiffies = r.utime + r.stime;
            let cpu_pct = match self.prev_proc.get(&r.pid) {
                Some(prev) if self.cpu_delta > 0.0 => {
                    let dj = jiffies.saturating_sub(*prev) as f64;
                    (dj / self.cpu_delta * 100.0).clamp(0.0, 100.0 * 64.0) as f32
                }
                _ => 0.0,
            };
            new_prev.insert(r.pid, jiffies);
            let user = self
                .uid_cache
                .get(&r.uid)
                .cloned()
                .unwrap_or_else(|| r.uid.to_string());
            procs.push(ProcInfo {
                pid: r.pid,
                name: r.name,
                user,
                state: r.state,
                cpu_pct,
                rss: r.rss_pages * self.page_size,
                threads: r.threads,
            });
        }
        self.prev_proc = new_prev;
        snap.processes = procs;
    }

    fn collect_services(&mut self, snap: &mut Snapshot, now: u64) {
        if now.saturating_sub(self.service_at) >= SERVICE_INTERVAL {
            self.last_services = collect::read_services()
                .into_iter()
                .map(
                    |(unit, load, active, sub, description, enabled)| ServiceInfo {
                        unit,
                        load,
                        active,
                        sub,
                        description,
                        enabled,
                    },
                )
                .collect();
            self.service_at = now;
        }
        snap.services = self.last_services.clone();
    }

    fn collect_disks(&mut self, snap: &mut Snapshot, now: u64) {
        if now.saturating_sub(self.disk_at) >= DISK_INTERVAL {
            self.last_disks = collect::read_mounts()
                .into_iter()
                .map(|(mount, fs, total, used, avail)| {
                    let used_pct = if total > 0 {
                        used as f32 / total as f32 * 100.0
                    } else {
                        0.0
                    };
                    DiskInfo {
                        mount,
                        fs,
                        total,
                        used,
                        avail,
                        used_pct,
                    }
                })
                .collect();
            self.disk_at = now;
        }
        snap.disks = self.last_disks.clone();
    }

    fn collect_io(&mut self, snap: &mut Snapshot, now: u64) {
        // IP addresses change rarely; refresh them on a slow cadence.
        if now.saturating_sub(self.net_ip_at) >= NET_IP_INTERVAL {
            self.last_net_ip = collect::read_net_ips().into_iter().collect();
            self.net_ip_at = now;
        }

        // Network rates (bytes/sec over the 1s window).
        let nets = collect::read_net();
        let mut net_out = Vec::with_capacity(nets.len());
        let mut new_prev_net = HashMap::with_capacity(nets.len());
        for (iface, rx, tx, rxe, txe) in nets {
            let (prx, ptx) = *self.prev_net.get(&iface).unwrap_or(&(rx, tx));
            new_prev_net.insert(iface.clone(), (rx, tx));
            net_out.push(NetInfo {
                iface: iface.clone(),
                ip: self.last_net_ip.get(&iface).cloned().unwrap_or_default(),
                rx_bytes_s: rx.saturating_sub(prx) as f64,
                tx_bytes_s: tx.saturating_sub(ptx) as f64,
                rx_total: rx,
                tx_total: tx,
                rx_errors: rxe,
                tx_errors: txe,
            });
        }
        self.prev_net = new_prev_net;
        snap.net = net_out;

        // Disk IO rates.
        let disks = collect::read_disk_io();
        let mut disk_out = Vec::with_capacity(disks.len());
        let mut new_prev_disk = HashMap::with_capacity(disks.len());
        for (name, (rd, wr)) in disks {
            let (prd, pwr) = *self.prev_disk.get(&name).unwrap_or(&(rd, wr));
            new_prev_disk.insert(name.clone(), (rd, wr));
            disk_out.push(DiskIo {
                name,
                read_bytes_s: rd.saturating_sub(prd).saturating_mul(512) as f64,
                write_bytes_s: wr.saturating_sub(pwr).saturating_mul(512) as f64,
            });
        }
        self.prev_disk = new_prev_disk;
        snap.disk_io = disk_out;
    }

    fn collect_usb(&mut self, snap: &mut Snapshot, now: u64) {
        if now.saturating_sub(self.usb_at) >= USB_INTERVAL {
            self.last_usb = collect::read_usb_devices()
                .into_iter()
                .map(|u| UsbDevice {
                    bus: u.bus,
                    dev: u.dev,
                    port: u.port,
                    speed: u.speed,
                    vendor: u.vendor,
                    product_id: u.product_id,
                    manufacturer: u.manufacturer,
                    product: u.product,
                    max_power: u.max_power,
                })
                .collect();
            self.usb_at = now;
        }
        snap.usb = self.last_usb.clone();

        // Real-time throughput via usbmon (per-device, per-second delta).
        let avail = self.usbmon_avail.load(Ordering::SeqCst);
        snap.usbmon_ok = avail;
        snap.usb_rate = if avail {
            let counters = match self.usbmon.counters.lock() {
                Ok(c) => c,
                Err(poisoned) => poisoned.into_inner(),
            };
            if !self.usbmon_seen {
                // First sample: record baseline totals only (no rate yet).
                self.prev_usb_rx = counters
                    .iter()
                    .map(|(k, (rx, _))| (*k, *rx))
                    .collect();
                self.prev_usb_tx = counters
                    .iter()
                    .map(|(k, (_, tx))| (*k, *tx))
                    .collect();
                self.usbmon_seen = true;
                Vec::new()
            } else {
                let mut rates = Vec::with_capacity(counters.len());
                let mut new_rx = HashMap::with_capacity(counters.len());
                let mut new_tx = HashMap::with_capacity(counters.len());
                for (k, (rx, tx)) in counters.iter() {
                    let prx = *self.prev_usb_rx.get(k).unwrap_or(&0);
                    let ptx = *self.prev_usb_tx.get(k).unwrap_or(&0);
                    rates.push(UsbRate {
                        bus: k.0,
                        dev: k.1,
                        rx_bytes_s: rx.saturating_sub(prx) as f64,
                        tx_bytes_s: tx.saturating_sub(ptx) as f64,
                    });
                    new_rx.insert(*k, *rx);
                    new_tx.insert(*k, *tx);
                }
                self.prev_usb_rx = new_rx;
                self.prev_usb_tx = new_tx;
                rates
            }
        } else {
            Vec::new()
        };
    }

    fn collect_logs(&mut self, snap: &mut Snapshot, now: u64) {
        if now.saturating_sub(self.log_at) >= LOG_INTERVAL
            || self.force_logs.swap(false, Ordering::SeqCst)
        {
            self.last_logs = collect::read_journal_logs()
                .into_iter()
                .map(|(day, time, unit, message)| LogEntry {
                    day,
                    time,
                    unit,
                    message,
                })
                .collect();
            self.log_at = now;
        }
        snap.logs = self.last_logs.clone();
    }

    fn collect_commands(&mut self, snap: &mut Snapshot, now: u64) {
        if now.saturating_sub(self.cmd_at) >= CMD_INTERVAL
            || self.force_cmds.swap(false, Ordering::SeqCst)
        {
            self.last_cmds = collect::read_shell_history()
                .into_iter()
                .map(|(day, time, user, command)| CmdEntry {
                    day,
                    time,
                    user,
                    command,
                })
                .collect();
            self.cmd_at = now;
        }
        snap.commands = self.last_cmds.clone();
    }

    fn collect_ports(&mut self, snap: &mut Snapshot, now: u64) {
        if now.saturating_sub(self.port_at) >= PORT_INTERVAL {
            self.last_ports = collect::read_open_ports()
                .into_iter()
                .map(|p| PortInfo {
                    proto: p.proto,
                    local: p.local,
                    pid: p.pid,
                    process: p.process,
                })
                .collect();
            self.port_at = now;
        }
        snap.ports = self.last_ports.clone();
    }
}

fn push_history(h: &mut VecDeque<f64>, v: f64) {
    if h.len() >= HISTORY_LEN {
        h.pop_front();
    }
    h.push_back(v);
}
