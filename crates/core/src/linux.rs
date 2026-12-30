//! Finds the physical disk behind a path on Linux. Device numbers are not
//! enough: Btrfs gives every subvolume its own, and partitions differ too.

use std::collections::BTreeSet;
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

#[derive(Debug, PartialEq)]
pub struct Mount {
    pub point: PathBuf,
    /// The whole file system is mounted, not a subfolder or subvolume of it.
    pub complete: bool,
    kind: String,
    source: String,
}

pub fn mounts() -> Vec<Mount> {
    fs::read_to_string("/proc/self/mountinfo")
        .map(|t| parse(&t))
        .unwrap_or_default()
}

/// Line format: id parent major:minor root point options [tags] - type source ...
fn parse(text: &str) -> Vec<Mount> {
    text.lines()
        .filter_map(|line| {
            let (left, right) = line.split_once(" - ")?;
            let mut left = left.split(' ').skip(3);
            let root = left.next()?;
            let point = left.next()?;
            let mut right = right.split(' ');
            Some(Mount {
                point: PathBuf::from(unescape(point)),
                complete: root == "/",
                kind: right.next()?.to_string(),
                source: unescape(right.next()?),
            })
        })
        .collect()
}

/// Spaces and a few other characters are written as octal, like `\040`.
fn unescape(s: &str) -> String {
    let mut out = Vec::new();
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() {
        let code = (b[i] == b'\\')
            .then(|| s.get(i + 1..i + 4))
            .flatten()
            .and_then(|o| u8::from_str_radix(o, 8).ok());
        out.push(code.unwrap_or(b[i]));
        i += if code.is_some() { 4 } else { 1 };
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The mount a path is on. Of several at one point, the last one is visible.
pub fn mount_of<'a>(mounts: &'a [Mount], path: &Path) -> Option<&'a Mount> {
    let mut best: Option<&Mount> = None;
    for m in mounts.iter().filter(|m| path.starts_with(&m.point)) {
        let depth = |m: &Mount| m.point.components().count();
        if best.is_none_or(|b| depth(m) >= depth(b)) {
            best = Some(m);
        }
    }
    best
}

/// Text that is equal for two paths on the same physical disk.
pub fn device(path: &Path, mount: Option<&Mount>) -> Option<String> {
    let number = fs::metadata(path).ok()?.dev();
    if let Some(m) = mount {
        if m.source.starts_with("/dev/") {
            let node = fs::canonicalize(&m.source).unwrap_or_else(|_| PathBuf::from(&m.source));
            let name = node.file_name()?.to_string_lossy().into_owned();
            let mut disks = BTreeSet::new();
            physical(Path::new("/sys/class/block"), &name, &mut disks);
            let disks: Vec<String> = disks.into_iter().collect();
            return Some(format!("disk {}", disks.join("+")));
        }
        // Datasets of one ZFS pool share its disks.
        if m.kind == "zfs" {
            let pool = m.source.split('/').next().unwrap_or(&m.source);
            return Some(format!("zfs {pool}"));
        }
    }
    Some(format!("device {number}"))
}

/// Whether a disk has moving parts. None for USB, whose adapters often report
/// a solid state drive as a hard disk, and for anything unknown.
pub fn spins(device: &str) -> Option<bool> {
    let disk = device.strip_prefix("disk ")?;
    let dir = fs::canonicalize(Path::new("/sys/class/block").join(disk)).ok()?;
    let spins = fs::read_to_string(dir.join("queue/rotational"))
        .ok()?
        .trim()
        == "1";
    let usb = dir
        .components()
        .any(|c| c.as_os_str().to_string_lossy().starts_with("usb"));
    (!spins || !usb).then_some(spins)
}

/// Follows partitions, encryption and LVM down to whole disks.
fn physical(sys: &Path, name: &str, disks: &mut BTreeSet<String>) {
    let dir = sys.join(name);
    let below: Vec<String> = fs::read_dir(dir.join("slaves"))
        .map(|d| {
            d.flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    if !below.is_empty() {
        for b in below {
            physical(sys, &b, disks);
        }
        return;
    }
    // A partition's folder is inside that of its disk.
    let disk = dir
        .join("partition")
        .exists()
        .then(|| fs::canonicalize(&dir).ok())
        .flatten()
        .and_then(|d| Some(d.parent()?.file_name()?.to_string_lossy().into_owned()));
    disks.insert(disk.unwrap_or_else(|| name.to_string()));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_mounts_and_picks_the_deepest() {
        let m = parse(
            "29 1 0:25 /root / rw shared:1 - btrfs /dev/sda3 rw,subvol=/root\n\
             40 29 0:25 /home /home rw shared:2 - btrfs /dev/sda3 rw,subvol=/home\n\
             41 29 8:17 / /media/My\\040Disk rw - ext4 /dev/sdb1 rw\n",
        );
        assert_eq!(m.len(), 3);
        let at = |p: &str| mount_of(&m, Path::new(p)).unwrap();
        assert_eq!(at("/home/a").source, at("/etc").source);
        assert!(!at("/home/a").complete);
        assert_eq!(at("/homework").point, Path::new("/"));
        assert_eq!(at("/media/My Disk/x").source, "/dev/sdb1");
        assert!(at("/media/My Disk").complete);
    }

    #[test]
    fn partitions_and_encryption_lead_to_the_disk() {
        let sys = tempfile::TempDir::new().unwrap();
        let class = sys.path().join("class");
        for d in ["sda/sda1", "sda/sda2", "dm-0/slaves/sda2", "class"] {
            fs::create_dir_all(sys.path().join(d)).unwrap();
        }
        for p in ["sda1", "sda2"] {
            fs::write(sys.path().join("sda").join(p).join("partition"), "").unwrap();
            std::os::unix::fs::symlink(sys.path().join("sda").join(p), class.join(p)).unwrap();
        }
        std::os::unix::fs::symlink(sys.path().join("dm-0"), class.join("dm-0")).unwrap();
        for name in ["sda1", "sda2", "dm-0"] {
            let mut disks = BTreeSet::new();
            physical(&class, name, &mut disks);
            assert_eq!(disks.into_iter().collect::<Vec<_>>(), ["sda"], "{name}");
        }
    }
}
