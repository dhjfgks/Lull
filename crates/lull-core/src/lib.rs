//! Platform-neutral counter differencing.
mod activity;
pub mod history;
pub use activity::*;
mod network;
use lull_model::{Cpu, Issue, Load, Metric, Stamp, Ticks};
pub use network::NetworkBaseline;
use std::time::Duration;

#[derive(Default)]
pub struct Baseline(Option<(Stamp, Vec<Ticks>)>);

impl Baseline {
    /// Invalid counters break continuity; the next good sample is a fresh baseline.
    pub fn sample(
        &mut self,
        now: Stamp,
        ticks: Metric<Vec<Ticks>>,
        period: Duration,
    ) -> Metric<Cpu> {
        let previous = self.0.take();
        let ticks = ticks?;
        if ticks.is_empty() {
            return Err(Issue::InvalidData);
        }
        self.0 = Some((now, ticks));
        let (then, old) = previous.ok_or(Issue::Baseline)?;
        let (_, current) = self.0.as_ref().ok_or(Issue::InvalidData)?;
        let interval = interval(then, now, period)?;
        if old.len() != current.len() {
            return Err(Issue::Reset);
        }
        let mut sum = [0u64; 4];
        let mut cores = Vec::with_capacity(old.len());
        for (a, b) in old.iter().zip(current) {
            let mut d = [0u64; 4];
            for i in 0..4 {
                d[i] = u64::from(b[i].checked_sub(a[i]).ok_or(Issue::Reset)?);
                sum[i] += d[i];
            }
            cores.push(load(d));
        }
        Ok(Cpu {
            total: load(sum)?,
            cores,
            interval,
        })
    }
}

fn interval(then: Stamp, now: Stamp, period: Duration) -> Metric<Duration> {
    let elapsed = now.continuous.saturating_sub(then.continuous);
    let interval = now.awake.saturating_sub(then.awake);
    // A sleeping Mac advances continuous time but not the absolute clock.
    if interval.is_zero()
        || elapsed.is_zero()
        || elapsed > period.saturating_mul(3)
        || interval.abs_diff(elapsed) > Duration::from_millis(10)
    {
        return Err(Issue::Stale);
    }
    Ok(interval)
}

fn load([user, system, idle, nice]: [u64; 4]) -> Metric<Load> {
    let total = user + system + idle + nice;
    if total == 0 {
        return Err(Issue::NoTicks);
    }
    let pct = |n: u64| n as f64 * 100. / total as f64;
    Ok(Load {
        busy: pct(total - idle),
        user: pct(user),
        system: pct(system),
        idle: pct(idle),
        nice: pct(nice),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn s(t: u64) -> Stamp {
        Stamp {
            continuous: Duration::from_secs(t),
            awake: Duration::from_secs(t),
        }
    }
    fn sample(b: &mut Baseline, t: u64, v: Vec<Ticks>) -> Metric<Cpu> {
        b.sample(s(t), Ok(v), Duration::from_secs(1))
    }
    #[test]
    fn weighted_load_and_nice() {
        let mut b = Baseline::default();
        assert_eq!(
            sample(&mut b, 1, vec![[0; 4]; 2]).unwrap_err(),
            Issue::Baseline
        );
        let c = sample(&mut b, 2, vec![[2, 1, 0, 1], [0, 0, 6, 0]]).unwrap();
        assert_eq!(c.total.busy, 40.);
        assert_eq!(c.total.nice, 10.);
        assert_eq!(c.cores[0].unwrap().busy, 100.);
        assert_eq!(c.cores[1].unwrap().busy, 0.);
    }
    #[test]
    fn discontinuities() {
        let mut b = Baseline::default();
        let mut step = |t, n, v| sample(&mut b, t, vec![[v; 4]; n]).unwrap_err();
        assert_eq!(step(1, 1, 10), Issue::Baseline);
        assert_eq!(step(1, 1, 12), Issue::Stale);
        assert_eq!(step(2, 1, 12), Issue::NoTicks);
        assert_eq!(step(3, 1, 1), Issue::Reset);
        assert_eq!(step(4, 2, 2), Issue::Reset);
        assert_eq!(step(10, 2, 3), Issue::Stale);
    }
    #[test]
    fn sleep_and_error_rebaseline() {
        let mut b = Baseline::default();
        let _ = sample(&mut b, 1, vec![[0; 4]]);
        let slept = Stamp {
            continuous: Duration::from_secs(3),
            ..s(2)
        };
        assert_eq!(
            b.sample(slept, Ok(vec![[1; 4]]), Duration::from_secs(1))
                .unwrap_err(),
            Issue::Stale
        );
        assert_eq!(
            b.sample(s(4), Err(Issue::Mach(1)), Duration::from_secs(1))
                .unwrap_err(),
            Issue::Mach(1)
        );
        assert_eq!(
            sample(&mut b, 5, vec![[2; 4]]).unwrap_err(),
            Issue::Baseline
        );
        assert!(sample(&mut b, 6, vec![[3; 4]]).is_ok());
    }
}
