//! Private IOReport ABI, resolved only after the hardware layout check.
use crate::registry::{Owned, key};
use core_foundation_sys::{
    array::{CFArrayGetCount, CFArrayGetTypeID, CFArrayGetValueAtIndex},
    base::{CFEqual, CFGetTypeID, CFTypeRef},
    dictionary::{CFDictionaryCreateMutableCopy, CFDictionaryGetTypeID, CFDictionaryGetValue},
};
use lull_model::{Issue, Metric};
use std::{ffi::c_void, ptr};
type Ref = CFTypeRef;
type CopyChannels = unsafe extern "C" fn(Ref, Ref, u64, u64, u64) -> Ref;
type Subscribe = unsafe extern "C" fn(Ref, *mut c_void, *mut Ref, u64, Ref) -> Ref;
type Samples = unsafe extern "C" fn(Ref, Ref, Ref) -> Ref;
type Name = unsafe extern "C" fn(Ref) -> Ref;
type Count = unsafe extern "C" fn(Ref) -> i32;
type State = unsafe extern "C" fn(Ref, i32) -> Ref;
type Residency = unsafe extern "C" fn(Ref, i32) -> i64;
struct Library(*mut c_void);
impl Drop for Library {
    fn drop(&mut self) {
        // SAFETY: one successful dlopen; all owned report objects drop first.
        unsafe {
            libc::dlclose(self.0);
        }
    }
}
pub(super) struct Subscription {
    handle: Owned,
    channels: Owned,
    samples: Samples,
    name: Name,
    count: Count,
    state: State,
    residency: Residency,
    energy: Option<(Name, Residency)>,
    _library: Library,
}
// SAFETY: caller must pass a nullable +1 CF reference.
unsafe fn owned(p: Ref) -> Metric<Owned> {
    if p.is_null() {
        Err(Issue::Unsupported)
    } else {
        Ok(Owned(p))
    }
}
impl Subscription {
    pub(super) fn open() -> Metric<Self> {
        Self::subscribe(false)
    }
    pub(super) fn energy() -> Metric<Self> {
        super::require_m2()?;
        Self::subscribe(true)
    }
    fn subscribe(energy: bool) -> Metric<Self> {
        let group = key(if energy {
            c"Energy Model"
        } else {
            c"GPU Stats"
        })?;
        let subgroup = key(c"GPU Performance States")?;
        // SAFETY: fixed system path and symbol signatures; library outlives all calls.
        unsafe {
            let raw = libc::dlopen(
                c"/usr/lib/libIOReport.dylib".as_ptr(),
                libc::RTLD_LOCAL | libc::RTLD_LAZY,
            );
            if raw.is_null() {
                return Err(Issue::Unsupported);
            }
            let library = Library(raw);
            macro_rules! resolve {
                ($name:expr,$ty:ty) => {{
                    let p = libc::dlsym(library.0, $name.as_ptr());
                    if p.is_null() {
                        return Err(Issue::Unsupported);
                    }
                    std::mem::transmute::<*mut c_void, $ty>(p)
                }};
            }
            let copy = resolve!(c"IOReportCopyChannelsInGroup", CopyChannels);
            let subscribe = resolve!(c"IOReportCreateSubscription", Subscribe);
            let samples = resolve!(c"IOReportCreateSamples", Samples);
            let name = resolve!(c"IOReportChannelGetChannelName", Name);
            let count = resolve!(c"IOReportStateGetCount", Count);
            let state = resolve!(c"IOReportStateGetNameForIndex", State);
            let residency = resolve!(c"IOReportStateGetResidency", Residency);
            let energy = if energy {
                Some((
                    resolve!(c"IOReportChannelGetUnitLabel", Name),
                    resolve!(c"IOReportSimpleGetIntegerValue", Residency),
                ))
            } else {
                None
            };
            let list = owned(copy(
                group.0,
                if energy.is_some() {
                    ptr::null()
                } else {
                    subgroup.0
                },
                0,
                0,
                0,
            ))?;
            if CFGetTypeID(list.0) != CFDictionaryGetTypeID() {
                return Err(Issue::Unsupported);
            }
            let mutable =
                owned(CFDictionaryCreateMutableCopy(ptr::null(), 0, list.0.cast()).cast())?;
            let mut out = ptr::null();
            let handle = owned(subscribe(
                ptr::null(),
                mutable.0.cast_mut(),
                &mut out,
                0,
                ptr::null(),
            ));
            let channels = owned(out)?;
            if CFGetTypeID(channels.0) != CFDictionaryGetTypeID() {
                return Err(Issue::Unsupported);
            }
            Ok(Self {
                handle: handle?,
                channels,
                samples,
                name,
                count,
                state,
                residency,
                energy,
                _library: library,
            })
        }
    }
    pub(super) fn read(&self) -> Metric<[u64; 9]> {
        if self.energy.is_some() {
            return Err(Issue::Unsupported);
        }
        let channels = key(c"IOReportChannels")?;
        let target = key(c"GPUPH")?;
        // SAFETY: samples owns all borrowed fields. Check containers, channel,
        // state count and ordering before using residency counters.
        unsafe {
            let data = owned((self.samples)(self.handle.0, self.channels.0, ptr::null()))?;
            if CFGetTypeID(data.0) != CFDictionaryGetTypeID() {
                return Err(Issue::Unsupported);
            }
            let array = CFDictionaryGetValue(data.0.cast(), channels.0);
            if array.is_null()
                || CFGetTypeID(array) != CFArrayGetTypeID()
                || CFArrayGetCount(array.cast()) != 1
            {
                return Err(Issue::Unsupported);
            }
            let d = CFArrayGetValueAtIndex(array.cast(), 0);
            if d.is_null() || CFGetTypeID(d) != CFDictionaryGetTypeID() {
                return Err(Issue::InvalidData);
            }
            let label = (self.name)(d);
            if label.is_null() || CFEqual(label, target.0) == 0 || (self.count)(d) != 16 {
                return Err(Issue::Unsupported);
            }
            let mut values = [0; 9];
            for (i, expected) in [
                c"OFF", c"P1", c"P2", c"P3", c"P4", c"P5", c"P6", c"P7", c"P8", c"P9", c"P10",
                c"P11", c"P12", c"P13", c"P14", c"P15",
            ]
            .iter()
            .enumerate()
            {
                let label = (self.state)(d, i as i32);
                if label.is_null() || CFEqual(label, key(expected)?.0) == 0 {
                    return Err(Issue::Unsupported);
                }
                let ticks = (self.residency)(d, i as i32);
                if let Some(slot) = values.get_mut(i) {
                    *slot = ticks.try_into().map_err(|_| Issue::InvalidData)?;
                } else if ticks != 0 {
                    return Err(Issue::Unsupported);
                }
            }
            Ok(values)
        }
    }

