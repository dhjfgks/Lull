//! On-demand process and storage observations. Sizes in bytes, rates in bytes/s.
use crate::{Metric, Stamp};

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Io {
    pub read: u64,
    pub written: u64,
}

#[derive(Debug, Clone, Copy)]
pub struct Throughput {
    pub read: f64,
    pub write: f64,
}

#[derive(Debug)]
pub struct Process {
    pub pid: i32,
    pub ppid: i32,
    pub pgid: i32,
    pub uid: u32,
    pub name: String,
    /// Executable path as the kernel reports it. Used only to look up
    /// the owning app's icon in the UI; never logged or displayed.
    pub exe_path: String,
    pub start_ticks: u64,
    pub start_unix_us: u64,
    pub cpu_ns: u64,
    pub footprint: u64,
    pub resident_bytes: u64,
    pub virtual_bytes: u64,
    pub threads: u32,
    pub state: u32,
    pub io: Io,
    pub stamp: Stamp,
    pub cpu_percent: Metric<f64>,
    pub throughput: Metric<Throughput>,
}

#[derive(Debug, Default)]
pub struct Processes {
    pub rows: Vec<Process>,
    pub denied: usize,
    pub gone: usize,
    pub failed: usize,
    pub first_error: Option<crate::Issue>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Order {
    #[default]
    Cpu,
    Memory,
    Read,
    Write,
}

#[derive(Debug, Clone)]
pub struct Capacity {
    pub filesystem: String,
    pub total: u64,
    pub used: u64,
    pub available: u64,
}

#[derive(Debug)]
pub struct Disk {
    pub capacity: Metric<Capacity>,
    pub devices: Metric<Vec<(u64, Io)>>,
    pub throughput: Metric<Throughput>,
}

#[derive(Debug)]
pub struct OverviewDetail {
    pub hardware: Hardware,
    pub disk: Disk,
}

#[derive(Debug)]
pub struct PopoverDetail {
    pub processes: Metric<Processes>,
    pub disk: Disk,
    pub hardware: Hardware,
}

#[derive(Debug, Default)]
pub enum Detail {
    #[default]
    None,
    Processes(Metric<Processes>),
    Disk(Disk),
    Hardware(Box<Hardware>),
    Overview(Box<OverviewDetail>),
    Popover(Box<PopoverDetail>),
}

#[derive(Debug, Clone, Copy)]
pub struct Hardware {
    pub thermal: Metric<Thermal>,
    pub battery: Metric<Battery>,
    pub sensors: Metric<Sensors>,
    pub cpu_watts: Metric<f64>,
    pub gpu_watts: Metric<f64>,
    pub gpu_driver_percent: Metric<u64>,
    pub gpu_system_bytes: Metric<u64>,
    pub gpu_active_mhz: Metric<f64>,
    pub ane_power_state: Metric<u64>,
    pub ane_activity_percent: Metric<f64>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Thermal {
    Nominal,
    Fair,
    Serious,
    Critical,
}
#[derive(Clone, Copy, Debug)]
pub struct Battery {
    pub percent: Metric<f64>,
    pub charging: Metric<bool>,
    pub external: Metric<bool>,
    pub watts_abs: Metric<f64>,
    pub remaining_minutes: Metric<i64>,
    pub health_percent: Metric<f64>,
}
#[derive(Clone, Copy, Debug)]
pub struct Sensors {
    pub cpu_mean_c: Metric<f64>,
    pub gpu_mean_c: Metric<f64>,
    pub system_watts: Metric<f64>,
    pub fan_count: Metric<u8>,
    pub first_fan_rpm: Metric<f64>,
}
