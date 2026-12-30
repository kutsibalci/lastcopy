use std::fmt;
use std::path::PathBuf;

/// Failures a user can act on. Returned inside `anyhow::Error`; interfaces can
/// downcast to translate them.
#[derive(Debug, Clone, PartialEq)]
pub enum Problem {
    NotAFolder(PathBuf),
    NameTaken(String),
    /// The folder is inside, or contains, a folder that is already registered.
    Overlaps(String),
    UnknownSource(String),
    UnknownDisk(String),
    NotConnected(String),
    /// Another disk is at the place where this source used to be.
    WrongDisk(String),
    MostlyGone {
        kept: usize,
        known: usize,
    },
    Cancelled,
    /// A backup target may not contain, or be inside, an original.
    BackupInside(String),
    NotScanned(String),
    NoSpace,
    /// The original or the target was unplugged during a backup.
    Unplugged,
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotAFolder(p) => write!(f, "{} is not a folder", crate::display_path(p)),
            Self::NameTaken(n) => write!(f, "a source named '{n}' already exists"),
            Self::Overlaps(n) => write!(
                f,
                "this folder overlaps '{n}', which is already registered; forget that one first"
            ),
            Self::UnknownSource(n) => write!(f, "no source named '{n}'"),
            Self::UnknownDisk(n) => write!(f, "no disk named '{n}' (see `sources`)"),
            Self::NotConnected(n) => write!(f, "'{n}' is not available. Is the disk connected?"),
            Self::WrongDisk(n) => write!(
                f,
                "a different disk is connected in place of '{n}'. \
                 If you formatted it, repeat with --accept-changes"
            ),
            Self::MostlyGone { kept, known } => write!(
                f,
                "only {kept} of {known} known files are still there. \
                 Is the right disk connected? If so, repeat with --accept-changes"
            ),
            Self::BackupInside(p) => write!(
                f,
                "the backup folder and {p} are inside one another; choose another folder"
            ),
            Self::NotScanned(n) => write!(f, "'{n}' has no finished scan; scan it first"),
            Self::NoSpace => write!(f, "not enough free space in the backup folder"),
            Self::Unplugged => write!(f, "the disk was disconnected; connect it to continue"),
            Self::Cancelled => write!(f, "stopped; the next run continues from here"),
        }
    }
}

impl std::error::Error for Problem {}
