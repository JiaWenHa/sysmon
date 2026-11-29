//! Low-level readers for Linux kernel interfaces (/proc, /sys) and systemctl.
//! Everything here is a pure, side-effect-free read; the Collector in snapshot.rs
//! keeps the state needed to turn these into deltas/rates.

use std::collections::HashMap;
use std::fs;
use std::fs::File;
use std::io::{BufRead, BufReader};
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

// ---------- CPU ----------

pub struct CpuTimes {
    /// Aggregate "cpu" line: sum of all jiffies.
    pub total: u64,
    /// Aggregate idle (idle + iowait).
    pub idle: u64,
    /// Per-core (total, idle).
    pub per_core: Vec<(u64, u64)>,
}

pub fn read_cpu_times() -> CpuTimes {
    let mut total = 0u64;
    let mut idle = 0u64;
    let mut per_core = Vec::new();
    if let Ok(s) = fs::read_to_string("/proc/stat") {
        for line in s.lines() {
            let mut it = line.split_whitespace();
            let label = it.next().unwrap_or("");
            let vals: Vec<u64> = it.map(|v| v.parse().unwrap_or(0)).collect();
            if label == "cpu" {
                total = vals.iter().sum();
                idle = vals.get(3).copied().unwrap_or(0) + vals.get(4).copied().unwrap_or(0);
            } else if let Some(cpu_n) = label.strip_prefix("cpu") {
                if !cpu_n.is_empty() && cpu_n.chars().all(|c| c.is_ascii_digit()) {
                    let t: u64 = vals.iter().sum();
                    let i = vals.get(3).copied().unwrap_or(0) + vals.get(4).copied().unwrap_or(0);
                    per_core.push((t, i));
                }
            }
        }
    }
    CpuTimes { total, idle, per_core }
}

/// Current frequency per core, in MHz. 0.0 when unknown.
pub fn read_cpu_freq_mhz() -> Vec<f64> {
    let mut out = Vec::new();
    let Ok(entries) = fs::read_dir("/sys/devices/system/cpu") else {
        return out;
    };
    let mut paths: Vec<_> = entries.filter_map(|e| e.ok()).map(|e| e.path()).collect();
    paths.sort();
    for p in paths {
        let Some(name) = p.file_name().map(|n| n.to_string_lossy().to_string()) else {
            continue;
        };
        if !(name.starts_with("cpu") && name[3..].chars().all(|c| c.is_ascii_digit())) {
            continue;
        }
        let f = p.join("cpufreq/scaling_cur_freq");
        let mhz = fs::read_to_string(&f)
            .ok()
            .and_then(|s| s.trim().parse::<f64>().ok())
            .map(|khz| khz / 1000.0)
            .unwrap_or(0.0);
        out.push(mhz);
    }
    out
}

// ---------- Memory ----------

pub struct MemRead {
    pub total: u64,
    pub available: u64,
    pub free: u64,
    pub buffers: u64,
    pub cached: u64,
    pub swap_total: u64,
    pub swap_free: u64,
}

pub fn read_meminfo() -> MemRead {
    let mut m = HashMap::new();
    if let Ok(s) = fs::read_to_string("/proc/meminfo") {
        for line in s.lines() {
            let mut it = line.split_whitespace();
            if let (Some(k), Some(v)) = (it.next(), it.next()) {
                let key = k.trim_end_matches(':');
                m.insert(key.to_string(), v.parse::<u64>().unwrap_or(0)); // value in kB
            }
        }
    }
    let get = |k: &str| m.get(k).copied().unwrap_or(0) * 1024;
    MemRead {
        total: get("MemTotal"),
        available: get("MemAvailable"),
        free: get("MemFree"),
        buffers: get("Buffers"),
        cached: get("Cached") + get("SReclaimable"),
        swap_total: get("SwapTotal"),
        swap_free: get("SwapFree"),
    }
}

// ---------- Temperature ----------

fn read_int(p: &Path) -> Option<i32> {
    fs::read_to_string(p).ok()?.trim().parse().ok()
}

/// All thermal sensors as (label, temperature in millidegrees Celsius).
pub fn read_temps() -> Vec<(String, i32)> {
    let mut out = Vec::new();

    // thermal zones (e.g. x86_pkg_temp)
    if let Ok(entries) = fs::read_dir("/sys/class/thermal") {
        for e in entries.flatten() {
            let p = e.path();
            let Some(name) = p.file_name().map(|n| n.to_string_lossy().to_string()) else {
                continue;
            };
            if !name.starts_with("thermal_zone") {
                continue;
            }
            let t = read_int(&p.join("temp")).unwrap_or(0);
            let ty = fs::read_to_string(p.join("type")).unwrap_or_default();
            let label = format!("{} ({})", ty.trim(), name);
            out.push((label, t));
        }
    }

    // hwmon sensors (e.g. coretemp per-core / package)
    if let Ok(chips) = fs::read_dir("/sys/class/hwmon") {
        for chip in chips.flatten() {
            let cp = chip.path();
            let chip_name = fs::read_to_string(cp.join("name")).unwrap_or_default();
            let chip_name = chip_name.trim().to_string();
            if let Ok(entries) = fs::read_dir(&cp) {
                for e in entries.flatten() {
                    let ep = e.path();
                    let Some(fname) = ep.file_name().map(|n| n.to_string_lossy().to_string()) else {
                        continue;
                    };
                    if fname.starts_with("temp") && fname.ends_with("_input") {
                        let t = read_int(&ep).unwrap_or(0);
                        let base = fname.trim_end_matches("_input");
                        let label = fs::read_to_string(cp.join(format!("{base}_label")))
                            .unwrap_or_default();
                        let label = label.trim().to_string();
                        let final_label = if label.is_empty() {
                            format!("{chip_name} {base}")
                        } else {
                            label
                        };
                        out.push((final_label, t));
                    }
                }
            }
        }
    }

    out
}

// ---------- Processes ----------

pub struct ProcRaw {
    pub pid: i32,
    pub uid: u32,
    pub name: String,
    pub state: char,
    pub utime: u64,
    pub stime: u64,
    pub rss_pages: u64,
    pub threads: u64,
}

