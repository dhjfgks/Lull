use lull_model::{Interface, Issue, Metric, Rate, Stamp, Traffic};
use std::{collections::BTreeMap, time::Duration};

#[derive(Default)]
pub struct NetworkBaseline {
    stamp: Option<Stamp>,
    previous: BTreeMap<u16, (String, bool, u64, u64)>,
}

impl NetworkBaseline {
    /// Each link has its own baseline. Never combine VPN and underlying traffic.
    pub fn sample(
        &mut self,
        now: Stamp,
        interfaces: Metric<Vec<Interface>>,
        period: Duration,
    ) -> Metric<Vec<Traffic>> {
        let elapsed = self
            .stamp
            .replace(now)
            .ok_or(Issue::Baseline)
            .and_then(|then| super::interval(then, now, period));
        let links = interfaces.inspect_err(|_| self.previous.clear())?;
        self.previous
            .retain(|index, _| links.iter().any(|link| link.index == *index));
        Ok(links
            .into_iter()
            .map(|interface| {
                let c = interface.counters;
                let rate = elapsed.and_then(|interval| {
                    let (name, up, rx, tx) =
                        self.previous.get(&interface.index).ok_or(Issue::Baseline)?;
                    if *name != interface.name || !*up || !interface.up {
                        return Err(Issue::Baseline);
                    }
                    let per_sec = |value: u64, base: u64| {
                        value
                            .checked_sub(base)
                            .map(|n| n as f64 / interval.as_secs_f64())
                            .ok_or(Issue::Reset)
                    };
                    Ok(Rate {
                        down: per_sec(c.rx_bytes, *rx)?,
                        up: per_sec(c.tx_bytes, *tx)?,
                        interval,
                    })
                });
                let entry = self.previous.entry(interface.index).or_default();
                if entry.0 != interface.name {
                    entry.0.clone_from(&interface.name);
                }
                (entry.1, entry.2, entry.3) = (interface.up, c.rx_bytes, c.tx_bytes);
                Traffic {
                    interface,
                    bytes_per_second: rate,
                }
            })
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lull_model::Counters;
    fn link(name: &str, n: u64) -> Interface {
        Interface {
            index: 1,
            name: name.into(),
            up: true,
            loopback: false,
            counters: Counters {
                rx_bytes: n,
                tx_bytes: n * 2,
                ..Default::default()
            },
        }
    }
    fn stamp(t: u64) -> Stamp {
        let awake = Duration::from_secs(t);
        Stamp {
            awake,
            continuous: awake,
        }
    }
    #[test]
    fn independent_interfaces_and_wide_counters() {
        let mut b = NetworkBaseline::default();
        let p = Duration::from_secs(1);
        let links = |n| {
            let mut vpn = link("utun1", 2 * n);
            vpn.index = 2;
            Ok(vec![link("en0", n), vpn])
        };
        let start = u64::from(u32::MAX) - 4;
        let _ = b.sample(stamp(1), links(start), p);
        let result = b.sample(stamp(2), links(start + 10), p).unwrap();
        assert_eq!(result[0].bytes_per_second.unwrap().down, 10.);
        assert_eq!(result[1].bytes_per_second.unwrap().down, 20.);
        let _ = b.sample(stamp(3), Err(Issue::InvalidData), p);
        let after = b.sample(stamp(4), links(start + 20), p).unwrap();
        assert!(matches!(after[0].bytes_per_second, Err(Issue::Baseline)));
    }

    #[test]
    fn link_churn_reset_sleep() {
        let mut b = NetworkBaseline::default();
        let p = Duration::from_secs(2);
        let mut sample = |t, links| b.sample(t, Ok(links), p).unwrap();
        assert!(matches!(
            sample(stamp(1), vec![link("en0", 1)])[0].bytes_per_second,
            Err(Issue::Baseline)
        ));
        let r = sample(stamp(3), vec![link("en0", 101)])[0]
            .bytes_per_second
            .unwrap();
        assert_eq!((r.down, r.up), (50., 100.));
        assert!(matches!(
            sample(stamp(4), vec![link("en0", 0)])[0].bytes_per_second,
            Err(Issue::Reset)
        ));
        assert!(matches!(
            sample(stamp(5), vec![link("utun1", 30)])[0].bytes_per_second,
            Err(Issue::Baseline)
        ));
        sample(stamp(6), vec![]);
        assert!(matches!(
            sample(stamp(7), vec![link("utun1", 40)])[0].bytes_per_second,
            Err(Issue::Baseline)
        ));
        let slept = Stamp {
            awake: stamp(8).awake,
            ..stamp(10)
        };
        assert!(matches!(
            sample(slept, vec![link("utun1", 100)])[0].bytes_per_second,
            Err(Issue::Stale)
        ));
    }
}
