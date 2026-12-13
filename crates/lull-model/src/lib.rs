//! Shared values. Memory is measured in bytes and CPU shares in percent.
mod activity;
pub use activity::*;
use std::time::Duration;

#[derive(Debug, PartialEq, Clone, Copy)]
pub enum Issue {
    Baseline,
    Stale,
    Reset,
    NoTicks,
    InvalidData,
    Mach(i32),
    Sysctl(i32),
    Os(i32),
    PermissionDenied,
    Gone,
    Unsupported,
}
pub type Metric<T> = Result<T, Issue>;

/// Monotonic clocks since boot, including and excluding sleep respectively.
#[derive(Clone, Copy, Debug)]
pub struct Stamp {
    pub continuous: Duration,
    pub awake: Duration,
}

/// In SDK order: user, system, idle, nice.
pub type Ticks = [u32; 4];

#[derive(Debug, Clone, Copy)]
pub struct Load {
    pub busy: f64,
    pub user: f64,
    pub system: f64,
    pub idle: f64,
    pub nice: f64,
}

#[derive(Debug)]
pub struct Cpu {
    pub total: Load,
    pub cores: Vec<Metric<Load>>,
    pub interval: Duration,
}

#[derive(Debug)]
pub struct Vm {
    /// Lifetime page counts, not bytes or instantaneous throughput.
    pub swap_in_pages: u64,
    pub swap_out_pages: u64,
    /// Lifetime pageouts; rates are derived by the consumer.
    pub pageout_pages: u64,
    pub page_size: u64,
    pub free: u64,
    pub speculative: u64,
    pub active: u64,
    pub inactive: u64,
    pub wired: u64,
    pub compressed: u64,
    pub purgeable: u64,
    /// File-backed pages (external): cached file contents in user queues.
    pub external: u64,
    /// Anonymous pages (internal): app-owned memory in user queues.
    pub internal: u64,
}
#[derive(Debug)]
pub struct Swap {
    pub used: u64,
    pub total: u64,
}
/// System-reported pressure, never inferred from page counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pressure {
    Normal,
    Warning,
    Critical,
}

#[derive(Debug)]
pub struct Memory {
    pub pressure: Metric<Pressure>,
    pub total: Metric<u64>,
    pub vm: Metric<Vm>,
    pub swap: Metric<Swap>,
}

pub struct Snapshot {
    pub detail: Detail,
    pub stamp: Stamp,
    pub cpu: Metric<Cpu>,
    pub memory: Memory,
    pub network: Metric<Vec<Traffic>>,
}

/// Cumulative kernel counters; rates are deliberately kept separate.
#[derive(Clone, Copy, Debug, Default)]
pub struct Counters {
    pub rx_bytes: u64,
    pub tx_bytes: u64,
    pub rx_packets: u64,
    pub tx_packets: u64,
    pub rx_errors: u64,
    pub tx_errors: u64,
}
#[derive(Debug)]
pub struct Interface {
    pub index: u16,
    pub name: String,
    pub up: bool,
    pub loopback: bool,
    pub counters: Counters,
}
#[derive(Clone, Copy, Debug)]
pub struct Rate {
    pub down: f64,
    pub up: f64,
    pub interval: Duration,
}
#[derive(Debug)]
pub struct Traffic {
    pub interface: Interface,
    pub bytes_per_second: Metric<Rate>,
}
