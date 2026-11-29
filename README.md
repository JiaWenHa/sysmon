# sysmon

用 Rust 编写的 Linux 终端系统监控工具（TUI），基于 [ratatui](https://github.com/ratatui/ratatui) + crossterm。实时展示 CPU、内存、进程、服务、磁盘、网络、USB 等系统信息，并支持在 TUI 内修改网络配置、查看系统日志与命令历史。

## 截图

<p align="center">
  <img src="screenshots/02-processes.png" width="49%" alt="进程页" />
  <img src="screenshots/03-network.png" width="49%" alt="网络页" />
</p>

## 功能页面

| 快捷键 | 页面 | 说明 |
| --- | --- | --- |
| `1` | 概览 | 主机名、内核、运行时长、负载、CPU 与内存历史曲线 |
| `2` | CPU | 总利用率、每核柱状图、频率、温度、历史曲线 |
| `3` | 内存 | RAM / Swap 使用率、历史曲线 |
| `4` | 进程 | 全部进程，按 CPU/内存/PID/名称排序，`/` 过滤，`Enter` 查看详情，`s` 发信号、`r` 调 nice |
| `5` | 服务 | systemd 服务状态（active/enabled/running），`/` 过滤，`Enter` 查看 journal 日志 |
| `6` | 磁盘 | 挂载点、用量、块设备 IO |
| `7` | 网络 | 各接口速率、连接信息；`e` 编辑网络配置 |
| `8` | USB | USB 设备信息、协商链路速率；sudo 运行时显示实时 RX/TX 吞吐 |
| `9` | 日志 | 本次开机以来系统日志（journalctl），按天分组 |
| `0` | 命令 | 各用户 shell 命令历史，按天分组 |

## 通用快捷键

- `Tab` / `←` / `→` 或数字键切换页面
- `j` / `k` / `↑` / `↓` 移动光标，`PgUp` / `PgDn` / `Home` / `End` 翻页
- `?` 显示帮助，`q` / `Esc` / `Ctrl-C` 退出

## 安装（deb 包）

从 [GitHub Release](https://github.com/JiaWenHa/sysmon/releases) 下载 `.deb` 包。安装时会在本机**从源码离线编译**，因此需先装好 Rust 工具链（rustup）。

### 前置条件

1. 安装 Rust（rustup）。国内建议用 rsproxy 镜像，海外用官方 `rustup.rs`：

   ```bash
   curl --proto '=https' --tlsv1.2 -sSf https://rsproxy.cn/rustup-init.sh | sh
   source "$HOME/.cargo/env"
   rustup default stable
   ```

2. 编译依赖（C 编译器）。用 `apt install ./xxx.deb` 会自动安装；若用 `dpkg -i` 则需手动先装：

   ```bash
   sudo apt install -y gcc libc6-dev binutils
   ```

### 安装

```bash
wget https://github.com/JiaWenHa/sysmon/releases/download/v0.1.0/sysmon_0.1.0_all.deb
sudo apt install ./sysmon_0.1.0_all.deb
```

安装脚本 `postinst` 会用当前用户的 rustup 工具链离线编译并装到 `/usr/bin/sysmon`。包为 `Architecture: all`，x86_64 / arm64 等架构均按本机架构现场编译。

启动：

```bash
sysmon          # 普通用户可看大部分信息
sudo sysmon     # 完整功能：网络配置修改、USB 实时吞吐等
```

## 构建与运行

```bash
cargo build --release
./target/release/sysmon
```

普通用户即可查看大部分信息。以下功能需要 root 权限（用 `sudo` 运行）：

- 修改网络配置（走 `nmcli`，需要 NetworkManager）
- USB 实时吞吐（自动加载 usbmon 内核模块，读 debugfs）

```bash
sudo ./target/release/sysmon
```

## 数据来源

全部直接读取 Linux 内核接口，无第三方监控依赖，刷新开销低、稳定：

- `/proc`：`stat`、`meminfo`、`<pid>/stat`、`<pid>/status`、`diskstats`、`net/dev`、`mounts`
- `/sys`：`thermal`、`cpufreq`、`class/net`、`block`、`bus/usb/devices`、`kernel/debug/usb`
- systemd：`systemctl` / `journalctl`（按固定间隔缓存，非每帧 fork）
- 网络配置：`nmcli`（NetworkManager）
- 命令历史：各用户 `~/.bash_history` / `~/.zsh_history`

## 测试

```bash
cargo test                # 单元测试
python3 smoke_test.py     # 终端仿真冒烟测试（依赖 pyte）
```
