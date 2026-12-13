use core_foundation_sys::{
    base::{CFAllocatorRef, CFGetTypeID, CFRelease, CFTypeRef},
    dictionary::{
        CFDictionaryGetTypeID, CFDictionaryGetValue, CFDictionaryRef, CFMutableDictionaryRef,
    },
    number::{CFNumberGetTypeID, CFNumberGetValue, kCFNumberSInt64Type},
    string::{CFStringCreateWithCString, CFStringRef, kCFStringEncodingUTF8},
};
use lull_model::{Issue, Metric};
use std::{
    ffi::{CStr, c_char},
    ptr,
};

// Public IOKitLib.h functions only. Object handles are Mach port names.
#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    fn IOServiceNameMatching(name: *const c_char) -> CFMutableDictionaryRef;
    pub(crate) fn IOServiceMatching(name: *const c_char) -> CFMutableDictionaryRef;
    fn IOServiceGetMatchingServices(
        port: u32,
        matching: CFDictionaryRef,
        iterator: *mut u32,
    ) -> i32;
    fn IOIteratorNext(iterator: u32) -> u32;
    fn IOIteratorIsValid(iterator: u32) -> libc::boolean_t;
    fn IOObjectRelease(object: u32) -> i32;
    fn IORegistryEntryGetRegistryEntryID(entry: u32, id: *mut u64) -> i32;
    fn IORegistryEntryCreateCFProperty(
        entry: u32,
        key: CFStringRef,
        allocator: CFAllocatorRef,
        options: u32,
    ) -> CFTypeRef;
}

struct Object(u32);
impl Drop for Object {
    fn drop(&mut self) {
        // SAFETY: exactly one owned iterator/service reference.
        if let Err(e) = crate::check(unsafe { IOObjectRelease(self.0) }) {
            eprintln!("Lull: IOKit release: {e:?}");
        }
    }
}

pub(crate) struct Owned(pub(crate) CFTypeRef);
impl Drop for Owned {
    fn drop(&mut self) {
        // SAFETY: only non-null Create results are wrapped.
        unsafe { CFRelease(self.0) }
    }
}
pub(crate) fn key(s: &CStr) -> Metric<Owned> {
    // SAFETY: null allocator selects default; input is a terminated UTF-8 key.
    let p = unsafe { CFStringCreateWithCString(ptr::null(), s.as_ptr(), kCFStringEncodingUTF8) };
    if p.is_null() {
        return Err(Issue::InvalidData);
    }
    Ok(Owned(p.cast()))
}

pub(crate) fn number(dict: &Owned, key: &Owned) -> Metric<u64> {
    integer(dict, key)?
        .try_into()
        .map_err(|_| Issue::InvalidData)
}
pub(crate) fn integer(dict: &Owned, key: &Owned) -> Metric<i64> {
    // SAFETY: CF type checks precede conversions. Borrowed number lives as long as dict.
    unsafe {
        if CFGetTypeID(dict.0) != CFDictionaryGetTypeID() {
            return Err(Issue::InvalidData);
        }
        let n = CFDictionaryGetValue(dict.0.cast(), key.0);
        if n.is_null() {
            return Err(Issue::Unsupported);
        }
        scalar(n)
    }
}
// SAFETY: n must be a non-null live CF object.
pub(crate) unsafe fn scalar(n: CFTypeRef) -> Metric<i64> {
    let mut value = 0i64;
    unsafe {
        if CFGetTypeID(n) != CFNumberGetTypeID()
            || !CFNumberGetValue(
                n.cast(),
                kCFNumberSInt64Type,
                ptr::from_mut(&mut value).cast(),
            )
        {
            return Err(Issue::InvalidData);
        }
    }
    Ok(value)
}

pub(crate) enum Selector {
    Class(&'static CStr),
    Name(&'static CStr),
}
pub(crate) fn properties(selector: Selector, property: &CStr) -> Metric<Vec<(u64, Owned)>> {
    let stats = key(property)?;
    let mut iterator = 0;
    // SAFETY: matching dictionary is consumed by GetMatchingServices even on failure.
    unsafe {
        let matching = match selector {
            Selector::Class(c) => IOServiceMatching(c.as_ptr()),
            Selector::Name(n) => IOServiceNameMatching(n.as_ptr()),
        };
        if matching.is_null() {
            return Err(Issue::Unsupported);
        }
        crate::check(IOServiceGetMatchingServices(0, matching, &mut iterator))?;
    }
    if iterator == 0 {
        return Err(Issue::Unsupported);
    }
    let iterator = Object(iterator);
    let mut out = Vec::new();
    loop {
        // SAFETY: live iterator. Nonzero result transfers a service reference.
        let entry = unsafe { IOIteratorNext(iterator.0) };
        if entry == 0 {
            break;
        }
        let service = Object(entry);
        let mut id = 0;
        // SAFETY: valid service and CFString, valid output for registry ID.
        let dict = unsafe {
            crate::check(IORegistryEntryGetRegistryEntryID(service.0, &mut id))?;
            IORegistryEntryCreateCFProperty(service.0, stats.0.cast(), ptr::null(), 0)
        };
        if dict.is_null() {
            return Err(Issue::Unsupported);
        }
        let dict = Owned(dict);
        out.push((id, dict));
    }
    // SAFETY: iterator remains owned until this function returns.
    if unsafe { IOIteratorIsValid(iterator.0) } == 0 {
        return Err(Issue::Stale);
    }
    if out.is_empty() {
        return Err(Issue::Unsupported);
    }
    Ok(out)
}
