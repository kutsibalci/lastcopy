//! What the operating system knows about the disk behind a path.

use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Default)]
pub struct Volume {
    /// Physical device, comparable only between paths connected right now.
    pub device: Option<String>,
    /// Identity that survives unplugging (Windows only).
    pub serial: Option<String>,
    pub label: Option<String>,
    /// The path is the top folder of its volume.
    pub is_root: bool,
}

/// How many files to read at once. Several readers speed up a solid state
/// drive, and slow down a hard disk that has to seek between them.
pub fn readers(root: &Path) -> usize {
    let cores = std::thread::available_parallelism().map_or(4, |n| n.get());
    match spins(root) {
        Some(true) => 1,
        Some(false) => cores.clamp(2, 8),
        None => 4,
    }
}

/// Where the files of this computer are: its built-in drives, or the home
/// folder on systems that keep everything there.
#[cfg(not(windows))]
pub fn computer() -> Vec<PathBuf> {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .into_iter()
        .collect()
}

/// External disks, where the system mounts them.
#[cfg(target_os = "linux")]
pub fn external() -> Vec<PathBuf> {
    crate::linux::mounts()
        .into_iter()
        .map(|m| m.point)
        .filter(|p| p.starts_with("/media") || p.starts_with("/run/media"))
        .collect()
}

#[cfg(not(any(windows, target_os = "linux")))]
pub fn external() -> Vec<PathBuf> {
    let Ok(dir) = std::fs::read_dir("/Volumes") else {
        return Vec::new();
    };
    // The system disk is a link here.
    dir.flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .map(|e| e.path())
        .collect()
}

#[cfg(target_os = "linux")]
fn spins(root: &Path) -> Option<bool> {
    crate::linux::spins(&volume_of(root).device?)
}

#[cfg(all(unix, not(target_os = "linux")))]
fn spins(_root: &Path) -> Option<bool> {
    None
}

#[cfg(target_os = "linux")]
pub fn volume_of(path: &Path) -> Volume {
    let mounts = crate::linux::mounts();
    let mount = crate::linux::mount_of(&mounts, path);
    Volume {
        device: crate::linux::device(path, mount),
        serial: None,
        label: None,
        is_root: mount.is_some_and(|m| m.complete && m.point == path),
    }
}

#[cfg(all(unix, not(target_os = "linux")))]
pub fn volume_of(path: &Path) -> Volume {
    use std::os::unix::fs::MetadataExt;
    let dev = |p: &Path| std::fs::metadata(p).ok().map(|m| m.dev());
    let own = dev(path);
    Volume {
        device: own.map(|d| d.to_string()),
        serial: None,
        label: None,
        is_root: match path.parent() {
            Some(parent) => own.is_some() && dev(parent) != own,
            None => true,
        },
    }
}

#[cfg(unix)]
pub fn relocate(_root: &Path, _serial: &str) -> Option<PathBuf> {
    None
}

#[cfg(windows)]
use windows::spins;
#[cfg(windows)]
pub use windows::{computer, external, relocate, volume_of};

#[cfg(windows)]
mod windows {
    use super::*;
    use std::os::windows::ffi::OsStrExt;
    use std::path::Component;
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::*;
    use windows_sys::Win32::System::Diagnostics::Debug::{SetErrorMode, SEM_FAILCRITICALERRORS};
    use windows_sys::Win32::System::Ioctl::{
        PropertyStandardQuery, StorageDeviceProperty, StorageDeviceSeekPenaltyProperty,
        DEVICE_SEEK_PENALTY_DESCRIPTOR, IOCTL_STORAGE_GET_DEVICE_NUMBER,
        IOCTL_STORAGE_QUERY_PROPERTY, STORAGE_DEVICE_DESCRIPTOR, STORAGE_DEVICE_NUMBER,
        STORAGE_PROPERTY_QUERY,
    };
    use windows_sys::Win32::System::IO::DeviceIoControl;

    fn wide(p: &Path) -> Vec<u16> {
        p.as_os_str().encode_wide().chain(Some(0)).collect()
    }

    fn text(buf: &[u16]) -> String {
        let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        String::from_utf16_lossy(&buf[..end])
    }

    /// Mount point of the volume, with a trailing backslash.
    fn mount_of(path: &Path) -> Option<Vec<u16>> {
        let path = wide(path);
        let mut buf = vec![0u16; 1024];
        // SAFETY: both buffers are valid, and the length passed is buf's.
        let ok = unsafe { GetVolumePathNameW(path.as_ptr(), buf.as_mut_ptr(), buf.len() as u32) };
        (ok != 0).then_some(buf)
    }

    fn serial_and_label(mount: &[u16]) -> (Option<String>, Option<String>) {
        let mut serial = 0u32;
        let mut label = [0u16; 261];
        // SAFETY: mount is NUL-terminated; unused outputs may be null.
        let ok = unsafe {
            // Keeps empty card readers from opening a system dialog.
            SetErrorMode(SEM_FAILCRITICALERRORS);
            GetVolumeInformationW(
                mount.as_ptr(),
                label.as_mut_ptr(),
                label.len() as u32,
                &mut serial,
                null_mut(),
                null_mut(),
                null_mut(),
                0,
            )
        };
        if ok == 0 {
            return (None, None);
        }
        let label = text(&label);
        (
            (serial != 0).then(|| format!("{serial:08X}")),
            (!label.is_empty()).then_some(label),
        )
    }

