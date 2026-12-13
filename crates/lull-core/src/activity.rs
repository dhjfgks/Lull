//! Rate calculations use a stable identity, never PID or disk position alone.
use lull_model::{Io, Issue, Metric, Order, Processes, Stamp, Throughput};
use std::{collections::HashMap, time::Duration};

fn delta(old: Io, new: Io) -> Metric<Io> {
    Ok(Io {
        read: new.read.checked_sub(old.read).ok_or(Issue::Reset)?,
        written: new.written.checked_sub(old.written).ok_or(Issue::Reset)?,
    })
}
fn rate(diff: Io, elapsed: Duration) -> Throughput {
    Throughput {
        read: diff.read as f64 / elapsed.as_secs_f64(),
        write: diff.written as f64 / elapsed.as_secs_f64(),
    }
}

#[derive(Default)]
pub struct ProcessBaseline {
    rows: HashMap<(i32, u64, u64), (Stamp, u64, Io)>,
}
impl ProcessBaseline {
    pub fn sample(&mut self, scan: Metric<Processes>, period: Duration) -> Metric<Processes> {
        let mut scan = scan.inspect_err(|_| self.rows.clear())?;
        let mut next = HashMap::with_capacity(scan.rows.len());
        for p in &mut scan.rows {
            let key = (p.pid, p.start_ticks, p.start_unix_us);
            next.insert(key, (p.stamp, p.cpu_ns, p.io));
            let prev = self
                .rows
                .get(&key)
                .ok_or(Issue::Baseline)
                .and_then(|&(stamp, cpu, io)| {
                    Ok((super::interval(stamp, p.stamp, period)?, cpu, io))
                });
            p.cpu_percent = prev.and_then(|(elapsed, cpu, _)| {
                let ns = p.cpu_ns.checked_sub(cpu).ok_or(Issue::Reset)?;
                Ok(ns as f64 / elapsed.as_secs_f64() / 10_000_000.)
            });
            p.throughput = prev.and_then(|(elapsed, _, io)| Ok(rate(delta(io, p.io)?, elapsed)));
        }
        self.rows = next;
        Ok(scan)
    }
}

/// Sorted row indices for a virtual list. Unavailable readings always sort last.
pub fn rank(scan: &Processes, order: Order, query: &str, indices: &mut Vec<usize>) {
    indices.clear();
    let q = query.trim().to_lowercase();
    let pid = q.parse::<i32>().ok();
    indices.extend(
        scan.rows
            .iter()
            .enumerate()
            .filter(|(_, p)| {
                q.is_empty() || pid == Some(p.pid) || p.name.to_lowercase().contains(&q)
            })
            .map(|(i, _)| i),
    );
    let key = |i: usize| {
        let p = &scan.rows[i];
        match order {
            Order::Cpu => p.cpu_percent.ok(),
            Order::Memory => Some(p.footprint as f64),
            Order::Read => p.throughput.ok().map(|r| r.read),
            Order::Write => p.throughput.ok().map(|r| r.write),
        }
        .unwrap_or(-1.)
    };
    indices.sort_unstable_by(|&a, &b| {
        key(b)
            .total_cmp(&key(a))
            .then_with(|| scan.rows[a].pid.cmp(&scan.rows[b].pid))
    });
}

