//! One producer, a replaceable single-slot mailbox, and no timer while closed.
use crate::activity::Page;
use cpui::Waker;
use lull_core::Baseline;
use lull_macos::Host;
use lull_model::{Capacity, Detail, Disk, Metric, OverviewDetail, PopoverDetail, Snapshot};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::{
    sync::{Arc, Mutex, mpsc},
    thread,
    time::Duration,
};

type Update = Result<Snapshot, String>;
type Mailbox = Arc<Mutex<Option<Update>>>;

#[derive(Clone, Copy)]
enum Command {
    Wake,
    Stop,
}

#[derive(Default)]
pub struct Sampler {
    pub page: Arc<AtomicU8>,
    pub slow: Arc<AtomicBool>,
    worker: Option<(mpsc::Sender<Command>, Mailbox)>,
    pub current: Option<Update>,
}

impl Sampler {
    /// Store the page and interrupt a sleeping worker so a sidebar switch
    /// samples immediately instead of waiting for the next interval.
    pub fn set_page(&mut self, page: u8) {
        if self.page.swap(page, Ordering::Relaxed) != page
            && let Some((tx, _)) = &self.worker
        {
            let _ = tx.send(Command::Wake);
        }
    }

    pub fn update(&mut self, visible: bool, waker: Waker) {
        if !visible {
            if let Some((tx, _)) = &self.worker {
                let _ = tx.send(Command::Stop);
            }
            self.worker = None;
            self.current = None;
            return;
        }
        if self.worker.is_none() && self.current.is_none() {
            let (tx, rx) = mpsc::channel();
            let slot = Mailbox::default();
            let out = slot.clone();
            let page = self.page.clone();
            let slow = self.slow.clone();
            let waker = waker.clone();
            let result = thread::Builder::new()
                .name("lull-sampler".into())
                .spawn(move || {
                    let failure = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        run(rx, &out, &waker, &slow, &page)
                    }))
                    .unwrap_or_else(|_| Err("系统数据暂不可用".into()));
                    if let Err(err) = failure {
                        eprintln!("Lull: {err}");
                        publish(&out, &waker, Err(err));
                    }
                });
            match result {
                Ok(_) => self.worker = Some((tx, slot)),
                Err(e) => self.current = Some(Err(e.to_string())),
            }
        }
        if let Some((_, slot)) = &self.worker {
            let mut pending = match slot.try_lock() {
                Ok(slot) => slot,
                Err(std::sync::TryLockError::Poisoned(e)) => e.into_inner(),
                // Coalesced notifications need a retry if a producer is replacing a pending sample.
                Err(std::sync::TryLockError::WouldBlock) => return waker.wake(),
            };
            if let Some(next) = pending.take() {
                self.current = Some(next);
            }
        }
    }
}

fn publish(slot: &Mailbox, waker: &Waker, value: Update) {
    let pending = slot
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .replace(value);
    if pending.is_none() {
        waker.wake();
    }
}

#[derive(Default)]
pub(crate) struct Details {
    processes: lull_core::ProcessBaseline,
    storage: lull_core::DiskBaseline,
    hardware: lull_macos::HardwareSampler,
    volume: Option<(Duration, Metric<Capacity>)>,
}
impl Details {
    fn sample_hardware(&mut self, host: &Host) -> lull_model::Hardware {
        self.hardware.sample(host.stamp(), Duration::from_secs(10))
    }

    fn sample_disk(&mut self, host: &Host, period: Duration) -> Disk {
        let now = host.stamp();
        let devices = lull_macos::devices();
        let throughput = self.storage.sample(now, &devices, period);
        if self
            .volume
            .as_ref()
            .is_some_and(|(at, _)| now.continuous.saturating_sub(*at) >= Duration::from_secs(30))
        {
            self.volume = None;
        }
        let (_, capacity) = self
            .volume
            .get_or_insert_with(|| (now.continuous, lull_macos::capacity()));
        Disk {
            devices,
            throughput,
            capacity: capacity.clone(),
        }
    }

    pub(crate) fn sample(&mut self, host: &Host, page: Page, period: Duration) -> Detail {
        if !matches!(page, Page::Processes | Page::Popover) {
            self.processes = Default::default();
        }
        if !matches!(page, Page::Disk | Page::Overview | Page::Popover) {
            self.storage = Default::default();
        }
        if !matches!(page, Page::Hardware | Page::Overview | Page::Popover) {
            self.hardware = Default::default();
        }
        match page {
            Page::Hardware => Detail::Hardware(Box::new(self.sample_hardware(host))),
            Page::Overview => Detail::Overview(Box::new(OverviewDetail {
                hardware: self.sample_hardware(host),
                disk: self.sample_disk(host, period),
            })),
            Page::History | Page::Settings => Detail::None,
            Page::Processes => Detail::Processes(self.processes.sample(host.processes(), period)),
            Page::Popover => Detail::Popover(Box::new(PopoverDetail {
                processes: self.processes.sample(host.processes(), period),
                disk: self.sample_disk(host, period),
                hardware: self.sample_hardware(host),
            })),
            Page::Disk => Detail::Disk(self.sample_disk(host, period)),
        }
    }
}