    pub(super) fn counters(&self) -> Metric<[Metric<u64>; 2]> {
        let (unit, value) = self.energy.ok_or(Issue::Unsupported)?;
        let names = [key(c"CPU Energy")?, key(c"GPU Energy")?];
        let units = [key(c"mJ")?, key(c"nJ")?];
        let mut result = [Err(Issue::Unsupported); 2];
        let mut seen = [false; 2];
        // SAFETY: the retained sample owns all entries. Accept exact channel
        // names and units only; do not mix aggregate and per-core counters.
        unsafe {
            let data = owned((self.samples)(self.handle.0, self.channels.0, ptr::null()))?;
            if CFGetTypeID(data.0) != CFDictionaryGetTypeID() {
                return Err(Issue::Unsupported);
            }
            let array = CFDictionaryGetValue(data.0.cast(), key(c"IOReportChannels")?.0);
            if array.is_null() || CFGetTypeID(array) != CFArrayGetTypeID() {
                return Err(Issue::Unsupported);
            }
            let count = CFArrayGetCount(array.cast());
            if !(1..=4096).contains(&count) {
                return Err(Issue::Unsupported);
            }
            for i in 0..count {
                let d = CFArrayGetValueAtIndex(array.cast(), i);
                if d.is_null() || CFGetTypeID(d) != CFDictionaryGetTypeID() {
                    return Err(Issue::InvalidData);
                }
                let label = (self.name)(d);
                if label.is_null() {
                    continue;
                }
                for j in 0..2 {
                    if CFEqual(label, names[j].0) == 0 {
                        continue;
                    }
                    let u = unit(d);
                    if seen[j] || u.is_null() || CFEqual(u, units[j].0) == 0 {
                        result[j] = Err(Issue::Unsupported);
                    } else {
                        result[j] = value(d, 0).try_into().map_err(|_| Issue::InvalidData);
                    }
                    seen[j] = true;
                }
            }
        }
        Ok(result)
    }
}