#[derive(Default)]
pub struct DiskBaseline(Option<(Stamp, Vec<(u64, Io)>)>);
impl DiskBaseline {
    /// A changed driver set invalidates the aggregate for exactly one interval.
    pub fn sample(
        &mut self,
        now: Stamp,
        devices: &Metric<Vec<(u64, Io)>>,
        period: Duration,
    ) -> Metric<Throughput> {
        let previous = self.0.take();
        let links = devices.as_ref().map_err(|e| *e)?;
        if links.is_empty() {
            return Err(Issue::Unsupported);
        }
        self.0 = Some((now, links.clone()));
        let (then, prior) = previous.ok_or(Issue::Baseline)?;
        let elapsed = super::interval(then, now, period)?;
        if prior.len() != links.len() {
            return Err(Issue::Reset);
        }
        let mut sum = Io::default();
        for (id, io) in links {
            let old = prior
                .iter()
                .find(|(key, _)| key == id)
                .ok_or(Issue::Reset)?
                .1;
            let diff = delta(old, *io)?;
            sum.read = sum.read.checked_add(diff.read).ok_or(Issue::InvalidData)?;
            sum.written = sum
                .written
                .checked_add(diff.written)
                .ok_or(Issue::InvalidData)?;
        }
        Ok(rate(sum, elapsed))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lull_model::Process;
    const SECOND: Duration = Duration::from_secs(1);
    fn at(n: u64) -> Stamp {
        let awake = Duration::from_secs(n);
        Stamp {
            awake,
            continuous: awake,
        }
    }
    fn process(pid: i32, start: u64, t: u64) -> Process {
        Process {
            pid,
            ppid: 1,
            pgid: pid,
            uid: 501,
            name: format!("Demo-{pid}"),
            exe_path: format!("/Applications/Demo-{pid}.app/Contents/MacOS/Demo-{pid}"),
            start_ticks: start,
            start_unix_us: start,
            cpu_ns: t * 2_000_000_000,
            threads: 2,
            state: 2,
            footprint: pid as u64,
            resident_bytes: pid as u64 * 2,
            virtual_bytes: pid as u64 * 100,
            io: Io {
                read: t * 100,
                written: t * 50,
            },
            stamp: at(t),
            cpu_percent: Err(Issue::Baseline),
            throughput: Err(Issue::Baseline),
        }
    }
    #[test]
    fn identity_and_loss() {
        let mut b = ProcessBaseline::default();
        let sample = |start, t| {
            Ok(Processes {
                rows: vec![process(42, start, t)],
                ..Default::default()
            })
        };
        let _ = b.sample(sample(1, 1), SECOND);
        let r = b.sample(sample(1, 2), SECOND).unwrap();
        assert_eq!(r.rows[0].cpu_percent, Ok(200.));
        assert_eq!(r.rows[0].throughput.unwrap().read, 100.);
        assert_eq!(
            b.sample(sample(2, 3), SECOND).unwrap().rows[0].cpu_percent,
            Err(Issue::Baseline)
        );
        let _ = b.sample(Err(Issue::PermissionDenied), SECOND);
        assert_eq!(
            b.sample(sample(2, 4), SECOND).unwrap().rows[0].cpu_percent,
            Err(Issue::Baseline)
        );
        let _ = b.sample(Ok(Processes::default()), SECOND);
        assert!(b.rows.is_empty());
    }
    #[test]
    fn sort_and_search_large_table() {
        let mut scan = Processes {
            rows: (1..=10000).map(|i| process(i, 1, 1)).collect(),
            ..Default::default()
        };
        let mut order = Vec::new();
        rank(&scan, Order::Memory, "", &mut order);
        assert_eq!(order[0], 9999);
        scan.rows[44].cpu_percent = Ok(0.);
        rank(&scan, Order::Cpu, "dEMo-4", &mut order);
        assert_eq!(order[0], 44);
        rank(&scan, Order::Cpu, "10000", &mut order);
        assert_eq!(order, vec![9999]);
    }
    #[test]
    fn device_change_reset_and_recovery() {
        let mut b = DiskBaseline::default();
        let mut tick = |t, id, n| {
            b.sample(
                at(t),
                &Ok(vec![(
                    id,
                    Io {
                        read: n,
                        written: 0,
                    },
                )]),
                SECOND,
            )
        };
        assert!(matches!(tick(1, 1, 2), Err(Issue::Baseline)));
        assert!(matches!(tick(2, 2, 10), Err(Issue::Reset)));
        assert!(matches!(tick(3, 2, 0), Err(Issue::Reset)));
        assert_eq!(tick(4, 2, 8).unwrap().read, 8.);
    }
}