fn run(
    stop: mpsc::Receiver<Command>,
    out: &Mailbox,
    waker: &Waker,
    slow: &AtomicBool,
    page: &AtomicU8,
) -> Result<(), String> {
    let host = Host::new().map_err(|e| {
        eprintln!("Lull sampler: {e:?}");
        "无法读取系统数据".to_string()
    })?;
    let mut baseline = Baseline::default();
    let mut interfaces = lull_macos::Interfaces::default();
    let mut net = lull_core::NetworkBaseline::default();
    let mut details = Details::default();
    let mut period = Duration::from_secs(1);
    loop {
        let active = Page::from_id(page.load(Ordering::Relaxed));
        let stamp = host.stamp();
        let cpu = baseline.sample(stamp, host.ticks(), period);
        let network = net.sample(host.stamp(), interfaces.read(), period);
        let memory = host.memory();
        publish(
            out,
            waker,
            Ok(Snapshot {
                detail: details.sample(&host, active, period),
                stamp,
                cpu,
                memory,
                network,
            }),
        );
        period = Duration::from_secs(
            if matches!(active, Page::Processes | Page::Popover) || slow.load(Ordering::Relaxed) {
                3
            } else {
                1
            },
        );
        match stop.recv_timeout(period) {
            Ok(Command::Stop) | Err(mpsc::RecvTimeoutError::Disconnected) => return Ok(()),
            Ok(Command::Wake) | Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lull_model::Issue;

    #[test]
    fn switching_page_drops_history() {
        let host = Host::new().unwrap();
        let mut d = Details::default();
        let period = Duration::from_secs(3);
        let _ = d.sample(&host, Page::Processes, period);
        assert!(matches!(
            d.sample(&host, Page::Overview, period),
            Detail::Overview(_)
        ));
        let Detail::Processes(Ok(table)) = d.sample(&host, Page::Processes, period) else {
            panic!("missing process table")
        };
        assert!(
            table
                .rows
                .iter()
                .all(|p| matches!(p.cpu_percent, Err(Issue::Baseline)))
        );
        let _ = d.sample(&host, Page::Disk, period);
        let at = d.volume.as_ref().unwrap().0;
        let _ = d.sample(&host, Page::Disk, period);
        assert_eq!(d.volume.as_ref().unwrap().0, at);
    }

    #[test]
    fn worker_switches_to_three_second_wait() {
        let mut sampler = Sampler::default();
        let (tx, rx) = mpsc::channel();
        let wake = Waker::new(move || {
            let _ = tx.send(());
        });
        sampler.update(true, wake.clone());
        rx.recv_timeout(Duration::from_secs(5)).unwrap();
        sampler.update(true, wake.clone());
        sampler.slow.store(true, Ordering::Relaxed);
        // A wait already in progress still completes at the original interval.
        for _ in 0..2 {
            rx.recv_timeout(Duration::from_secs(6)).unwrap();
            sampler.update(true, wake.clone());
        }
        let current = sampler.current.as_ref().unwrap().as_ref().unwrap();
        let elapsed = current.cpu.as_ref().unwrap().interval;
        eprintln!("slow interval {elapsed:?}");
        assert!(elapsed >= Duration::from_millis(2900));
    }

    #[test]
    fn page_switch_wakes_a_sleeping_worker() {
        let mut sampler = Sampler::default();
        let (tx, rx) = mpsc::channel();
        let wake = Waker::new(move || {
            let _ = tx.send(());
        });
        sampler.slow.store(true, Ordering::Relaxed);
        sampler.set_page(Page::Overview as u8);
        sampler.update(true, wake.clone());
        rx.recv_timeout(Duration::from_secs(5)).unwrap();
        sampler.update(true, wake.clone());
        let start = std::time::Instant::now();
        sampler.set_page(Page::Processes as u8);
        rx.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(
            start.elapsed() < Duration::from_secs(1),
            "page switch waited for the normal interval: {:?}",
            start.elapsed()
        );
    }

    #[test]
    fn pending_samples_replace_without_extra_wakes() {
        let slot = Mailbox::default();
        let (tx, rx) = mpsc::channel();
        let wake = Waker::new(move || tx.send(()).unwrap());
        publish(&slot, &wake, Err("old".into()));
        publish(&slot, &wake, Err("new".into()));
        assert_eq!(rx.try_iter().count(), 1);
        assert_eq!(
            slot.lock().unwrap().take().unwrap().err().as_deref(),
            Some("new")
        );
        publish(&slot, &wake, Err("next".into()));
        assert_eq!(rx.try_iter().count(), 1);
    }

    #[test]
    fn hidden_stops_worker_and_reopen_starts_fresh() {
        let mut sampler = Sampler::default();
        let (tx, rx) = mpsc::channel();
        let wake = Waker::new(move || {
            let _ = tx.send(());
        });
        sampler.update(false, wake.clone());
        assert!(sampler.worker.is_none());
        sampler.update(true, wake.clone());
        rx.recv_timeout(Duration::from_secs(4)).unwrap();
        sampler.update(true, wake.clone());
        let first = sampler.current.as_ref().unwrap().as_ref().unwrap();
        assert!(matches!(first.cpu, Err(Issue::Baseline)));
        assert!(first.memory.vm.is_ok());
        rx.recv_timeout(Duration::from_secs(4)).unwrap();
        sampler.update(true, wake.clone());
        let second = sampler.current.as_ref().unwrap().as_ref().unwrap();
        assert!(second.cpu.is_ok());
        sampler.update(false, Waker::new(|| {}));
        assert!(sampler.current.is_none());
        drop(wake);
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(2)),
            Err(mpsc::RecvTimeoutError::Disconnected)
        );
        let (tx, rx) = mpsc::channel();
        let wake = Waker::new(move || {
            let _ = tx.send(());
        });
        sampler.update(true, wake.clone());
        rx.recv_timeout(Duration::from_secs(4)).unwrap();
        sampler.update(true, wake);
        assert!(matches!(
            sampler.current.as_ref().unwrap().as_ref().unwrap().cpu,
            Err(Issue::Baseline)
        ));
    }
}
