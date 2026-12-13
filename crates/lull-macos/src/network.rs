//! Join AF_LINK identities with 64-bit kernel statistics, not 32-bit if_data.
use lull_model::{Counters, Interface, Issue, Metric};
use std::{ffi::CStr, mem::size_of, ptr};

#[derive(Default)]
pub struct Interfaces {
    buffer: Vec<u8>,
}

fn errno() -> Issue {
    Issue::Sysctl(std::io::Error::last_os_error().raw_os_error().unwrap_or(-1))
}

impl Interfaces {
    pub fn read(&mut self) -> Metric<Vec<Interface>> {
        let mut mib = [libc::CTL_NET, libc::PF_ROUTE, 0, 0, libc::NET_RT_IFLIST2, 0];
        if self.buffer.is_empty() {
            self.buffer.resize(16384, 0);
        }
        loop {
            let mut len = self.buffer.len();
            // SAFETY: six integer selectors, initialized writable scratch space; no write to the system.
            let rc = unsafe {
                libc::sysctl(
                    mib.as_mut_ptr(),
                    6,
                    self.buffer.as_mut_ptr().cast(),
                    &mut len,
                    ptr::null_mut(),
                    0,
                )
            };
            if rc == 0 {
                let data = self.buffer.get(..len).ok_or(Issue::InvalidData)?;
                return decode(data);
            }
            let error = errno();
            if error != Issue::Sysctl(libc::ENOMEM) || self.buffer.len() >= 4 * 1024 * 1024 {
                return Err(error);
            }
            self.buffer.resize(self.buffer.len() * 2, 0);
        }
    }
}

fn records(mut bytes: &[u8]) -> Metric<Vec<(u16, Counters)>> {
    let mut out = Vec::new();
    while !bytes.is_empty() {
        let [a, b, version, kind, ..] = bytes else {
            return Err(Issue::InvalidData);
        };
        let len = u16::from_ne_bytes([*a, *b]) as usize;
        if len < 4 || len > bytes.len() {
            return Err(Issue::InvalidData);
        }
        if i32::from(*kind) == libc::RTM_IFINFO2 {
            if i32::from(*version) != libc::RTM_VERSION || len < size_of::<libc::if_msghdr2>() {
                return Err(Issue::InvalidData);
            }
            // SAFETY: checked message length and version; integer-only SDK layout may be unaligned.
            let header = unsafe { bytes.as_ptr().cast::<libc::if_msghdr2>().read_unaligned() };
            let d = header.ifm_data;
            out.push((
                header.ifm_index,
                Counters {
                    rx_bytes: d.ifi_ibytes,
                    tx_bytes: d.ifi_obytes,
                    rx_packets: d.ifi_ipackets,
                    tx_packets: d.ifi_opackets,
                    rx_errors: d.ifi_ierrors,
                    tx_errors: d.ifi_oerrors,
                },
            ));
        }
        bytes = &bytes[len..];
    }
    Ok(out)
}

struct List(*mut libc::ifaddrs);
impl Drop for List {
    fn drop(&mut self) {
        // SAFETY: one non-null list from successful getifaddrs, released once.
        unsafe { libc::freeifaddrs(self.0) }
    }
}

fn decode(data: &[u8]) -> Metric<Vec<Interface>> {
    let counters = records(data)?;
    let mut head = ptr::null_mut();
    // SAFETY: writable pointer for the system-owned linked list.
    if unsafe { libc::getifaddrs(&mut head) } != 0 {
        return Err(errno());
    }
    if head.is_null() {
        return Err(Issue::InvalidData);
    }
    let list = List(head);
    let mut next = list.0;
    let mut out = Vec::with_capacity(counters.len());
    // SAFETY: list lives through iteration. AF_LINK addresses start with
    // length, family and a native u16 index. No address payload is read.
    unsafe {
        while let Some(item) = next.as_ref() {
            next = item.ifa_next;
            let addr = item.ifa_addr;
            if addr.is_null()
                || item.ifa_name.is_null()
                || (*addr).sa_len < 4
                || i32::from((*addr).sa_family) != libc::AF_LINK
            {
                continue;
            }
            let index =
                ptr::addr_of!((*addr.cast::<libc::sockaddr_dl>()).sdl_index).read_unaligned();
            let Some((_, counts)) = counters.iter().find(|(id, _)| *id == index) else {
                continue;
            };
            let flags = item.ifa_flags as i32;
            out.push(Interface {
                index,
                name: CStr::from_ptr(item.ifa_name).to_string_lossy().into_owned(),
                up: flags & libc::IFF_UP != 0 && flags & libc::IFF_RUNNING != 0,
                loopback: flags & libc::IFF_LOOPBACK != 0,
                counters: *counts,
            });
        }
    }
    if out.is_empty() {
        return Err(Issue::InvalidData);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn malformed_records() {
        for buf in [&[0, 0, 0, 0][..], &[1], &[10, 0, 5, 18], &[4, 0, 5, 18]] {
            assert!(records(buf).is_err());
        }
    }
    #[test]
    fn loopback_is_separate() {
        let links = Interfaces::default().read().unwrap();
        assert!(links.iter().any(|l| l.loopback && l.up));
    }
}
