//! Read only kernel process metadata. The executable path is read solely so
//! the UI can look up the owning app's icon; no argv or environment is read.
use crate::Host;
use lull_model::{Io, Issue, Metric, Process, Processes};
use std::mem::{MaybeUninit, size_of};

fn error() -> Issue {
    match std::io::Error::last_os_error().raw_os_error().unwrap_or(-1) {
        libc::EPERM | libc::EACCES => Issue::PermissionDenied,
        libc::ESRCH | libc::ENOENT => Issue::Gone,
        n => Issue::Os(n),
    }
}

fn pids() -> Metric<Vec<i32>> {
    let mut ids = vec![0i32; 2048];
    loop {
        // SAFETY: byte capacity passed to libproc; return value counts PIDs, not bytes.
        let count = unsafe {
            libc::proc_listallpids(
                ids.as_mut_ptr().cast(),
                (ids.len() * size_of::<i32>()) as i32,
            )
        };
        if count <= 0 {
            return Err(error());
        }
        if (count as usize) < ids.len() {
            ids.truncate(count as usize);
            return Ok(ids);
        }
        if ids.len() >= 131072 {
            return Err(Issue::InvalidData);
        }
        ids.resize(ids.len() * 2, 0);
    }
}

fn usage(pid: i32) -> Metric<libc::rusage_info_v2> {
    let mut info = MaybeUninit::<libc::rusage_info_v2>::zeroed();
    // SAFETY: flavor V2 selects the fixed record allocated above.
    if unsafe { libc::proc_pid_rusage(pid, libc::RUSAGE_INFO_V2, info.as_mut_ptr().cast()) } != 0 {
        return Err(error());
    }
    // SAFETY: libproc succeeded; integer-only V2 record.
    Ok(unsafe { info.assume_init() })
}

pub(super) fn label(bytes: &[libc::c_char]) -> String {
    let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    // SAFETY: signed and unsigned bytes have identical layout and lifetime.
    let raw = unsafe { std::slice::from_raw_parts(bytes.as_ptr().cast::<u8>(), end) };
    String::from_utf8_lossy(raw).into_owned()
}

impl Host {
    fn process(&self, pid: i32) -> Metric<Process> {
        let mut meta = MaybeUninit::<libc::proc_taskallinfo>::zeroed();
        let size = size_of::<libc::proc_taskallinfo>() as i32;
        // SAFETY: matching flavor, writable buffer and exact SDK byte length.
        let n = unsafe {
            libc::proc_pidinfo(
                pid,
                libc::PROC_PIDTASKALLINFO,
                0,
                meta.as_mut_ptr().cast(),
                size,
            )
        };
        if n <= 0 {
            return Err(error());
        }
        if n != size {
            return Err(Issue::InvalidData);
        }
        // SAFETY: exact-sized integer/byte record initialized by proc_pidinfo.
        let meta = unsafe { meta.assume_init() };
        let b = meta.pbsd;
        let r = usage(pid)?;
        let stamp = self.stamp();
        if b.pbi_pid != pid as u32 || r.ri_proc_exit_abstime != 0 {
            return Err(Issue::Gone);
        }
        let name = if b.pbi_name[0] == 0 {
            label(&b.pbi_comm)
        } else {
            label(&b.pbi_name)
        };
        let key = (pid, r.ri_proc_start_abstime);
        let exe_path = {
            let mut cache = self.paths.lock().unwrap_or_else(|p| p.into_inner());
            if let Some(path) = cache.get(&key) {
                path.clone()
            } else {
                let mut path = [0u8; 4096]; // PROC_PIDPATH_SIZE (PATH_MAX)
                // SAFETY: writable buffer of the exact size libproc expects.
                let plen =
                    unsafe { libc::proc_pidpath(pid, path.as_mut_ptr().cast(), path.len() as u32) };
                let path = if plen > 0 {
                    String::from_utf8_lossy(
                        &path[..path.iter().position(|&b| b == 0).unwrap_or(plen as usize)],
                    )
                    .into_owned()
                } else {
                    String::new()
                };
                if cache.len() > 4096 {
                    cache.clear();
                }
                cache.insert(key, path.clone());
                path
            }
        };
        let ticks = u128::from(r.ri_user_time) + u128::from(r.ri_system_time);
        let cpu_ns =
            u64::try_from(ticks * u128::from(self.base.numer) / u128::from(self.base.denom))
                .map_err(|_| Issue::InvalidData)?;
        Ok(Process {
            pid,
            ppid: b.pbi_ppid.try_into().map_err(|_| Issue::InvalidData)?,
            pgid: b.pbi_pgid.try_into().map_err(|_| Issue::InvalidData)?,
            uid: b.pbi_uid,
            name,
            exe_path,
            start_ticks: r.ri_proc_start_abstime,
            start_unix_us: b
                .pbi_start_tvsec
                .checked_mul(1_000_000)
                .and_then(|n| n.checked_add(b.pbi_start_tvusec))
                .ok_or(Issue::InvalidData)?,
            cpu_ns,
            footprint: r.ri_phys_footprint,
            resident_bytes: r.ri_resident_size,
            virtual_bytes: meta.ptinfo.pti_virtual_size,
            threads: meta
                .ptinfo
                .pti_threadnum
                .try_into()
                .map_err(|_| Issue::InvalidData)?,
            state: b.pbi_status,
            io: Io {
                read: r.ri_diskio_bytesread,
                written: r.ri_diskio_byteswritten,
            },
            stamp,
            cpu_percent: Err(Issue::Baseline),
            throughput: Err(Issue::Baseline),
        })
    }

    pub fn processes(&self) -> Metric<Processes> {
        let mut result = Processes::default();
        for pid in pids()?.into_iter().filter(|&p| p > 0) {
            match self.process(pid) {
                Ok(row) => result.rows.push(row),
                Err(Issue::PermissionDenied) => result.denied += 1,
                Err(Issue::Gone) => result.gone += 1,
                Err(e) => {
                    result.failed += 1;
                    result.first_error.get_or_insert(e);
                }
            }
        }
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn can_read_self() {
        let host = Host::new().unwrap();
        let pid = std::process::id() as i32;
        let scan = host.processes().unwrap();
        let row = scan.rows.iter().find(|p| p.pid == pid).unwrap();
        assert!(row.threads > 0 && row.footprint > 0 && row.start_unix_us > 0);
        assert!(!row.name.is_empty());
    }
    #[test]
    fn short_lived_process() {
        let host = Host::new().unwrap();
        let mut child = std::process::Command::new("/bin/sleep")
            .arg("0.2")
            .spawn()
            .unwrap();
        let id = child.id() as i32;
        assert!(host.process(id).is_ok());
        child.wait().unwrap();
        assert!(host.process(id).is_err());
    }
}
