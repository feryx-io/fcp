//! A service's disks (`docs/STORAGE_MONITORING.md` T1): the filesystems
//! under the directories it writes, measured with `statvfs` and grouped by
//! device, so a volume named by several settings is one disk.

use fcp_core::service_health::DiskUsage;
use std::path::{Path, PathBuf};

/// Measure the filesystems under `dirs` (`(config key, path)`); a path
/// that does not exist yet is measured at its nearest existing parent.
pub fn measure(dirs: &[(String, PathBuf)]) -> Vec<DiskUsage> {
    let mounts = mountinfo();
    let mut disks: Vec<DiskUsage> = Vec::new();
    for (key, path) in dirs {
        let Some(at) = existing(path) else {
            continue;
        };
        let Some(mut disk) = stat(&at) else {
            continue;
        };
        let entry = format!("{key}={}", path.display());
        match disks.iter_mut().find(|d| d.device == disk.device) {
            Some(d) => {
                if !d.dirs.contains(&entry) {
                    d.dirs.push(entry);
                }
            }
            None => {
                disk.mount = mount_of(&mounts, disk.device, &at);
                disk.dirs.push(entry);
                disks.push(disk);
            }
        }
    }
    disks
}

/// `path`, or its nearest parent that exists.
fn existing(path: &Path) -> Option<PathBuf> {
    let mut p = Some(path);
    while let Some(here) = p {
        if here.exists() {
            return Some(here.to_path_buf());
        }
        p = here.parent();
    }
    None
}

#[cfg(unix)]
fn stat(path: &Path) -> Option<DiskUsage> {
    use std::os::unix::fs::MetadataExt;
    let device = std::fs::metadata(path).ok()?.dev();
    let vfs = rustix::fs::statvfs(path).ok()?;
    let unit = vfs.f_frsize.max(1);
    let total = vfs.f_blocks.saturating_mul(unit);
    let used = vfs
        .f_blocks
        .saturating_sub(vfs.f_bfree)
        .saturating_mul(unit);
    let free = vfs.f_bavail.saturating_mul(unit);
    Some(DiskUsage {
        mount: None,
        device,
        total_bytes: total,
        used_bytes: used,
        free_bytes: free,
        free_inodes: (vfs.f_files > 0).then_some(vfs.f_favail),
        dirs: Vec::new(),
    })
}

#[cfg(not(unix))]
fn stat(_path: &Path) -> Option<DiskUsage> {
    None
}

/// `/proc/self/mountinfo`'s (device, mount point) pairs, where there is one.
fn mountinfo() -> Vec<(u64, String)> {
    let Ok(text) = std::fs::read_to_string("/proc/self/mountinfo") else {
        return Vec::new();
    };
    text.lines()
        .filter_map(|line| {
            let mut fields = line.split(' ');
            let majmin = fields.nth(2)?;
            let mount = fields.nth(1)?;
            let (maj, min) = majmin.split_once(':')?;
            let (maj, min): (u64, u64) = (maj.parse().ok()?, min.parse().ok()?);
            // Linux's dev_t: the major and minor split as makedev does.
            let dev = ((maj & 0xffff_f000) << 32)
                | ((maj & 0xfff) << 8)
                | ((min & 0xffff_ff00) << 12)
                | (min & 0xff);
            Some((dev, mount.replace("\\040", " ")))
        })
        .collect()
}

/// The longest mount point on `device` that holds `path`.
fn mount_of(mounts: &[(u64, String)], device: u64, path: &Path) -> Option<String> {
    mounts
        .iter()
        .filter(|(dev, mount)| *dev == device && path.starts_with(mount))
        .max_by_key(|(_, mount)| mount.len())
        .map(|(_, mount)| mount.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn directories_on_one_filesystem_are_one_disk() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("recordings");
        std::fs::create_dir(&a).unwrap();
        let disks = measure(&[
            ("recording_dir".into(), a.clone()),
            ("prompts_dir".into(), dir.path().join("prompts/not-yet")),
        ]);
        assert_eq!(disks.len(), 1, "{disks:?}");
        let d = &disks[0];
        assert!(d.total_bytes > 0 && d.total_bytes >= d.used_bytes);
        assert!(d.free_bytes <= d.total_bytes);
        assert_eq!(d.dirs.len(), 2, "both directories named: {:?}", d.dirs);
        assert!(d.dirs[0].starts_with("recording_dir="));
        #[cfg(target_os = "linux")]
        assert!(d.mount.is_some(), "a mount point from mountinfo");
    }
}
