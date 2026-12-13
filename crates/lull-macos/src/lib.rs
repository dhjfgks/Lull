//! macOS acquisition boundary. Only the sampling thread owns a Host.
mod hardware;
mod pressure;
mod registry;
pub use hardware::HardwareSampler;
mod storage;
pub use storage::{capacity, devices};
mod network;
mod process;
use lull_model::{Issue, Memory, Metric, Stamp, Swap, Ticks, Vm};
use mach2::{
    host_info::HOST_VM_INFO64_COUNT,
    mach_host::{host_processor_info, host_statistics64},
    mach_init::mach_host_self,
    mach_port::mach_port_deallocate,
    mach_time::*,
    traps::mach_task_self,
    vm::mach_vm_deallocate,
    vm_statistics::vm_statistics64,
};
pub use network::Interfaces;
use std::{
    collections::HashMap,
    ffi::CStr,
    mem::{offset_of, size_of},
    ptr,
    sync::Mutex,
    time::Duration,
};

fn check(code: i32) -> Metric<()> {
    if code == 0 {
        Ok(())
    } else {
        Err(Issue::Mach(code))
    }
}

/// Send a termination signal to one process. PID 1 is refused; the caller
/// is responsible for confirming the action and for not signalling itself.
pub fn signal(pid: i32, force: bool) -> Metric<()> {
    if pid <= 1 {
        return Err(Issue::PermissionDenied);
    }
    let sig = if force { libc::SIGKILL } else { libc::SIGTERM };
    // SAFETY: kill takes plain integers; the PID is checked above.
    if unsafe { libc::kill(pid, sig) } == 0 {
        Ok(())
    } else {
        Err(
            match std::io::Error::last_os_error().raw_os_error().unwrap_or(-1) {
                libc::EPERM | libc::EACCES => Issue::PermissionDenied,
                libc::ESRCH | libc::ENOENT => Issue::Gone,
                n => Issue::Os(n),
            },
        )
    }
}

pub struct Host {
    port: u32,
    base: mach_timebase_info,
    page: u64,
    total: Metric<u64>,
    /// Executable paths keyed by PID + start time. Paths rarely change and
    /// proc_pidpath is one syscall per process per scan.
    paths: Mutex<HashMap<(i32, u64), String>>,
}

impl Host {
    pub fn new() -> Metric<Self> {
        let mut base = mach_timebase_info::default();
        // SAFETY: writable SDK record; sysconf has no pointer parameters.
        let page = unsafe {
            check(mach_timebase_info(&mut base))?;
            libc::sysconf(libc::_SC_PAGESIZE)
        };
        if page <= 0 || base.denom == 0 || base.numer == 0 {
            return Err(Issue::InvalidData);
        }
        let mut total = 0u64;
        // SAFETY: hw.memsize returns an unsigned 64-bit byte count.
        let total = unsafe { sysctl_read(c"hw.memsize", &mut total) }.map(|_| total);
        // SAFETY: obtains one host send right, released in Drop.
        let port = unsafe { mach_host_self() };
        if port == 0 {
            return Err(Issue::InvalidData);
        }
        Ok(Self {
            port,
            base,
            page: page as u64,
            total,
            paths: Mutex::new(HashMap::new()),
        })
    }

    pub fn stamp(&self) -> Stamp {
        let ns = |t: u64| {
            Duration::from_nanos(
                (u128::from(t) * u128::from(self.base.numer) / u128::from(self.base.denom)) as u64,
            )
        };
        // SAFETY: both system clocks take no parameters.
        unsafe {
            Stamp {
                continuous: ns(mach_continuous_time()),
                awake: ns(mach_absolute_time()),
            }
        }
    }

