//! External two-point probe. Never linked into the menu bar app.
use std::{
    io,
    mem::MaybeUninit,
    time::{Duration, Instant},
};

fn read(pid: i32) -> io::Result<libc::rusage_info_v0> {
    let mut info = MaybeUninit::<libc::rusage_info_v0>::uninit();
    // SAFETY: RUSAGE_INFO_V0 selects precisely this writable SDK layout.
    let rc = unsafe { libc::proc_pid_rusage(pid, libc::RUSAGE_INFO_V0, info.as_mut_ptr().cast()) };
    if rc != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: success means libproc filled this fixed-size record.
    Ok(unsafe { info.assume_init() })
}

fn cpu_ms(ticks: u64, base: mach2::mach_time::mach_timebase_info) -> f64 {
    ticks as f64 * f64::from(base.numer) / f64::from(base.denom) / 1e6
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let pid: i32 = args
        .next()
        .ok_or("usage: lull-bench PID [seconds]")?
        .parse()?;
    let seconds = args.next().as_deref().unwrap_or("30").parse()?;
    if pid <= 0 || !(1..=86400).contains(&seconds) || args.next().is_some() {
        return Err("expected positive PID and 1..86400 seconds".into());
    }
    let mut base = mach2::mach_time::mach_timebase_info { numer: 0, denom: 0 };
    // SAFETY: mach_timebase_info accepts a writable pointer to this SDK type.
    if unsafe { mach2::mach_time::mach_timebase_info(&mut base) } != 0 || base.denom == 0 {
        return Err("Mach timebase unavailable".into());
    }
    let a = read(pid)?;
    let start = Instant::now();
    std::thread::sleep(Duration::from_secs(seconds));
    let b = read(pid)?;
    let elapsed = start.elapsed().as_secs_f64();
    if a.ri_proc_start_abstime != b.ri_proc_start_abstime {
        return Err("PID reused".into());
    }
    let ms = cpu_ms(
        (b.ri_user_time - a.ri_user_time) + (b.ri_system_time - a.ri_system_time),
        base,
    );
    println!(
        "pid={pid} elapsed={elapsed:.3}s cpu={ms:.4}ms ({:.5}%) footprint={} -> {} bytes package_idle={} interrupt={} ({:.3}/s)",
        ms / elapsed / 10.,
        a.ri_phys_footprint,
        b.ri_phys_footprint,
        b.ri_pkg_idle_wkups - a.ri_pkg_idle_wkups,
        b.ri_interrupt_wkups - a.ri_interrupt_wkups,
        (b.ri_interrupt_wkups - a.ri_interrupt_wkups) as f64 / elapsed
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn apple_silicon_timebase() {
        assert_eq!(
            cpu_ms(
                24_000,
                mach2::mach_time::mach_timebase_info {
                    numer: 125,
                    denom: 3
                }
            ),
            1.
        );
    }
}
