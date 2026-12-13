//! Only compiled in the diagnostic build. No runtime controls in normal builds.
use std::sync::OnceLock;

pub(super) fn run<T>(group: &str, skipped: T, read: impl FnOnce() -> T) -> T {
    static OFF: OnceLock<String> = OnceLock::new();
    let off = OFF.get_or_init(|| std::env::var("LULL_BENCH_OFF").unwrap_or_default());
    if off.split(',').any(|key| key == group) {
        eprintln!("bench {group} off");
        return skipped;
    }
    let start = thread_ns();
    let result = read();
    let dt = thread_ns().saturating_sub(start);
    eprintln!("bench {group} {dt}");
    result
}

fn thread_ns() -> u64 {
    let mut t = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: t is writable for this call, clock is for this thread.
    assert_eq!(
        unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut t) },
        0
    );
    t.tv_sec as u64 * 1_000_000_000 + t.tv_nsec as u64
}