    pub fn ticks(&self) -> Metric<Vec<Ticks>> {
        let (mut cores, mut ptr, mut words) = (0, ptr::null_mut(), 0);
        // SAFETY: self owns a live host right, all three outputs are writable.
        unsafe {
            check(host_processor_info(
                self.port,
                libc::PROCESSOR_CPU_LOAD_INFO,
                &mut cores,
                &mut ptr,
                &mut words,
            ))?;
        }
        if ptr.is_null() {
            return Err(Issue::InvalidData);
        }
        let bytes = u64::from(words) * 4;
        let result = if cores > 0 && u64::from(cores) * 4 == u64::from(words) {
            // SAFETY: Mach returns a page-aligned array of four natural_t per core.
            Ok(unsafe { std::slice::from_raw_parts(ptr.cast::<Ticks>(), cores as usize) }.to_vec())
        } else {
            Err(Issue::InvalidData)
        };
        // SAFETY: free the original out-of-line Mach mapping after copying, including malformed counts.
        unsafe {
            check(mach_vm_deallocate(mach_task_self(), ptr as u64, bytes))?;
        }
        result
    }

    fn vm(&self) -> Metric<Vm> {
        let mut v = vm_statistics64::default();
        let mut count = HOST_VM_INFO64_COUNT;
        // SAFETY: initialized versioned record, capacity in integer_t units.
        unsafe {
            check(host_statistics64(
                self.port,
                libc::HOST_VM_INFO64,
                ptr::from_mut(&mut v).cast(),
                &mut count,
            ))?;
        }
        if (count as usize) * 4 < offset_of!(vm_statistics64, internal_page_count) + 4 {
            return Err(Issue::InvalidData);
        }
        let bytes = |pages: u32| u64::from(pages) * self.page;
        Ok(Vm {
            swap_in_pages: v.swapins,
            swap_out_pages: v.swapouts,
            pageout_pages: v.pageouts,
            page_size: self.page,
            free: bytes(
                v.free_count
                    .checked_sub(v.speculative_count)
                    .ok_or(Issue::InvalidData)?,
            ),
            speculative: bytes(v.speculative_count),
            active: bytes(v.active_count),
            inactive: bytes(v.inactive_count),
            wired: bytes(v.wire_count),
            compressed: bytes(v.compressor_page_count),
            purgeable: bytes(v.purgeable_count),
            external: bytes(v.external_page_count),
            internal: bytes(v.internal_page_count),
        })
    }

    pub fn memory(&self) -> Memory {
        // SAFETY: xsw_usage contains only integer fields valid at zero.
        let mut swap: libc::xsw_usage = unsafe { std::mem::zeroed() };
        Memory {
            pressure: pressure::read(),
            total: self.total,
            vm: self.vm(),
            // SAFETY: vm.swapusage returns the SDK xsw_usage layout.
            swap: unsafe { sysctl_read(c"vm.swapusage", &mut swap) }.map(|_| Swap {
                used: swap.xsu_used,
                total: swap.xsu_total,
            }),
        }
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        // SAFETY: release exactly the send right acquired in new, not the task port.
        if let Err(e) = check(unsafe { mach_port_deallocate(mach_task_self(), self.port) }) {
            eprintln!("Lull: host release: {e:?}");
        }
    }
}

/// # Safety
/// T must match the named sysctl and admit every output byte pattern.
unsafe fn sysctl_read<T>(name: &CStr, value: &mut T) -> Metric<()> {
    let mut len = size_of::<T>();
    // SAFETY: callers use integer-only SDK records, exact writable size, no new value.
    let rc = unsafe {
        libc::sysctlbyname(
            name.as_ptr(),
            ptr::from_mut(value).cast(),
            &mut len,
            ptr::null_mut(),
            0,
        )
    };
    if rc != 0 {
        return Err(Issue::Sysctl(
            std::io::Error::last_os_error().raw_os_error().unwrap_or(-1),
        ));
    }
    if len != size_of::<T>() {
        return Err(Issue::InvalidData);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn signal_refuses_init() {
        assert!(matches!(signal(1, false), Err(Issue::PermissionDenied)));
        assert!(matches!(signal(0, true), Err(Issue::PermissionDenied)));
    }

    #[test]
    fn live_host() {
        let host = Host::new().unwrap();
        assert!(!host.ticks().unwrap().is_empty());
        let m = host.memory();
        let vm = m.vm.unwrap();
        assert!(vm.page_size.is_power_of_two());
        assert!(vm.wired <= m.total.unwrap());
        let swap = m.swap.unwrap();
        assert!(swap.used <= swap.total);
    }
}