    /// Asks the driver of a volume a question that needs no special rights.
    ///
    /// # Safety
    /// `T` must be the plain C structure that `code` fills in.
    unsafe fn query<I, T>(mount: &[u16], code: u32, input: Option<&I>) -> Option<T> {
        let mut name = [0u16; 64];
        // SAFETY: mount is NUL-terminated and name is large enough (50 chars).
        if unsafe {
            GetVolumeNameForVolumeMountPointW(mount.as_ptr(), name.as_mut_ptr(), name.len() as u32)
        } == 0
        {
            return None;
        }
        // CreateFile opens the volume itself only without the last backslash.
        let end = name.iter().position(|&c| c == 0)?;
        name[end.checked_sub(1)?] = 0;
        // SAFETY: access 0 only queries the device; the sizes match the
        // structures, and the handle is closed below.
        unsafe {
            let handle = CreateFileW(
                name.as_ptr(),
                0,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                null(),
                OPEN_EXISTING,
                0,
                null_mut(),
            );
            if handle == INVALID_HANDLE_VALUE {
                return None;
            }
            let mut output: T = std::mem::zeroed();
            let mut returned = 0u32;
            let ok = DeviceIoControl(
                handle,
                code,
                input.map_or(null(), |i| (i as *const I).cast()),
                input.map_or(0, |_| std::mem::size_of::<I>() as u32),
                (&mut output as *mut T).cast(),
                std::mem::size_of::<T>() as u32,
                &mut returned,
                null_mut(),
            );
            CloseHandle(handle);
            (ok != 0).then_some(output)
        }
    }

    /// "disk N": the same for every partition of one physical disk.
    fn physical_disk(mount: &[u16]) -> Option<String> {
        // SAFETY: this code fills in a STORAGE_DEVICE_NUMBER.
        let n: STORAGE_DEVICE_NUMBER =
            unsafe { query(mount, IOCTL_STORAGE_GET_DEVICE_NUMBER, None::<&()>) }?;
        Some(format!("disk {}:{}", n.DeviceType, n.DeviceNumber))
    }

    fn property(id: i32) -> STORAGE_PROPERTY_QUERY {
        STORAGE_PROPERTY_QUERY {
            PropertyId: id,
            QueryType: PropertyStandardQuery,
            AdditionalParameters: [0],
        }
    }

    fn is_usb(mount: &[u16]) -> Option<bool> {
        // SAFETY: this property fills in a STORAGE_DEVICE_DESCRIPTOR; a longer
        // answer is cut to the structure's size.
        let device: STORAGE_DEVICE_DESCRIPTOR = unsafe {
            query(
                mount,
                IOCTL_STORAGE_QUERY_PROPERTY,
                Some(&property(StorageDeviceProperty)),
            )
        }?;
        Some(device.BusType == BusTypeUsb)
    }

    fn drives(keep: impl Fn(u32, &[u16]) -> bool) -> Vec<PathBuf> {
        // SAFETY: no arguments.
        let drives = unsafe { GetLogicalDrives() };
        (0..26u8)
            .filter(|i| drives & (1 << i) != 0)
            .map(|i| PathBuf::from(format!("{}:\\", (b'A' + i) as char)))
            .filter(|root| {
                let mount = wide(root);
                // SAFETY: mount is NUL-terminated.
                keep(unsafe { GetDriveTypeW(mount.as_ptr()) }, &mount)
            })
            .collect()
    }

    const REMOVABLE: u32 = 2;
    const FIXED: u32 = 3;

    /// The built-in drives. External ones are added by the user, who knows
    /// which of them are backups.
    pub fn computer() -> Vec<PathBuf> {
        drives(|kind, mount| kind == FIXED && is_usb(mount) != Some(true))
    }

    /// USB disks and sticks with a readable file system.
    pub fn external() -> Vec<PathBuf> {
        drives(|kind, mount| {
            (kind == REMOVABLE || (kind == FIXED && is_usb(mount) == Some(true)))
                && serial_and_label(mount).0.is_some()
        })
    }

    /// Whether a disk has moving parts. None for USB, whose adapters often
    /// report a solid state drive as a hard disk, and for anything unknown.
    pub fn spins(root: &Path) -> Option<bool> {
        let mount = mount_of(root)?;
        // SAFETY: this property fills in a DEVICE_SEEK_PENALTY_DESCRIPTOR.
        let seek: DEVICE_SEEK_PENALTY_DESCRIPTOR = unsafe {
            query(
                &mount,
                IOCTL_STORAGE_QUERY_PROPERTY,
                Some(&property(StorageDeviceSeekPenaltyProperty)),
            )
        }?;
        if seek.IncursSeekPenalty == 0 {
            return Some(false);
        }
        (!is_usb(&mount)?).then_some(true)
    }

    pub fn volume_of(path: &Path) -> Volume {
        let Some(mount) = mount_of(path) else {
            return Volume::default();
        };
        let (serial, label) = serial_and_label(&mount);
        let mount_text = text(&mount);
        let plain = |s: &str| {
            crate::display_path(Path::new(s))
                .trim_end_matches('\\')
                .to_uppercase()
        };
        Volume {
            device: physical_disk(&mount).or_else(|| Some(plain(&mount_text))),
            serial,
            label,
            is_root: plain(&mount_text) == plain(&path.to_string_lossy()),
        }
    }

    /// Finds a drive that came back under another letter.
    pub fn relocate(root: &Path, serial: &str) -> Option<PathBuf> {
        let below: PathBuf = root
            .components()
            .filter(|c| !matches!(c, Component::Prefix(_) | Component::RootDir))
            .collect();
        // SAFETY: no arguments.
        let drives = unsafe { GetLogicalDrives() };
        (0..26u8)
            .filter(|i| drives & (1 << i) != 0)
            .map(|i| (b'A' + i) as char)
            .find(|letter| {
                let mount = wide(Path::new(&format!("{letter}:\\")));
                serial_and_label(&mount).0.as_deref() == Some(serial)
            })
            .map(|letter| Path::new(&format!(r"\\?\{letter}:\")).join(below))
            .filter(|p| p.is_dir())
    }
}
