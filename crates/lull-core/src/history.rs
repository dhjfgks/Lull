//! Bounded, volatile history. Never retain whole snapshots or process metadata.
use lull_model::{Issue, Pressure, Snapshot, Stamp};
use std::{
    collections::{BTreeMap, VecDeque},
    time::Duration,
};

pub const WINDOW: Duration = Duration::from_secs(60);
const POINTS: usize = 61;
const MAX_LINKS: usize = 128;

#[derive(Clone, Copy, Debug)]
pub struct Point {
    pub cpu: Option<f64>,
    pub active: Option<u64>,
    pub wired: Option<u64>,
    pub compressed: Option<u64>,
    pub swap: Option<u64>,
    pub pressure: Option<Pressure>,
}

#[derive(Clone, Copy, Debug)]
pub struct Speeds {
    pub down: f64,
    pub up: f64,
}

pub type Series<T> = VecDeque<(Duration, T)>;
fn append<T>(series: &mut Series<T>, now: Duration, value: T) {
    while series.len() >= POINTS
        || series
            .front()
            .is_some_and(|(t, _)| now.saturating_sub(*t) > WINDOW)
    {
        series.pop_front();
    }
    series.push_back((now, value));
}

struct Link {
    name: String,
    samples: Series<Option<Speeds>>,
    last: Duration,
}

#[derive(Default)]
pub struct History {
    last: Option<Stamp>,
    points: Series<Point>,
    links: BTreeMap<u16, Link>,
}

impl History {
    pub fn points(&self) -> &Series<Point> {
        &self.points
    }
    pub fn link(&self, index: u16) -> Option<&Series<Option<Speeds>>> {
        self.links.get(&index).map(|v| &v.samples)
    }
    pub fn clear(&mut self) {
        self.points.clear();
        self.links.clear();
        self.last = None;
    }

    /// Called once per received snapshot, not per rendered frame.
    pub fn record(&mut self, s: &Snapshot) -> bool {
        let now = s.stamp.continuous;
        if let Some(last) = self.last {
            if last.continuous == now {
                return false;
            }
            // Long gaps or sleep break the time axis, even if CPU collection failed.
            if super::interval(last, s.stamp, Duration::from_secs(3)).is_err()
                || matches!(s.cpu, Err(Issue::Stale))
            {
                self.clear();
            }
        }
        self.last = Some(s.stamp);
        let vm = s.memory.vm.as_ref().ok();
        append(
            &mut self.points,
            now,
            Point {
                cpu: s.cpu.as_ref().ok().map(|c| c.total.busy),
                active: vm.map(|v| v.active),
                wired: vm.map(|v| v.wired),
                compressed: vm.map(|v| v.compressed),
                swap: s.memory.swap.as_ref().ok().map(|v| v.used),
                pressure: s.memory.pressure.ok(),
            },
        );
        if let Ok(links) = &s.network {
            for t in links.iter().take(MAX_LINKS) {
                let i = &t.interface;
                let link = self.links.entry(i.index).or_insert_with(|| Link {
                    name: i.name.clone(),
                    samples: Series::with_capacity(POINTS),
                    last: now,
                });
                if link.name != i.name {
                    link.name.clone_from(&i.name);
                    link.samples.clear();
                }
                link.last = now;
                let value = t.bytes_per_second.ok().map(|r| Speeds {
                    down: r.down,
                    up: r.up,
                });
                append(&mut link.samples, now, value);
            }
            self.links.retain(|_, v| v.last == now);
        } else {
            // Preserve older readings, but do not connect a line across the error.
            for link in self.links.values_mut() {
                append(&mut link.samples, now, None);
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lull_model::{Interface, Memory, Rate, Swap, Traffic};
    fn sample(n: u64) -> Snapshot {
        let awake = Duration::from_secs(n);
        Snapshot {
            stamp: Stamp {
                continuous: awake,
                awake,
            },
            cpu: Err(Issue::NoTicks),
            detail: Default::default(),
            memory: Memory {
                total: Ok(100),
                vm: Err(Issue::InvalidData),
                swap: Ok(Swap { total: 10, used: 0 }),
                pressure: Ok(Pressure::Normal),
            },
            network: Ok(vec![link(1, "en0", 12.), link(2, "utun0", 3.)]),
        }
    }
    fn link(index: u16, name: &str, down: f64) -> Traffic {
        Traffic {
            interface: Interface {
                index,
                name: name.into(),
                up: true,
                loopback: false,
                counters: Default::default(),
            },
            bytes_per_second: Ok(Rate {
                down,
                up: 0.,
                interval: Duration::from_secs(1),
            }),
        }
    }
    #[test]
    fn bounded_time_window() {
        let mut h = History::default();
        for n in 0..1000 {
            assert!(h.record(&sample(n)));
        }
        assert!(!h.record(&sample(999)));
        assert_eq!(h.points().len(), 61);
        assert_eq!(h.link(1).unwrap().len(), 61);
        for n in 1..=21 {
            h.record(&sample(999 + 3 * n));
        }
        assert_eq!(h.points().len(), 21);
        assert_eq!(h.link(2).unwrap().len(), 21);
        h.clear();
        assert!(h.link(2).is_none() && h.points().is_empty());
    }
    #[test]
    fn missing_values_are_not_zero() {
        let mut h = History::default();
        h.record(&sample(0));
        let mut bad = sample(1);
        bad.memory.pressure = Err(Issue::Unsupported);
        bad.network = Err(Issue::PermissionDenied);
        h.record(&bad);
        let v = h.points()[1].1;
        assert_eq!(v.active, None);
        assert_eq!(v.swap, Some(0));
        assert_eq!(v.pressure, None);
        assert!(h.link(1).unwrap()[1].1.is_none());
    }
    #[test]
    fn distinct_links_and_reuse() {
        let mut h = History::default();
        h.record(&sample(1));
        assert_eq!(h.link(1).unwrap()[0].1.unwrap().down, 12.);
        assert_eq!(h.link(2).unwrap()[0].1.unwrap().down, 3.);
        let mut next = sample(2);
        next.network = Ok(vec![link(1, "en1", 5.)]);
        h.record(&next);
        assert_eq!(h.link(1).unwrap().len(), 1);
        assert!(h.link(2).is_none());
    }
    #[test]
    fn pressure_transitions_preserve_missing_samples() {
        let mut h = History::default();
        let levels = [
            Some(Pressure::Normal),
            Some(Pressure::Warning),
            None,
            Some(Pressure::Critical),
            Some(Pressure::Normal),
        ];
        for (index, level) in levels.into_iter().enumerate() {
            let mut s = sample(index as u64);
            s.memory.pressure = level.ok_or(Issue::Unsupported);
            h.record(&s);
        }
        assert!(h.points().iter().map(|(_, p)| p.pressure).eq(levels));
    }
    #[test]
    fn caps_interface_history_independently_of_snapshot() {
        let mut h = History::default();
        let mut s = sample(0);
        s.network = Ok((1..=200).map(|i| link(i, "en", 1.)).collect());
        h.record(&s);
        assert_eq!(h.links.len(), MAX_LINKS);
        assert_eq!(s.network.unwrap().len(), 200);
    }
    #[test]
    fn sleep_breaks_all_series() {
        let mut h = History::default();
        h.record(&sample(1));
        let mut wake = sample(2);
        wake.stamp.continuous += Duration::from_secs(2);
        h.record(&wake);
        assert_eq!(h.points().len(), 1);
        assert_eq!(h.link(1).unwrap().len(), 1);
    }
}