pub fn read_processes() -> Vec<ProcRaw> {
    let mut out = Vec::new();
    let Ok(entries) = fs::read_dir("/proc") else {
        return out;
    };
    for e in entries.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        if !(!name.is_empty() && name.chars().all(|c| c.is_ascii_digit())) {
            continue;
        }
        let Ok(pid) = name.parse::<i32>() else { continue };
        // The owning uid of /proc/<pid> is the process's effective uid.
        let uid = e.metadata().map(|m| m.uid()).unwrap_or(0);
        let stat_path = e.path().join("stat");
        let Ok(stat) = fs::read_to_string(&stat_path) else {
            continue;
        };
        // comm is the parenthesized field and may itself contain spaces/parens.
        let Some(open) = stat.find('(') else { continue };
        let Some(close) = stat.rfind(')') else { continue };
        let comm = &stat[open + 1..close];
        let rest = &stat[close + 2..]; // skip ')' and the single space before state
        let fields: Vec<&str> = rest.split_whitespace().collect();
        // rest[0]=state(f3), rest[11]=utime(f14), rest[12]=stime(f15),
        // rest[17]=num_threads(f20), rest[21]=rss(f24)
        if fields.len() < 22 {
            continue;
        }
        let state = fields[0].chars().next().unwrap_or('?');
        let utime = fields[11].parse().unwrap_or(0);
        let stime = fields[12].parse().unwrap_or(0);
        let threads = fields[17].parse().unwrap_or(0);
        let rss = fields[21].parse().unwrap_or(0);
        out.push(ProcRaw {
            pid,
            uid,
            name: comm.to_string(),
            state,
            utime,
            stime,
            rss_pages: rss,
            threads,
        });
    }
    out
}

// ---------- systemd services ----------

pub fn read_services() -> Vec<(String, String, String, String, String, String)> {
    // (unit, load, active, sub, description, enabled)
    let mut enabled = HashMap::new();
    if let Ok(o) = Command::new("systemctl")
        .args([
            "list-unit-files",
            "--type=service",
            "--no-legend",
            "--no-pager",
            "--no-ask-password",
        ])
        .output()
    {
        if o.status.success() {
            let s = String::from_utf8_lossy(&o.stdout);
            for line in s.lines() {
                let t: Vec<&str> = line.split_whitespace().collect();
                if t.len() >= 2 {
                    enabled.insert(t[0].to_string(), t[1].to_string());
                }
            }
        }
    }

    let mut out = Vec::new();
    if let Ok(o) = Command::new("systemctl")
        .args([
            "list-units",
            "--type=service",
            "--all",
            "--no-legend",
            "--no-pager",
            "--no-ask-password",
        ])
        .output()
    {
        if o.status.success() {
            let s = String::from_utf8_lossy(&o.stdout);
            for line in s.lines() {
                let t: Vec<&str> = line.split_whitespace().collect();
                if t.len() < 4 {
                    continue;
                }
                let unit = t[0].to_string();
                let load = t[1].to_string();
                let active = t[2].to_string();
                let sub = t[3].to_string();
                let description = if t.len() > 4 { t[4..].join(" ") } else { String::new() };
                let en = enabled.get(&unit).cloned().unwrap_or_default();
                out.push((unit, load, active, sub, description, en));
            }
        }
    }
    out
}

// ---------- Disks ----------

fn unescape_mount(s: &str) -> String {
    s.replace("\\040", " ")
        .replace("\\011", "\t")
        .replace("\\012", "\n")
        .replace("\\134", "\\")
}

/// (mount, fs, total, used, avail) in bytes, for real block-device mounts only.
pub fn read_mounts() -> Vec<(String, String, u64, u64, u64)> {
    const PSEUDO: &[&str] = &[
        "proc", "sysfs", "devtmpfs", "devpts", "tmpfs", "cgroup", "cgroup2", "pstore",
        "securityfs", "debugfs", "tracefs", "fusectl", "configfs", "mqueue", "hugetlbfs",
        "overlay", "squashfs", "binfmt_misc", "rpc_pipefs", "autofs", "ramfs", "bpf",
        "nsfs", "pipefs", "sockfs", "dax", "fuse.gvfsd-fuse",
    ];
    let mut out = Vec::new();
    let Ok(s) = fs::read_to_string("/proc/mounts") else {
        return out;
    };
    for line in s.lines() {
        let f: Vec<&str> = line.split_whitespace().collect();
        if f.len() < 3 {
            continue;
        }
        let dev = f[0];
        let mount = unescape_mount(f[1]);
        let fs_type = f[2];
        if PSEUDO.contains(&fs_type) || dev.starts_with("/dev/loop") {
            continue;
        }
        let Ok(cpath) = std::ffi::CString::new(mount.as_str()) else {
            continue;
        };
        let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
        if unsafe { libc::statvfs(cpath.as_ptr(), &mut st) } != 0 {
            continue;
        }
        let frsize = st.f_frsize as u64;
        let total = st.f_blocks as u64 * frsize;
        let avail = st.f_bavail as u64 * frsize;
        let free = st.f_bfree as u64 * frsize;
        let used = total.saturating_sub(free);
        out.push((mount, fs_type.to_string(), total, used, avail));
    }
    out
}

/// Per-block-device (name, sectors_read, sectors_written). Sectors are 512 bytes.
pub fn read_disk_io() -> HashMap<String, (u64, u64)> {
    let mut out = HashMap::new();
    let Ok(entries) = fs::read_dir("/sys/block") else {
        return out;
    };
    for e in entries.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        if name.starts_with("loop") || name.starts_with("ram") || name.starts_with("zram") {
            continue;
        }
        if let Ok(s) = fs::read_to_string(e.path().join("stat")) {
            let f: Vec<&str> = s.split_whitespace().collect();
            if f.len() >= 8 {
                let rd = f[2].parse().unwrap_or(0);
                let wr = f[6].parse().unwrap_or(0);
                out.insert(name, (rd, wr));
            }
        }
    }
    out
}

// ---------- Network ----------

