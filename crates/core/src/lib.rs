//! Catalog engine for lastcopy.
//!
//! Safety rule: when unsure, report a file as at risk. Files that could not be
//! read, or that sit on the same disk as their twin, never count as backed up.
//! Only `backup` writes, and only adds files to the folder the user chose.

mod backup;
mod catalog;
mod compare;
mod exposure;
mod health;
mod jobs;
mod junk;
#[cfg(target_os = "linux")]
mod linux;
mod problem;
mod protect;
mod scan;
mod volume;

pub use backup::{BackupMode, BackupPlan, BackupResult};
pub use catalog::{AddedSource, Catalog, FileEntry, Issue, Overview, Probe, Source, WipeReport};
pub use compare::{Comparison, Group, Missing};
pub use exposure::Exposure;
pub use health::{Damaged, DAMAGED};
pub use jobs::Job;
pub use problem::Problem;
pub use protect::{Rule, RuleStatus, Unprotected, KINDS};
pub use scan::{Progress, ScanOptions, ScanSummary, CHANGED, CLOUD_ONLY, NOT_UNICODE};

/// Path as people know it, without the `\\?\` prefix Windows adds.
pub fn display_path(path: &std::path::Path) -> String {
    let s = path.to_string_lossy();
    if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{rest}")
    } else {
        s.strip_prefix(r"\\?\").unwrap_or(&s).to_string()
    }
}

/// Roots to register with [`Catalog::add_personal`] to cover this computer.
pub fn computer_roots() -> Vec<std::path::PathBuf> {
    volume::computer()
}

/// A disk that can be unplugged and take a backup.
#[derive(Debug, Clone)]
pub struct Drive {
    pub path: std::path::PathBuf,
    pub label: Option<String>,
    pub free: Option<u64>,
}

/// External disks that are connected right now.
pub fn external_drives() -> Vec<Drive> {
    volume::external()
        .into_iter()
        .map(|path| Drive {
            label: volume::volume_of(&path).label,
            free: fs4::available_space(&path).ok(),
            path,
        })
        .collect()
}
