//! Experimental AppleSMC read-only keys. No key enumeration or fan control.
use crate::registry::IOServiceMatching;
use lull_model::{Issue, Metric, Sensors};
use std::{ffi::c_void, mem::size_of, ptr};

#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    fn IOServiceGetMatchingService(
        port: u32,
        matching: core_foundation_sys::dictionary::CFDictionaryRef,
    ) -> u32;
    fn IOServiceOpen(service: u32, task: u32, kind: u32, connection: *mut u32) -> i32;
    fn IOObjectRelease(service: u32) -> i32;
    fn IOServiceClose(connection: u32) -> i32;
    fn IOConnectCallStructMethod(
        connection: u32,
        selector: u32,
        input: *const c_void,
        input_len: usize,
        output: *mut c_void,
        output_len: *mut usize,
    ) -> i32;
}
#[repr(C)]
#[derive(Default)]
struct Message {
    key: u32,
    version: [u8; 8],
    limits: [u32; 4],
    size: u32,
    kind: u32,
    attributes: [u8; 4],
    result: u8,
    status: u8,
    command: u8,
    pad: u8,
    data: u32,
    bytes: [u8; 32],
}
const _: () = assert!(size_of::<Message>() == 80 && std::mem::offset_of!(Message, bytes) == 48);
struct Connection(u32);
impl Drop for Connection {
    fn drop(&mut self) {
        // SAFETY: unique open connection.
        unsafe {
            IOServiceClose(self.0);
        }
    }
}
impl Connection {
    fn open() -> Metric<Self> {
        // SAFETY: service lookup consumes matching; release even on open error.
        unsafe {
            let matching = IOServiceMatching(c"AppleSMC".as_ptr());
            if matching.is_null() {
                return Err(Issue::Unsupported);
            }
            let service = IOServiceGetMatchingService(0, matching);
            if service == 0 {
                return Err(Issue::Unsupported);
            }
            let mut handle = 0;
            let status = IOServiceOpen(service, mach2::traps::mach_task_self(), 0, &mut handle);
            IOObjectRelease(service);
            crate::check(status)?;
            if handle == 0 {
                return Err(Issue::Unsupported);
            }
            Ok(Self(handle))
        }
    }
    fn request(&self, key: &[u8; 4], size: Option<u32>) -> Metric<Message> {
        let input = Message {
            key: u32::from_be_bytes(*key),
            command: if size.is_some() { 5 } else { 9 },
            size: size.unwrap_or(0),
            ..Default::default()
        };
        let mut out = Message::default();
        let mut len = size_of::<Message>();
        // SAFETY: fixed layout buffers; only key metadata (9) and value reads (5).
        crate::check(unsafe {
            IOConnectCallStructMethod(
                self.0,
                2,
                ptr::from_ref(&input).cast(),
                len,
                ptr::from_mut(&mut out).cast(),
                &mut len,
            )
        })?;
        if len != size_of::<Message>() {
            return Err(Issue::InvalidData);
        }
        if out.result != 0 {
            return Err(Issue::Unsupported);
        }
        Ok(out)
    }
    fn value(&self, key: &[u8; 4], kind: &[u8; 4], size: u32) -> Metric<[u8; 32]> {
        let info = self.request(key, None)?;
        if info.kind != u32::from_be_bytes(*kind) || info.size != size || size > 32 {
            return Err(Issue::Unsupported);
        }
        Ok(self.request(key, Some(size))?.bytes)
    }
    fn float(&self, key: &[u8; 4]) -> Metric<f64> {
        let bytes = self.value(key, b"flt ", 4)?;
        let v = f32::from_le_bytes(bytes[..4].try_into().unwrap());
        if !v.is_finite() {
            return Err(Issue::InvalidData);
        }
        Ok(v.into())
    }
    fn temperature(&self, group: &str, keys: &[&[u8; 4]]) -> Metric<f64> {
        super::collect(group, Err(Issue::Unsupported), || {
            let mut total = 0.;
            let mut count = 0;
            for key in keys {
                match self.float(key) {
                    Ok(v) if (1.0..=130.0).contains(&v) => {
                        total += v;
                        count += 1;
                    }
                    Ok(_) => return Err(Issue::InvalidData),
                    Err(Issue::Unsupported) => continue,
                    Err(e) => return Err(e),
                }
            }
            if count == 0 {
                return Err(Issue::Unsupported);
            }
            Ok(total / count as f64)
        })
    }
}
fn range(value: f64, max: f64) -> Metric<f64> {
    if (0.0..=max).contains(&value) {
        Ok(value)
    } else {
        Err(Issue::InvalidData)
    }
}
pub(super) fn sample() -> Metric<Sensors> {
    super::require_m2()?;
    let c = Connection::open()?;
    let fan_count = c.value(b"FNum", b"ui8 ", 1).and_then(|b| {
        if b[0] <= 8 {
            Ok(b[0])
        } else {
            Err(Issue::InvalidData)
        }
    });
    Ok(Sensors {
        cpu_mean_c: c.temperature(
            "cpu",
            &[
                b"Tp01", b"Tp05", b"Tp09", b"Tp0D", b"Tp0X", b"Tp0b", b"Tp0f", b"Tp0j", b"Tp1h",
                b"Tp1t", b"Tp1p", b"Tp1l",
            ],
        ),
        gpu_mean_c: c.temperature("gpu", &[b"Tg0f", b"Tg0j"]),
        system_watts: c.float(b"PSTR").and_then(|v| range(v, 500.)),
        fan_count,
        first_fan_rpm: fan_count.and_then(|n| {
            if n == 0 {
                Err(Issue::Unsupported)
            } else {
                range(c.float(b"F0Ac")?, 20000.)
            }
        }),
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reject_sensor_sentinels() {
        for v in [-1., f64::NAN, f64::INFINITY, 65535.] {
            assert_eq!(range(v, 20000.), Err(Issue::InvalidData))
        }
        assert_eq!(range(0., 20000.), Ok(0.));
    }
}