/// (iface, rx_bytes, tx_bytes, rx_errors, tx_errors)
pub fn read_net() -> Vec<(String, u64, u64, u64, u64)> {
    let mut out = Vec::new();
    let Ok(entries) = fs::read_dir("/sys/class/net") else {
        return out;
    };
    for e in entries.flatten() {
        let iface = e.file_name().to_string_lossy().to_string();
        if iface == "lo" {
            continue;
        }
        let stats = e.path().join("statistics");
        let read = |f: &str| {
            fs::read_to_string(stats.join(f))
                .ok()
                .and_then(|v| v.trim().parse::<u64>().ok())
                .unwrap_or(0)
        };
        out.push((
            iface,
            read("rx_bytes"),
            read("tx_bytes"),
            read("rx_errors"),
            read("tx_errors"),
        ));
    }
    out
}

/// IPv4 addresses per interface as `(iface, "addr/prefix[, addr/prefix, ...]")`,
/// sorted by interface name. Uses `ip -4 -o addr show` (iproute2, always present
/// on Ubuntu). Returns empty on any error; callers treat that as "no IP info".
pub fn read_net_ips() -> Vec<(String, String)> {
    let mut map: HashMap<String, Vec<String>> = HashMap::new();
    if let Ok(out) = Command::new("ip").args(["-4", "-o", "addr", "show"]).output() {
        if out.status.success() {
            let s = String::from_utf8_lossy(&out.stdout);
            for line in s.lines() {
                // "2: enp2s0    inet 192.168.3.68/24 brd ..."
                let f: Vec<&str> = line.split_whitespace().collect();
                if f.len() >= 4 && f[2] == "inet" {
                    map.entry(f[1].to_string())
                        .or_default()
                        .push(f[3].to_string());
                }
            }
        }
    }
    let mut out: Vec<(String, String)> = map
        .into_iter()
        .map(|(k, v)| (k, v.join(", ")))
        .collect();
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

// ---------- Listening sockets (ports in use + owning process) ----------

pub struct OpenPort {
    pub proto: String,
    pub local: String,
    pub pid: i32,
    pub process: String,
}

/// Decode a `/proc/net/{tcp,tcp6,udp,udp6}` hex address into human form.
fn decode_ip(hex: &str, is_v6: bool) -> String {
    if !is_v6 {
        let mut b = [0u8; 4];
        for i in 0..4 {
            let hi = hex.as_bytes().get(i * 2).copied().unwrap_or(b'0');
            let lo = hex.as_bytes().get(i * 2 + 1).copied().unwrap_or(b'0');
            let pair = [hi, lo];
            let s = std::str::from_utf8(&pair).unwrap_or("00");
            b[i] = u8::from_str_radix(s, 16).unwrap_or(0);
        }
        // Stored little-endian: bytes are reversed from the dotted form.
        return format!("{}.{}.{}.{}", b[3], b[2], b[1], b[0]);
    }
    let mut groups = [0u16; 8];
    for g in 0..4 {
        let chunk = &hex[g * 8..g * 8 + 8];
        let v = u32::from_str_radix(chunk, 16).unwrap_or(0);
        groups[g * 2] = (v & 0xFFFF) as u16;
        groups[g * 2 + 1] = (v >> 16) as u16;
    }
    if groups.iter().all(|&x| x == 0) {
        return "::".to_string();
    }
    let parts: Vec<String> = groups.iter().map(|g| format!("{:x}", g)).collect();
    parts.join(":")
}

/// All listening TCP/UDP sockets (world-readable from `/proc/net/*`), with the
/// owning process resolved by scanning `/proc/*/fd` for each socket's inode.
/// Process info is only resolvable for the current user's processes (or all
/// when running as root); unresolved entries get `pid == 0` / empty name.
pub fn read_open_ports() -> Vec<OpenPort> {
    // inode -> pid, and pid -> comm (process name).
    let mut inode_pid: HashMap<u64, i32> = HashMap::new();
    let mut pid_name: HashMap<i32, String> = HashMap::new();
    if let Ok(entries) = fs::read_dir("/proc") {
        for e in entries.flatten() {
            let pid: i32 = match e.file_name().to_string_lossy().parse() {
                Ok(p) => p,
                Err(_) => continue,
            };
            if let Ok(comm) = fs::read_to_string(format!("/proc/{pid}/comm")) {
                pid_name.insert(pid, comm.trim().to_string());
            }
            if let Ok(fds) = fs::read_dir(format!("/proc/{pid}/fd")) {
                for fd in fds.flatten() {
                    if let Ok(target) = fs::read_link(fd.path()) {
                        let t = target.to_string_lossy();
                        if let Some(rest) = t.strip_prefix("socket:[") {
                            if let Some(ino) = rest.strip_suffix(']') {
                                if let Ok(ino) = ino.parse::<u64>() {
                                    inode_pid.entry(ino).or_insert(pid);
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    let mut out = Vec::new();
    for (file, proto, is_v6) in [
        ("/proc/net/tcp", "TCP", false),
        ("/proc/net/tcp6", "TCP6", true),
        ("/proc/net/udp", "UDP", false),
        ("/proc/net/udp6", "UDP6", true),
    ] {
        let Ok(s) = fs::read_to_string(file) else { continue };
        for line in s.lines().skip(1) {
            let f: Vec<&str> = line.split_whitespace().collect();
            if f.len() < 10 {
                continue;
            }
            // f[1] = "0100007F:1F90" (hex addr : hex port)
            let Some((ip_hex, port_hex)) = f[1].rsplit_once(':') else { continue };
            let port = u16::from_str_radix(port_hex, 16).unwrap_or(0);
            if port == 0 {
                continue;
            }
            // TCP: only LISTEN (0A). UDP is connectionless: any bound port counts.
            let is_tcp = proto.starts_with("TCP");
            if is_tcp && f[3] != "0A" {
                continue;
            }
            let inode: u64 = f[9].parse().unwrap_or(0);
            let ip = decode_ip(ip_hex, is_v6);
            let local = if is_v6 {
                format!("[{}]:{}", ip, port)
            } else {
                format!("{}:{}", ip, port)
            };
            let (pid, process) = if inode != 0 {
                match inode_pid.get(&inode) {
                    Some(&p) => (p, pid_name.get(&p).cloned().unwrap_or_default()),
                    None => (0, String::new()),
                }
            } else {
                (0, String::new())
            };
            out.push(OpenPort {
                proto: proto.to_string(),
                local,
                pid,
                process,
            });
        }
    }
    out.sort_by(|a, b| a.proto.cmp(&b.proto).then_with(|| a.local.cmp(&b.local)));
    out
}

// ---------- USB ----------

pub struct UsbRaw {
    pub bus: u32,
    pub dev: u32,
    pub port: String,
    /// Raw `speed` sysfs value: "1.5", "12", "480", "5000", "10000",
    /// "20000", "25000", or "unknown" (negotiated link speed in Mbps).
    pub speed: String,
    pub vendor: String,
    pub product_id: String,
    pub manufacturer: String,
    pub product: String,
    pub max_power: String,
}

/// Enumerate USB devices (root hubs + devices) from /sys/bus/usb/devices.
/// Interface subdirectories (name contains ':') are skipped.
pub fn read_usb_devices() -> Vec<UsbRaw> {
    let mut out = Vec::new();
    let Ok(entries) = fs::read_dir("/sys/bus/usb/devices") else {
        return out;
    };
    for e in entries.flatten() {
        let p = e.path();
        if !p.is_dir() {
            continue;
        }
        let Some(name) = p.file_name().map(|n| n.to_string_lossy().to_string()) else {
            continue;
        };
        if name.contains(':') {
            continue;
        }
        let read_str = |f: &str| -> String {
            fs::read_to_string(p.join(f))
                .unwrap_or_default()
                .trim()
                .to_string()
        };
        let read_u32 = |f: &str| -> u32 {
            fs::read_to_string(p.join(f))
                .ok()
                .and_then(|s| s.trim().parse().ok())
                .unwrap_or(0)
        };
        out.push(UsbRaw {
            bus: read_u32("busnum"),
            dev: read_u32("devnum"),
            port: read_str("devpath"),
            speed: read_str("speed"),
            vendor: read_str("idVendor"),
            product_id: read_str("idProduct"),
            manufacturer: read_str("manufacturer"),
            product: read_str("product"),
            max_power: read_str("bMaxPower"),
        });
    }
    out.sort_by_key(|u| (u.bus, u.dev));
    out
}

// ---------- System identity / misc ----------

pub fn hostname() -> String {
    fs::read_to_string("/proc/sys/kernel/hostname")
        .unwrap_or_default()
        .trim()
        .to_string()
}

pub fn kernel() -> String {
    fs::read_to_string("/proc/sys/kernel/osrelease")
        .unwrap_or_default()
        .trim()
        .to_string()
}

pub fn os_release() -> String {
    fs::read_to_string("/etc/os-release")
        .ok()
        .and_then(|s| {
            s.lines().find_map(|l| {
                let l = l.trim();
                l.strip_prefix("PRETTY_NAME=")
                    .map(|v| v.trim_matches('"').to_string())
            })
        })
        .unwrap_or_default()
}

pub fn uptime_secs() -> u64 {
    fs::read_to_string("/proc/uptime")
        .ok()
        .and_then(|s| s.split_whitespace().next()?.parse::<f64>().ok())
        .map(|v| v as u64)
        .unwrap_or(0)
}

pub fn loadavg() -> [f64; 3] {
    let mut a = [0.0; 3];
    if let Ok(s) = fs::read_to_string("/proc/loadavg") {
        let f: Vec<&str> = s.split_whitespace().collect();
        for (i, v) in a.iter_mut().enumerate() {
            *v = f.get(i).and_then(|x| x.parse().ok()).unwrap_or(0.0);
        }
    }
    a
}

pub fn load_passwd() -> HashMap<u32, String> {
    let mut out = HashMap::new();
    if let Ok(s) = fs::read_to_string("/etc/passwd") {
        for line in s.lines() {
            let f: Vec<&str> = line.split(':').collect();
            if f.len() >= 3 {
                if let Ok(uid) = f[2].parse::<u32>() {
                    out.insert(uid, f[0].to_string());
                }
            }
        }
    }
    out
}

// ---------- On-demand details (loaded when a detail popup opens) ----------

/// Journal/log lines for a systemd unit. Prefers `journalctl`, falls back to
/// `systemctl status` (which shows recent log lines and needs no journal perms).
pub fn read_service_journal(unit: &str) -> String {
    let attempts: [(&str, Vec<&str>); 2] = [
        (
            "journalctl",
            vec!["-u", unit, "--no-pager", "-n", "60", "-o", "short-iso"],
        ),
        (
            "systemctl",
            vec!["status", unit, "--no-pager", "-n", "40"],
        ),
    ];
    for (cmd, args) in attempts {
        if let Ok(o) = Command::new(cmd).args(&args).output() {
            if o.status.success() {
                let s = String::from_utf8_lossy(&o.stdout).into_owned();
                if !s.trim().is_empty() {
                    return s;
                }
            }
        }
    }
    crate::i18n::tr("（无法读取日志：journalctl 无权限，或该单元没有日志输出）", "(cannot read log: journalctl permission denied, or no output for this unit)").to_string()
}

/// Human-readable detail for one process: selected /proc/<pid>/status fields + cmdline.
pub fn read_process_detail(pid: i32) -> String {
    let mut out = String::new();
    if let Ok(s) = fs::read_to_string(format!("/proc/{pid}/status")) {
        for line in s.lines() {
            let lower = line.to_ascii_lowercase();
            if lower.starts_with("name:")
                || lower.starts_with("state:")
                || lower.starts_with("ppid:")
                || lower.starts_with("uid:")
                || lower.starts_with("gid:")
                || lower.starts_with("threads:")
                || lower.starts_with("vmrss:")
                || lower.starts_with("vmsize:")
                || lower.starts_with("voluntary_ctxt_switches:")
                || lower.starts_with("nonvoluntary_ctxt_switches:")
            {
                out.push_str(&line.replace('\t', "  "));
                out.push('\n');
            }
        }
    }
    if let Ok(cmd) = fs::read_to_string(format!("/proc/{pid}/cmdline")) {
        let cmd = cmd.replace('\0', " ");
        out.push_str("Cmdline: ");
        out.push_str(cmd.trim());
        out.push('\n');
    }
    if out.is_empty() {
        out = trf!("（进程 {pid} 已退出，或无 /proc/{pid} 信息）", "(process {pid} exited, or no /proc/{pid} info)");
    }
    out
}


// ---------- USB monitor (usbmon / debugfs) ----------

/// Cumulative byte counters produced by the usbmon reader thread.
/// Keyed by (bus, device): (rx_total_bytes, tx_total_bytes).
pub struct UsbMonStats {
    pub counters: Mutex<HashMap<(u32, u32), (u64, u64)>>,
}

/// Parse one usbmon text line (e.g. `ffff980d... 2577426294 C Ii:1:006:1 0:4 4 = ...`).
/// Returns (bus, device, is_rx, data_length) for *completion* ('C') events only:
/// the 'C' event carries the actual transferred length (the 'S' submission would
/// double-count the same URB).
///
/// Field layout (split on whitespace):
///   [0] tag  [1] timestamp  [2] event(S/C/E)  [3] addr(DirType:bus:dev:ep)
///   [4] status:interval  [5] length  [6] data_flag
pub fn parse_usbmon_line(line: &str) -> Option<(u32, u32, bool, u64)> {
    let f: Vec<&str> = line.split_whitespace().collect();
    if f.len() < 6 || f[2] != "C" {
        return None;
    }
    let addr: Vec<&str> = f[3].split(':').collect();
    if addr.len() < 4 {
        return None;
    }
    let dir = addr[0].chars().next()?;
    if dir != 'I' && dir != 'O' {
        return None;
    }
    let bus: u32 = addr[1].parse().ok()?;
    let dev: u32 = addr[2].parse().ok()?;
    let len: u64 = f[5].parse().ok()?;
    Some((bus, dev, dir == 'I', len))
}

/// Spawn a background thread that keeps reading the usbmon text stream and
/// accumulating (rx, tx) byte totals per (bus, device). Returns the shared stats
/// and an `available` flag that flips true once the debugfs file opens and stays
/// open (false if usbmon is absent, needs root, or the stream ends).
pub fn spawn_usbmon_reader() -> (Arc<UsbMonStats>, Arc<AtomicBool>) {
    const PATH: &str = "/sys/kernel/debug/usb/usbmon/0u";
    let stats = Arc::new(UsbMonStats {
        counters: Mutex::new(HashMap::new()),
    });
    let available = Arc::new(AtomicBool::new(false));
    let s2 = Arc::clone(&stats);
    let a2 = Arc::clone(&available);
    std::thread::spawn(move || {
        let file = match File::open(PATH) {
            Ok(f) => f,
            Err(_) => {
                // usbmon not available yet: try to load the module (needs root).
                try_load_usbmon();
                match File::open(PATH) {
                    Ok(f) => f,
                    Err(_) => return, // still unavailable (not root / no usbmon support)
                }
            }
        };
        a2.store(true, Ordering::SeqCst);
        let reader = BufReader::new(file);
        for line in reader.lines() {
            let line = match line {
                Ok(l) => l,
                Err(_) => break,
            };
            if let Some((bus, dev, is_rx, len)) = parse_usbmon_line(&line) {
                let mut c = s2.counters.lock().unwrap();
                let e = c.entry((bus, dev)).or_insert((0, 0));
                if is_rx {
                    e.0 += len;
                } else {
                    e.1 += len;
                }
            }
        }
        a2.store(false, Ordering::SeqCst);
    });
    (stats, available)
}

/// Attempt to load the `usbmon` kernel module so the debugfs text stream becomes
/// available. Returns false (no-op) unless running as root (loading a module
/// requires CAP_SYS_MODULE).
fn try_load_usbmon() -> bool {
    if unsafe { libc::geteuid() } != 0 {
        return false;
    }
    // 1) Preferred: modprobe handles dependencies/compression/blacklists correctly.
    for bin in [
        "/usr/sbin/modprobe",
        "/sbin/modprobe",
        "/bin/modprobe",
        "modprobe",
    ] {
        if let Ok(out) = Command::new(bin).arg("usbmon").output() {
            if out.status.success() {
                return true;
            }
        }
    }
    // 2) Fallback: load the .ko image directly via init_module(2).
    let ko = format!(
        "/lib/modules/{}/kernel/drivers/usb/mon/usbmon.ko",
        kernel_release()
    );
    if let Ok(bytes) = fs::read(&ko) {
        let rc = unsafe {
            libc::syscall(
                libc::SYS_init_module,
                bytes.as_ptr(),
                bytes.len(),
                b"\0".as_ptr(),
            )
        };
        if rc == 0 {
            return true;
        }
    }
    false
}

/// Current running kernel release string (e.g. "6.8.0-94-generic"), from uname(2).
fn kernel_release() -> String {
    unsafe {
        let mut uts: libc::utsname = std::mem::zeroed();
        if libc::uname(&mut uts) == 0 {
            std::ffi::CStr::from_ptr(uts.release.as_ptr())
                .to_string_lossy()
                .into_owned()
        } else {
            String::new()
        }
    }
}


// ---------- Journal logs (current boot) ----------

/// "2026-11-28T16:25:22+0800" -> ("11月28日", "16:25:22"). The short-iso
/// timestamp is already local time, so no libc conversion is needed.
fn iso_day_time(ts: &str) -> (String, String) {
    if ts.len() >= 19 {
        let date = &ts[..10];
        let time = &ts[11..19];
        let mut it = date.split('-');
        let _y = it.next();
        let m = it.next().unwrap_or("00");
        let d = it.next().unwrap_or("00");
        (format!("{}月{}日", m, d), time.to_string())
    } else {
        (crate::i18n::tr("未知时间", "no timestamp").to_string(), String::new())
    }
}

/// Latest journal entries from the current boot as (day, time, unit, message),
/// newest first. Empty when journald is unavailable or unreadable.
pub fn read_journal_logs() -> Vec<(String, String, String, String)> {
    let out = match Command::new("journalctl")
        .args(["-b", "--no-pager", "-o", "short-iso"])
        .output()
    {
        Ok(o) if o.status.success() => o,
        _ => return Vec::new(),
    };
    let s = String::from_utf8_lossy(&out.stdout);
    let mut logs: Vec<(String, String, String, String)> = Vec::new();
    for line in s.lines() {
        // "2026-11-28T16:25:22+0800 hostname unit[pid]: message"
        let f: Vec<&str> = line.splitn(4, ' ').collect();
        if f.len() < 3 {
            continue;
        }
        // A real entry starts with a short-iso timestamp "YYYY-MM-DDTHH:MM:SS".
        let is_ts = f[0].as_bytes().len() >= 19
            && f[0].as_bytes()[0].is_ascii_digit()
            && f[0].as_bytes()[4] == b'-'
            && f[0].as_bytes()[7] == b'-'
            && f[0].as_bytes()[10] == b'T';
        if !is_ts {
            // Continuation line of a multi-line message: append to previous entry.
            let text = line.trim();
            if !text.is_empty() {
                if let Some(last) = logs.last_mut() {
                    last.3.push(' ');
                    last.3.push_str(text);
                }
            }
            continue;
        }
        let (day, time) = iso_day_time(f[0]);
        let unit = f[2].trim_end_matches(':').to_string();
        let message = if f.len() > 3 { f[3].to_string() } else { String::new() };
        logs.push((day, time, unit, message));
    }
    logs.reverse(); // newest first
    logs
}

// ---------- Shell command history (per-user) ----------

fn local_day_time(epoch: i64) -> (String, String) {
    unsafe {
        let t = epoch as libc::time_t;
        let mut tm: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&t, &mut tm).is_null() {
            return (crate::i18n::tr("未知时间", "no timestamp").to_string(), String::new());
        }
        (
            format!("{}月{}日", tm.tm_mon + 1, tm.tm_mday),
            format!("{:02}:{:02}:{:02}", tm.tm_hour, tm.tm_min, tm.tm_sec),
        )
    }
}

/// Parse bash history: a `#<epoch>` line sets the timestamp for the following
/// command line. Lines without a preceding timestamp get `None`.
fn parse_bash_history(s: &str) -> Vec<(Option<i64>, String)> {
    let mut out = Vec::new();
    let mut pending: Option<i64> = None;
    for line in s.lines() {
        if let Some(rest) = line.strip_prefix('#') {
            if let Ok(ts) = rest.parse::<i64>() {
                pending = Some(ts);
                continue;
            }
        }
        let cmd = line.trim();
        if cmd.is_empty() {
            continue;
        }
        out.push((pending.take(), cmd.to_string()));
    }
    out
}

/// Parse zsh history: `: <epoch>:<duration>;<command>`.
fn parse_zsh_history(s: &str) -> Vec<(Option<i64>, String)> {
    let mut out = Vec::new();
    for line in s.lines() {
        let Some(rest) = line.strip_prefix(':') else { continue };
        let Some((ts_str, cmd_part)) = rest.split_once(':') else { continue };
        let ts = ts_str.trim().parse::<i64>().ok();
        if let Some((_, cmd)) = cmd_part.split_once(';') {
            if !cmd.is_empty() {
                out.push((ts, cmd.to_string()));
            }
        }
    }
    out
}

/// Read every user's shell history (bash + zsh) as (day, time, user, command),
/// newest first. Root's history is only readable when running as root, and is
/// otherwise silently skipped.
pub fn read_shell_history() -> Vec<(String, String, String, String)> {
    let mut raw: Vec<(String, Option<i64>, String)> = Vec::new(); // (user, epoch, cmd)
    if let Ok(entries) = fs::read_dir("/home") {
        for e in entries.flatten() {
            let user = e.file_name().to_string_lossy().to_string();
            let home = e.path();
            if let Ok(s) = fs::read_to_string(home.join(".bash_history")) {
                for (ts, cmd) in parse_bash_history(&s) {
                    raw.push((user.clone(), ts, cmd));
                }
            }
            if let Ok(s) = fs::read_to_string(home.join(".zsh_history")) {
                for (ts, cmd) in parse_zsh_history(&s) {
                    raw.push((user.clone(), ts, cmd));
                }
            }
        }
    }
    for (path, user) in [
        ("/root/.bash_history", "root"),
        ("/root/.zsh_history", "root"),
    ] {
        if let Ok(s) = fs::read_to_string(path) {
            let parsed = if path.ends_with("zsh_history") {
                parse_zsh_history(&s)
            } else {
                parse_bash_history(&s)
            };
            for (ts, cmd) in parsed {
                raw.push((user.to_string(), ts, cmd));
            }
        }
    }
    // Newest first; untimestamped entries sink to the bottom.
    raw.sort_by(|a, b| match (a.1, b.1) {
        (Some(x), Some(y)) => y.cmp(&x),
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => std::cmp::Ordering::Equal,
    });
    raw.into_iter()
        .map(|(user, ts, cmd)| match ts {
            Some(ep) => {
                let (day, time) = local_day_time(ep);
                (day, time, user, cmd)
            }
            None => (crate::i18n::tr("未知时间", "no timestamp").to_string(), String::new(), user, cmd),
        })
        .collect()
}

// ---------- NetworkManager (network config editing) ----------

/// NetworkManager connection settings for one interface.
pub struct NmConn {
    pub con: String,
    /// "auto" (DHCP) | "manual" (static) | ...
    pub method: String,
    pub addresses: String,
    pub gateway: String,
    pub dns: String,
}

fn nm_connection_for_device(iface: &str) -> Option<String> {
    let out = Command::new("nmcli")
        .args(["-t", "-f", "NAME,DEVICE", "con", "show"])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let s = String::from_utf8_lossy(&out.stdout);
    for line in s.lines() {
        // NAME:DEVICE — device names never contain ':', so split on the last one.
        if let Some((name, dev)) = line.rsplit_once(':') {
            if dev == iface {
                return Some(name.to_string());
            }
        }
    }
    None
}

pub fn read_nm_connection(iface: &str) -> Option<NmConn> {
    let con = nm_connection_for_device(iface)?;
    let out = Command::new("nmcli")
        .args(["-t", "con", "show", &con])
        .output()
        .ok()?;
    let s = String::from_utf8_lossy(&out.stdout);
    let mut method = String::new();
    let mut addresses = String::new();
    let mut gateway = String::new();
    let mut dns = String::new();
    for line in s.lines() {
        let Some((k, v)) = line.split_once(':') else { continue };
        let v = v.trim();
        if v == "--" {
            continue;
        }
        match k {
            "ipv4.method" => method = v.to_string(),
            "ipv4.addresses" => addresses = v.to_string(),
            "ipv4.gateway" => gateway = v.to_string(),
            "ipv4.dns" => dns = v.to_string(),
            _ => {}
        }
    }
    Some(NmConn {
        con,
        method,
        addresses,
        gateway,
        dns,
    })
}

/// Apply an IPv4 configuration to a NetworkManager-managed interface and
/// reactivate its connection. Requires root. Returns a human-readable result.
pub fn apply_nm_config(
    iface: &str,
    method: &str,
    addresses: &str,
    gateway: &str,
    dns: &str,
) -> Result<String, String> {
    let con = nm_connection_for_device(iface)
        .ok_or_else(|| crate::i18n::tr("该接口没有 NetworkManager 连接（docker/tun 等虚拟接口不可修改）", "No NetworkManager connection for this interface (virtual interfaces are read-only)").to_string())?;
    let mut args: Vec<String> = vec![
        "con".into(),
        "mod".into(),
        con.clone(),
        "ipv4.method".into(),
        method.into(),
    ];
    if method == "manual" {
        args.extend(
            ["ipv4.addresses", addresses, "ipv4.gateway", gateway, "ipv4.dns", dns]
                .iter()
                .map(|s| s.to_string()),
        );
    } else {
        args.extend(
            ["ipv4.addresses", "", "ipv4.gateway", "", "ipv4.dns", ""]
                .iter()
                .map(|s| s.to_string()),
        );
    }
    let out = Command::new("nmcli")
        .args(&args)
        .output()
        .map_err(|e| trf!("无法运行 nmcli: {e}", "Failed to run nmcli: {e}"))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        return Err(trf!("nmcli con mod 失败: {}", "nmcli con mod failed: {}", err.trim()));
    }
    let up = Command::new("nmcli")
        .args(["con", "up", &con])
        .output()
        .map_err(|e| trf!("无法运行 nmcli con up: {e}", "Failed to run nmcli con up: {e}"))?;
    if !up.status.success() {
        let err = String::from_utf8_lossy(&up.stderr);
        return Err(trf!("nmcli con up 失败: {}", "nmcli con up failed: {}", err.trim()));
    }
    Ok(trf!("已应用并激活连接「{con}」", "Applied and activated connection {con}"))
}

/// Run a systemctl action (start / stop / restart / enable / disable) on a
/// unit. Requires root for system units; the error is surfaced verbatim.
pub fn service_action(action: &str, unit: &str) -> Result<String, String> {
    let out = Command::new("systemctl")
        .args([action, unit])
        .output()
        .map_err(|e| trf!("无法运行 systemctl: {e}", "Failed to run systemctl: {e}"))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        let err = err.trim();
        return Err(if err.is_empty() {
            trf!("systemctl {action} {unit} 失败", "systemctl {action} {unit} failed")
        } else {
            err.to_string()
        });
    }
    let verb = match action {
        "start" => crate::i18n::tr("启动", "started"),
        "stop" => crate::i18n::tr("停止", "stopped"),
        "restart" => crate::i18n::tr("重启", "restarted"),
        "enable" => crate::i18n::tr("启用", "enabled"),
        "disable" => crate::i18n::tr("禁用", "disabled"),
        _ => action,
    };
    Ok(trf!("已{verb}服务 {unit}", "{verb} service {unit}"))
}


#[cfg(test)]
mod tests {
    use super::parse_usbmon_line;

    #[test]
    fn parse_completion_input() {
        let line = "ffff980d6b4a2480 2577426294 C Ii:1:006:1 0:4 4 = 00000000";
        assert_eq!(parse_usbmon_line(line), Some((1, 6, true, 4)));
    }

    #[test]
    fn parse_completion_output() {
        let line = "ffff980d6b4a2480 2577426294 C Ob:3:008:2 0:64 64 =";
        assert_eq!(parse_usbmon_line(line), Some((3, 8, false, 64)));
    }

    #[test]
    fn skips_submission_events() {
        let line = "ffff980d6b4a2480 2577426294 S Ii:1:006:1 -115:4 4 <";
        assert_eq!(parse_usbmon_line(line), None);
    }

    #[test]
    fn skips_error_events() {
        let line = "ffff980d6b4a2480 2577426294 E Ii:1:006:1 -2:4 0 =";
        assert_eq!(parse_usbmon_line(line), None);
    }

    #[test]
    fn malformed_lines() {
        assert_eq!(parse_usbmon_line(""), None);
        assert_eq!(parse_usbmon_line("garbage"), None);
        assert_eq!(parse_usbmon_line("tag ts C Ii:1"), None);
    }
}

// ---------- Deleting a day's shell history / journal logs ----------

/// "11月27日" -> (11, 27)
fn parse_day(day: &str) -> Option<(u32, u32)> {
    let (m, rest) = day.split_once('月')?;
    let d = rest.strip_suffix('日')?;
    Some((m.parse().ok()?, d.parse().ok()?))
}

/// Epoch of month/day 00:00:00 local time, in the current year (or last year
/// when the day is still ahead of `now`).
fn day_start_epoch(month: u32, day: u32, now: i64) -> i64 {
    unsafe {
        let mut tm: libc::tm = std::mem::zeroed();
        let t = now as libc::time_t;
        if libc::localtime_r(&t, &mut tm).is_null() {
            return 0;
        }
        tm.tm_mon = month as i32 - 1;
        tm.tm_mday = day as i32;
        tm.tm_hour = 0;
        tm.tm_min = 0;
        tm.tm_sec = 0;
        tm.tm_isdst = -1;
        let mut ep = libc::mktime(&mut tm);
        if ep > now {
            tm.tm_year -= 1;
            ep = libc::mktime(&mut tm);
        }
        ep
    }
}

/// Rebuild a bash history file without the entries belonging to `day`.
/// A `#<epoch>` marker is dropped together with the command line it annotates.
fn filter_bash_history(s: &str, day: &str) -> (String, usize) {
    let mut out = String::new();
    let mut deleted = 0usize;
    let mut pending: Option<(i64, String)> = None;
    for line in s.lines() {
        if let Some(rest) = line.strip_prefix('#') {
            if let Ok(ts) = rest.parse::<i64>() {
                if let Some((_, m)) = pending.take() {
                    out.push_str(&m);
                    out.push('\n');
                }
                pending = Some((ts, line.to_string()));
                continue;
            }
        }
        if line.trim().is_empty() {
            if let Some((_, m)) = pending.take() {
                out.push_str(&m);
                out.push('\n');
            }
            out.push_str(line);
            out.push('\n');
            continue;
        }
        let day_of = match pending.as_ref().map(|(ts, _)| *ts) {
            Some(ep) => local_day_time(ep).0,
            None => crate::i18n::tr("未知时间", "no timestamp").to_string(),
        };
        if day_of == day {
            deleted += 1;
            pending = None;
        } else {
            if let Some((_, m)) = pending.take() {
                out.push_str(&m);
                out.push('\n');
            }
            out.push_str(line);
            out.push('\n');
        }
    }
    if let Some((_, m)) = pending {
        out.push_str(&m);
        out.push('\n');
    }
    (out, deleted)
}

/// Rebuild a zsh history file without the entries belonging to `day`.
fn filter_zsh_history(s: &str, day: &str) -> (String, usize) {
    let mut out = String::new();
    let mut deleted = 0usize;
    for line in s.lines() {
        let Some(rest) = line.strip_prefix(':') else {
            out.push_str(line);
            out.push('\n');
            continue;
        };
        let Some((ts_str, _)) = rest.split_once(':') else {
            out.push_str(line);
            out.push('\n');
            continue;
        };
        let Ok(ts) = ts_str.trim().parse::<i64>() else {
            out.push_str(line);
            out.push('\n');
            continue;
        };
        if local_day_time(ts).0 == day {
            deleted += 1;
        } else {
            out.push_str(line);
            out.push('\n');
        }
    }
    (out, deleted)
}

/// Delete every entry for `day` (formatted "M月D日") from the current user's
/// shell history (bash + zsh). Returns the number of removed commands.
pub fn delete_shell_history_day(day: &str) -> Result<usize, String> {
    let home = std::env::var("HOME").map_err(|_| crate::i18n::tr("无法确定当前用户主目录", "Cannot determine home directory").to_string())?;
    let home = Path::new(&home);
    let mut total = 0usize;
    for name in [".bash_history", ".zsh_history"] {
        let path = home.join(name);
        let Ok(s) = fs::read_to_string(&path) else {
            continue;
        };
        let (filtered, n) = if name == ".bash_history" {
            filter_bash_history(&s, day)
        } else {
            filter_zsh_history(&s, day)
        };
        if n == 0 {
            continue;
        }
        let tmp = path.with_extension("tmp");
        fs::write(&tmp, filtered).map_err(|e| trf!("写入 {} 失败: {}", "Write {} failed: {}", tmp.display(), e))?;
        fs::rename(&tmp, &path).map_err(|e| trf!("替换 {} 失败: {}", "Replace {} failed: {}", path.display(), e))?;
        total += n;
    }
    Ok(total)
}

/// Delete journal entries for `day` and everything older, using journald's
/// vacuum. Requires root (the subprocess fails with a permission error and we
/// surface that). Returns a human-readable message.
pub fn delete_journal_day(day: &str) -> Result<String, String> {
    let (m, d) = parse_day(day).ok_or_else(|| trf!("无法解析日期「{}」", "Cannot parse date {}", day))?;
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64;
    let start = day_start_epoch(m, d, now);
    let secs_ago = now.saturating_sub(start);
    if secs_ago <= 0 {
        return Err(crate::i18n::tr("不能删除今天或未来的日志", "Cannot delete today's or future logs").to_string());
    }
    // Force the active journal file to be archived so vacuum can prune it.
    let _ = Command::new("journalctl").arg("--rotate").output();
    let out = Command::new("journalctl")
        .args(["--vacuum-time", &format!("{}s", secs_ago)])
        .output()
        .map_err(|e| trf!("执行 journalctl 失败: {}", "journalctl failed: {}", e))?;
    if out.status.success() {
        Ok(trf!("已清理 {} 及更早的日志", "Cleared {} and earlier logs", crate::i18n::fmt_day(day)))
    } else {
        let err = String::from_utf8_lossy(&out.stderr);
        let msg = if err.contains("permission") || err.contains("Permission") {
            crate::i18n::tr("权限不足：请用 sudo 运行 sysmon 后再清理日志", "Permission denied: run sysmon with sudo to clean logs")
        } else {
            err.trim()
        };
        Err(trf!("清理失败: {}", "Clean failed: {}", msg))
    }
}


#[cfg(test)]
mod delete_tests {
    use super::{filter_bash_history, filter_zsh_history, local_day_time};

    #[test]
    fn filter_bash_drops_matching_day() {
        let ep: i64 = 1609459200; // 2021-01-01 00:00:00 UTC
        let day = local_day_time(ep).0;
        let src = format!("#{ep}\necho hello\n#9999999999\nls -la\n");
        let (out, deleted) = filter_bash_history(&src, &day);
        assert_eq!(deleted, 1);
        assert!(!out.contains("echo hello"));
        assert!(out.contains("ls -la"));
        assert!(out.contains("#9999999999"));
    }

    #[test]
    fn filter_zsh_drops_matching_day() {
        let ep: i64 = 1609459200;
        let day = local_day_time(ep).0;
        let src = format!(": {ep}:0;echo hello\n: 9999999999:5;ls -la\n");
        let (out, deleted) = filter_zsh_history(&src, &day);
        assert_eq!(deleted, 1);
        assert!(!out.contains("echo hello"));
        assert!(out.contains("ls -la"));
    }
}
