//! XNU exposes the current memory-status notification level as a masked sysctl.
//! It may disappear or be restricted independently of the VM statistics API.
use lull_model::{Issue, Metric, Pressure};

pub(super) fn read() -> Metric<Pressure> {
    let mut code = 0u32;
    // SAFETY: sysctl_memorystatus_vm_pressure_level copies out a uint32_t.
    let result = unsafe { super::sysctl_read(c"kern.memorystatus_vm_pressure_level", &mut code) };
    decode(result.map(|()| code))
}

fn decode(result: Metric<u32>) -> Metric<Pressure> {
    match result {
        Ok(1) => Ok(Pressure::Normal),
        Ok(2) => Ok(Pressure::Warning),
        Ok(4) => Ok(Pressure::Critical),
        Ok(_) => Err(Issue::InvalidData),
        Err(Issue::Sysctl(libc::ENOENT | libc::ENOTSUP)) => Err(Issue::Unsupported),
        Err(Issue::Sysctl(libc::EACCES | libc::EPERM)) => Err(Issue::PermissionDenied),
        Err(e) => Err(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn levels_follow_kernel_notifications() {
        assert_eq!(decode(Ok(1)), Ok(Pressure::Normal));
        assert_eq!(decode(Ok(2)), Ok(Pressure::Warning));
        assert_eq!(decode(Ok(4)), Ok(Pressure::Critical));
        for code in [0, 3, 5, u32::MAX] {
            assert_eq!(decode(Ok(code)), Err(Issue::InvalidData));
        }
    }
    #[test]
    fn never_default_to_normal() {
        assert_eq!(
            decode(Err(Issue::Sysctl(libc::ENOENT))),
            Err(Issue::Unsupported)
        );
        assert_eq!(
            decode(Err(Issue::Sysctl(libc::EPERM))),
            Err(Issue::PermissionDenied)
        );
        assert_eq!(
            decode(Err(Issue::Sysctl(libc::EIO))),
            Err(Issue::Sysctl(libc::EIO))
        );
    }
}
