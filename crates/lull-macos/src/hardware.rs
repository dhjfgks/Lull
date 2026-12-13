//! Opt-in, best-effort driver statistics. No polling thread of its own.
#[cfg(feature = "bench-isolation")]
mod isolation;
#[cfg(feature = "bench-isolation")]
use isolation::run as collect;

#[cfg(not(feature = "bench-isolation"))]
#[inline(always)]
fn collect<T>(_: &str, _: T, read: impl FnOnce() -> T) -> T {
    read()
}

mod battery;
mod report;
mod smc;
use crate::registry::{Owned, Selector, key, number, properties};
use core_foundation_sys::{
    base::CFGetTypeID,
    data::{CFDataGetBytePtr, CFDataGetLength, CFDataGetTypeID},
};
use lull_model::{Hardware, Issue, Metric, Stamp};
use std::time::Duration;

fn single(selector: Selector, property: &std::ffi::CStr) -> Metric<Owned> {
    let mut values = properties(selector, property)?;
    if values.len() != 1 {
        return Err(Issue::Unsupported);
    }
    Ok(values.remove(0).1)
}
fn require_m2() -> Metric<()> {
    let mut brand = [0u8; 64];
    let mut len = brand.len();
    // SAFETY: writable byte buffer and length for a string sysctl.
    if unsafe {
        libc::sysctlbyname(
            c"machdep.cpu.brand_string".as_ptr(),
            brand.as_mut_ptr().cast(),
            &mut len,
            std::ptr::null_mut(),
            0,
        )
    } != 0
        || brand.get(..len) != Some(b"Apple M2\0")
    {
        return Err(Issue::Unsupported);
    }
    Ok(())
}
fn clocks() -> Metric<[u32; 8]> {
    require_m2()?;
    let data = single(Selector::Name(c"pmgr"), c"voltage-states9")?;
    // SAFETY: CFData owns the verified, fixed length table throughout this borrow.
    let bytes = unsafe {
        if CFGetTypeID(data.0) != CFDataGetTypeID() || CFDataGetLength(data.0.cast()) != 72 {
            return Err(Issue::Unsupported);
        }
        std::slice::from_raw_parts(CFDataGetBytePtr(data.0.cast()), 72)
    };
    let mut hz = [0; 8];
    let mut last = 0;
    if bytes[..4] != [0; 4] {
        return Err(Issue::Unsupported);
    }
    for (slot, pair) in hz.iter_mut().zip(bytes[8..].as_chunks::<8>().0) {
        *slot = u32::from_le_bytes(pair[..4].try_into().unwrap());
        if *slot <= last || !(100_000_000..=2_000_000_000).contains(slot) {
            return Err(Issue::Unsupported);
        }
        last = *slot;
    }
    Ok(hz)
}
fn average(hz: [u32; 8], before: [u64; 9], after: [u64; 9]) -> Metric<f64> {
    let mut total = 0u128;
    let mut weighted = 0u128;
    for i in 0..9 {
        let delta = after[i].checked_sub(before[i]).ok_or(Issue::Reset)? as u128;
        if i != 0 {
            total += delta;
            weighted += delta * hz[i - 1] as u128;
        }
    }
    if total == 0 {
        return Err(Issue::NoTicks);
    }
    Ok(weighted as f64 / total as f64 / 1e6)
}
struct Frequency {
    hz: [u32; 8],
    source: report::Subscription,
    previous: Option<(Stamp, [u64; 9])>,
}
impl Frequency {
    fn open() -> Metric<Self> {
        Ok(Self {
            hz: clocks()?,
            source: report::Subscription::open()?,
            previous: None,
        })
    }
    fn sample(&mut self, now: Stamp, period: Duration) -> Metric<f64> {
        let prior = self.previous.take();
        let current = self.source.read()?;
        self.previous = Some((now, current));
        let (then, previous) = prior.ok_or(Issue::Baseline)?;
        interval(then, now, period)?;
        average(self.hz, previous, current)
    }
}
fn interval(then: Stamp, now: Stamp, period: Duration) -> Metric<Duration> {
    let elapsed = now.continuous.saturating_sub(then.continuous);
    if elapsed.is_zero()
        || elapsed > period.saturating_mul(3)
        || elapsed.abs_diff(now.awake.saturating_sub(then.awake)) > Duration::from_millis(10)
    {
        return Err(Issue::Stale);
    }
    Ok(elapsed)
}
fn power(before: u64, after: u64, dt: Duration, scale: f64) -> Metric<f64> {
    let change = after.checked_sub(before).ok_or(Issue::Reset)?;
    if change == 0 {
        return Err(Issue::NoTicks);
    }
    if dt.is_zero() {
        return Err(Issue::Stale);
    }
    Ok(change as f64 / scale / dt.as_secs_f64())
}
#[derive(Default)]
struct Energy {
    subscription: Option<Metric<report::Subscription>>,
    prior: Option<(Stamp, [Metric<u64>; 2])>,
}
impl Energy {
    fn sample(&mut self, now: Stamp, period: Duration) -> [Metric<f64>; 2] {
        let prior = self.prior.take();
        let current = match self
            .subscription
            .get_or_insert_with(report::Subscription::energy)
            .as_ref()
            .map_err(|e| *e)
            .and_then(|s| s.counters())
        {
            Ok(values) => values,
            Err(e) => return [Err(e); 2],
        };
        self.prior = Some((now, current));
        let read = |i: usize, scale: f64| -> Metric<f64> {
            let latest = current[i]?;
            let (then, old) = prior.ok_or(Issue::Baseline)?;
            let dt = interval(then, now, period)?;
            power(old[i]?, latest, dt, scale)
        };
        [read(0, 1e3), read(1, 1e9)]
    }
}
fn thermal() -> Metric<lull_model::Thermal> {
    use lull_model::Thermal;
    use objc2_foundation::{NSProcessInfo, NSProcessInfoThermalState as State};
    match NSProcessInfo::processInfo().thermalState() {
        State::Nominal => Ok(Thermal::Nominal),
        State::Fair => Ok(Thermal::Fair),
        State::Serious => Ok(Thermal::Serious),
        State::Critical => Ok(Thermal::Critical),
        _ => Err(Issue::Unsupported),
    }
}
#[derive(Default)]
pub struct HardwareSampler {
    energy: Energy,
    battery: battery::Watch,
    frequency: Option<Metric<Frequency>>,
    cached: Option<(Stamp, Hardware)>,
}
impl HardwareSampler {
    pub fn sample(&mut self, now: Stamp, period: Duration) -> Hardware {
        if let Some((at, data)) = self.cached {
            let dt = now.continuous.saturating_sub(at.continuous);
            if dt.abs_diff(now.awake.saturating_sub(at.awake)) > Duration::from_millis(10) {
                self.battery = Default::default();
            } else if dt < period {
                return data;
            }
        }
        let gpu = single(Selector::Class(c"IOAccelerator"), c"PerformanceStatistics");
        let field = |name| {
            gpu.as_ref()
                .map_err(|e| *e)
                .and_then(|d| number(d, &key(name)?))
        };
        let state = single(Selector::Class(c"H11ANEIn"), c"IOPowerManagement").and_then(|d| {
            let value = number(&d, &key(c"CurrentPowerState")?)?;
            if value > number(&d, &key(c"MaxPowerState")?)? {
                return Err(Issue::InvalidData);
            }
            Ok(value)
        });
        let [cpu_watts, gpu_watts] = collect("energy", [Err(Issue::Unsupported); 2], || {
            self.energy.sample(now, period)
        });
        let data = Hardware {
            cpu_watts,
            gpu_watts,
            thermal: thermal(),
            battery: collect("battery", Err(Issue::Unsupported), || {
                self.battery.sample(now.continuous)
            }),
            sensors: collect("smc", Err(Issue::Unsupported), smc::sample),
            gpu_driver_percent: field(c"Device Utilization %").and_then(|v| {
                if v <= 100 {
                    Ok(v)
                } else {
                    Err(Issue::InvalidData)
                }
            }),
            gpu_system_bytes: field(c"In use system memory"),
            gpu_active_mhz: collect("frequency", Err(Issue::Unsupported), || {
                self.frequency
                    .get_or_insert_with(Frequency::open)
                    .as_mut()
                    .map_err(|e| *e)
                    .and_then(|f| f.sample(now, period))
            }),
            ane_power_state: state,
            ane_activity_percent: Err(Issue::Unsupported),
        };
        self.cached = Some((now, data));
        data
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn energy_requires_progress() {
        let dt = Duration::from_secs(2);
        assert_eq!(power(5, 3005, dt, 1e3), Ok(1.5));
        assert_eq!(power(0, 500_000_000, dt, 1e9), Ok(0.25));
        assert_eq!(power(5, 5, dt, 1e3), Err(Issue::NoTicks));
        assert_eq!(power(5, 4, dt, 1e3), Err(Issue::Reset));
    }
    #[test]
    fn energy_rejects_sleep() {
        let t = |s| Duration::from_secs(s);
        let a = Stamp {
            awake: t(1),
            continuous: t(1),
        };
        let b = Stamp {
            awake: t(10),
            continuous: t(11),
        };
        assert_eq!(interval(a, b, t(10)), Err(Issue::Stale));
    }
    #[test]
    fn active_weight_excludes_off() {
        let mut hz = [400_000_000; 8];
        hz[1] = 800_000_000;
        assert_eq!(average(hz, [0; 9], [100, 3, 1, 0, 0, 0, 0, 0, 0]), Ok(500.));
    }
    #[test]
    fn no_fabricated_clock() {
        assert_eq!(
            average([1; 8], [0; 9], [1, 0, 0, 0, 0, 0, 0, 0, 0]),
            Err(Issue::NoTicks)
        );
        assert_eq!(average([1; 8], [1; 9], [0; 9]), Err(Issue::Reset));
    }
}
