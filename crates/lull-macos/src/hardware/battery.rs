//! IOPowerSources snapshots, invalidated by Darwin power-source notifications.
use crate::registry::{Owned, Selector, integer, key, scalar};
use core_foundation_sys::{
    array::*,
    base::{CFEqual, CFGetTypeID, CFRetain, CFTypeRef},
    dictionary::*,
    number::{CFBooleanGetTypeID, CFBooleanGetValue},
};
use lull_model::{Battery, Issue, Metric};
use std::{ffi::CStr, time::Duration};

#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    fn IOPSCopyPowerSourcesInfo() -> CFTypeRef;
    fn IOPSCopyPowerSourcesList(info: CFTypeRef) -> CFArrayRef;
    fn IOPSGetPowerSourceDescription(info: CFTypeRef, source: CFTypeRef) -> CFDictionaryRef;
    fn notify_register_check(name: *const libc::c_char, token: *mut i32) -> u32;
    fn notify_check(token: i32, changed: *mut i32) -> u32;
    fn notify_cancel(token: i32) -> u32;
}
struct Token(i32);
impl Drop for Token {
    fn drop(&mut self) {
        // SAFETY: the registration is owned exactly once.
        unsafe {
            notify_cancel(self.0);
        }
    }
}
#[derive(Default)]
pub(super) struct Watch {
    token: Option<Token>,
    last: Option<(Duration, Battery)>,
}
impl Watch {
    pub(super) fn sample(&mut self, now: Duration) -> Metric<Battery> {
        let mut changed = 1;
        // SAFETY: SDK kIOPSNotifyAnyPowerSource, valid output slots.
        unsafe {
            if self.token.is_none() {
                let mut t = 0;
                if notify_register_check(c"com.apple.system.powersources".as_ptr(), &mut t) == 0 {
                    self.token = Some(Token(t));
                }
            }
            if let Some(token) = &self.token {
                if notify_check(token.0, &mut changed) != 0 {
                    self.token = None;
                } else if changed == 0
                    && let Some((at, last)) = self.last
                    && now.saturating_sub(at) < Duration::from_secs(60)
                {
                    return Ok(last);
                }
            }
        }
        self.last = None;
        let value = read()?;
        self.last = Some((now, value));
        Ok(value)
    }
}
fn field(dict: &Owned, name: &CStr) -> Metric<CFTypeRef> {
    // SAFETY: borrowed entry lives with the retained dictionary.
    unsafe {
        if CFGetTypeID(dict.0) != CFDictionaryGetTypeID() {
            return Err(Issue::InvalidData);
        }
        let p = CFDictionaryGetValue(dict.0.cast(), key(name)?.0);
        if p.is_null() {
            Err(Issue::Unsupported)
        } else {
            Ok(p)
        }
    }
}
fn matches(dict: &Owned, name: &CStr, value: &CStr) -> Metric<bool> {
    // SAFETY: both objects are alive for the comparison.
    unsafe { Ok(CFEqual(field(dict, name)?, key(value)?.0) != 0) }
}
fn flag(dict: &Owned, name: &CStr) -> Metric<bool> {
    let value = field(dict, name)?;
    // SAFETY: checked type and retained owner.
    unsafe {
        if CFGetTypeID(value) != CFBooleanGetTypeID() {
            return Err(Issue::InvalidData);
        }
        Ok(CFBooleanGetValue(value.cast()))
    }
}
fn percent(current: i64, max: i64) -> Metric<f64> {
    if max <= 0 || !(0..=max).contains(&current) {
        return Err(Issue::InvalidData);
    }
    Ok(100. * current as f64 / max as f64)
}
fn remaining(minutes: i64) -> Metric<i64> {
    match minutes {
        -1 => Err(Issue::Unsupported),
        0..=10_000 => Ok(minutes),
        _ => Err(Issue::InvalidData),
    }
}
fn health(max_mah: i64, design_mah: i64) -> Metric<f64> {
    if design_mah <= 0 || max_mah <= 0 || max_mah > design_mah {
        return Err(Issue::InvalidData);
    }
    Ok(100. * max_mah as f64 / design_mah as f64)
}
fn watts(mv: i64, ma: i64) -> Metric<f64> {
    if !(1000..=30000).contains(&mv) || !(-30000..=30000).contains(&ma) {
        return Err(Issue::InvalidData);
    }
    Ok((mv * ma).abs() as f64 / 1e6)
}
fn read() -> Metric<Battery> {
    let mut found = None;
    // SAFETY: Copy results are owned; descriptions retained before releasing snapshot.
    unsafe {
        let info = IOPSCopyPowerSourcesInfo();
        if info.is_null() {
            return Err(Issue::Unsupported);
        }
        let info = Owned(info);
        let list = IOPSCopyPowerSourcesList(info.0);
        if list.is_null() {
            return Err(Issue::Unsupported);
        }
        let _list = Owned(list.cast());
        for i in 0..CFArrayGetCount(list) {
            let d = IOPSGetPowerSourceDescription(info.0, CFArrayGetValueAtIndex(list, i));
            if d.is_null() {
                continue;
            }
            let d = Owned(CFRetain(d.cast()));
            if matches(&d, c"Type", c"InternalBattery")? && flag(&d, c"Is Present")? {
                if found.is_some() {
                    return Err(Issue::Unsupported);
                }
                found = Some(d);
            }
        }
    }
    let d = found.ok_or(Issue::Unsupported)?;
    let num = |name| integer(&d, &key(name)?);
    let external = matches(&d, c"Power Source State", c"AC Power").and_then(|ac| {
        if ac || matches(&d, c"Power Source State", c"Battery Power")? {
            Ok(ac)
        } else {
            Err(Issue::Unsupported)
        }
    });
    let voltage = num(c"Voltage").or_else(|e| {
        if e != Issue::Unsupported {
            return Err(e);
        }
        let v = super::single(Selector::Class(c"AppleSmartBattery"), c"Voltage")?;
        // SAFETY: non-null property owned by v.
        unsafe { scalar(v.0) }
    });
    let capacity = |name: &CStr| -> Metric<i64> {
        // SAFETY: non-null property owned by the returned wrapper.
        unsafe { scalar(super::single(Selector::Class(c"AppleSmartBattery"), name)?.0) }
    };
    Ok(Battery {
        percent: num(c"Current Capacity").and_then(|n| percent(n, num(c"Max Capacity")?)),
        external,
        charging: flag(&d, c"Is Charging"),
        watts_abs: voltage.and_then(|v| watts(v, num(c"Current")?)),
        remaining_minutes: num(c"Time Remaining").and_then(remaining),
        health_percent: capacity(c"MaxCapacity")
            .and_then(|max| capacity(c"DesignCapacity").map(|design| (max, design)))
            .and_then(|(max, design)| health(max, design)),
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn capacity_requires_valid_scale() {
        assert_eq!(percent(30, 40), Ok(75.));
        for (n, m) in [(0, 0), (-1, 1), (11, 10)] {
            assert_eq!(percent(n, m), Err(Issue::InvalidData))
        }
    }
    #[test]
    fn battery_magnitude() {
        assert_eq!(watts(12000, -1500), Ok(18.));
        assert_eq!(watts(12000, 0), Ok(0.));
        assert_eq!(remaining(185), Ok(185));
        assert_eq!(remaining(-1), Err(Issue::Unsupported));
        assert!(remaining(-2).is_err());
        assert_eq!(health(4500, 5000), Ok(90.));
        assert!(health(5001, 5000).is_err());
        assert!(health(0, 5000).is_err());
        assert!(watts(0, 1).is_err());
        assert!(watts(12000, i64::MIN).is_err());
    }
}
