//! Data-volume capacity and independent IOBlockStorageDriver counters.
use crate::registry::{Selector, key, number, properties};
use lull_model::{Capacity, Io, Issue, Metric};
use std::mem::MaybeUninit;
pub fn devices() -> Metric<Vec<(u64, Io)>> {
    let read = key(c"Bytes (Read)")?;
    let write = key(c"Bytes (Write)")?;
    properties(Selector::Class(c"IOBlockStorageDriver"), c"Statistics")?
        .into_iter()
        .map(|(id, dict)| {
            Ok((
                id,
                Io {
                    read: number(&dict, &read)?,
                    written: number(&dict, &write)?,
                },
            ))
        })
        .collect()
}

pub fn capacity() -> Metric<Capacity> {
    let mut fs = MaybeUninit::<libc::statfs>::zeroed();
    // SAFETY: valid terminated mount path and matching writable SDK record.
    if unsafe { libc::statfs(c"/System/Volumes/Data".as_ptr(), fs.as_mut_ptr()) } != 0 {
        return Err(Issue::Os(
            std::io::Error::last_os_error().raw_os_error().unwrap_or(-1),
        ));
    }
    // SAFETY: statfs succeeded and the integer/character record is initialized.
    let fs = unsafe { fs.assume_init() };
    let bytes = |blocks: u64| {
        blocks
            .checked_mul(u64::from(fs.f_bsize))
            .ok_or(Issue::InvalidData)
    };
    Ok(Capacity {
        filesystem: crate::process::label(&fs.f_fstypename),
        total: bytes(fs.f_blocks)?,
        used: bytes(
            fs.f_blocks
                .checked_sub(fs.f_bfree)
                .ok_or(Issue::InvalidData)?,
        )?,
        available: bytes(fs.f_bavail)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn data_volume() {
        let c = capacity().unwrap();
        assert!(c.total > 0 && c.used <= c.total && c.available <= c.total);
        assert!(!c.filesystem.is_empty());
    }
    #[test]
    fn unique_storage_ids() {
        match devices() {
            Ok(rows) => {
                let ids = rows
                    .iter()
                    .map(|r| r.0)
                    .collect::<std::collections::BTreeSet<_>>();
                assert_eq!(ids.len(), rows.len());
            }
            Err(Issue::Unsupported) => {}
            Err(e) => panic!("storage: {e:?}"),
        }
    }
}
