use crate::{Catalog, Problem};
use anyhow::{bail, Context, Result};
use rusqlite::params;
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::sync::mpsc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use walkdir::WalkDir;

/// How often finished files are saved; an interrupted scan resumes from there.
const SAVE_FILES: usize = 512;
const SAVE_EVERY: Duration = Duration::from_secs(2);
/// Large reads keep several readers from making a hard disk seek too much.
const READ_SIZE: u64 = 4 << 20;

/// Stable issue messages that interfaces can translate.
pub const CLOUD_ONLY: &str = "stored online only";
pub const CHANGED: &str = "changed while being read";
pub const NOT_UNICODE: &str = "file name is not valid Unicode";

/// Operating system data at the top of a volume.
const SYSTEM_FOLDERS: [&str; 5] = [
    "$RECYCLE.BIN",
    "System Volume Information",
    ".Trashes",
    ".Spotlight-V100",
    ".fseventsd",
];
/// Files the system recreates by itself.
const SYSTEM_FILES: [&str; 4] = ["Thumbs.db", "desktop.ini", ".DS_Store", DUPLICATE_LIST];

/// Memory that Windows keeps at the top of a drive.
const SWAP_FILES: [&str; 3] = ["pagefile.sys", "hiberfil.sys", "swapfile.sys"];

/// Written by backups that leave out repeats.
pub(crate) const DUPLICATE_LIST: &str = "lastcopy-duplicates.csv";

#[derive(Debug, Clone, Default)]
pub struct ScanOptions {
    /// Files read in parallel; 0 chooses by the kind of disk.
    pub jobs: usize,
    /// Re-read every file even if its size and date did not change.
    pub full: bool,
    /// Continue when the disk was formatted or most known files are gone.
    pub accept_changes: bool,
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct ScanSummary {
    pub files: usize,
    pub hashed: usize,
    pub reused: usize,
    pub removed: usize,
    pub issues: usize,
}

#[derive(Debug, Default, Clone, Copy)]
pub struct Progress {
    /// Still listing the folder; totals are not final.
    pub listing: bool,
    pub files_done: usize,
    pub files_total: usize,
    pub bytes_done: u64,
    pub bytes_total: u64,
}

type Report<'a> = &'a (dyn Fn(Progress) -> bool + Sync);

struct Found {
    full: PathBuf,
    rel: String,
    size: u64,
    mtime: i64,
}

struct Listing {
    found: Vec<Found>,
    /// Path and reason.
    issues: Vec<(String, String)>,
}

impl Catalog {
    /// Brings the catalog up to date with a source. `progress` is called often,
    /// from several threads; returning false stops the scan, and the next one
    /// continues where it left off.
    pub fn scan(
        &mut self,
        name: &str,
        opts: &ScanOptions,
        progress: impl Fn(Progress) -> bool + Sync,
    ) -> Result<ScanSummary> {
        let source = self.source(name)?;
        let root = self.locate(name, opts.accept_changes)?;
        let Listing { found, mut issues } = walk(&root, &self.scope(&source, &root)?, &progress)?;

        let mut known: HashMap<String, (u64, i64, [u8; 32])> = HashMap::new();
        {
            let mut q = self
                .db
                .prepare("SELECT path, size, mtime, hash FROM files WHERE source_id = ?1")?;
            let mut rows = q.query([source.id])?;
            while let Some(r) = rows.next()? {
                known.insert(
                    r.get(0)?,
                    (r.get::<_, i64>(1)? as u64, r.get(2)?, r.get(3)?),
                );
            }
        }

        // A drive letter or mount point can be reused by another disk.
        let kept = found.iter().filter(|f| known.contains_key(&f.rel)).count();
        if !opts.accept_changes && kept * 2 < known.len() {
            return Err(Problem::MostlyGone {
                kept,
                known: known.len(),
            }
            .into());
        }

        let mut summary = ScanSummary {
            files: found.len(),
            ..Default::default()
        };
        let now = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs() as i64;
        let same = |f: &Found| {
            known
                .get(&f.rel)
                .filter(|k| (k.0, k.1) == (f.size, f.mtime))
        };
        // Read these every time: a good copy put in their place can have the
        // same size and date.
        let damaged: HashSet<String> = self
            .db
            .prepare("SELECT path FROM damage WHERE source_id = ?1")?
            .query_map([source.id], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        let mut keep: HashSet<String> = HashSet::with_capacity(found.len());
        let mut todo = Vec::new();
        for f in found {
            if !opts.full && same(&f).is_some() && !damaged.contains(&f.rel) {
                summary.reused += 1;
                keep.insert(f.rel);
            } else {
                todo.push(f);
            }
        }

        self.db
            .execute("UPDATE sources SET complete = 0 WHERE id = ?1", [source.id])?;
        let jobs = match opts.jobs {
            0 => crate::volume::readers(&root),
            n => n,
        };
        let meter = Meter {
            report: &progress,
            files: AtomicUsize::new(0),
            bytes: AtomicU64::new(0),
            files_total: todo.len(),
            bytes_total: todo.iter().map(|f| f.size).sum(),
            stopped: AtomicBool::new(false),
        };
        // Readers take the next file as soon as they are free, so a large file
        // never holds up the others. Results are saved here in small groups.
        let next = AtomicUsize::new(0);
        let (send, receive) = mpsc::sync_channel::<(usize, Result<blake3::Hash>)>(SAVE_FILES);
        let db = &mut self.db;
        std::thread::scope(|scope| -> Result<()> {
            for _ in 0..jobs.clamp(1, 64) {
                let (send, next, todo, meter) = (send.clone(), &next, &todo, &meter);
                scope.spawn(move || loop {
                    let i = next.fetch_add(1, Relaxed);
                    let Some(f) = todo.get(i) else { break };
                    if send.send((i, hash_file(f, meter))).is_err() || meter.stopped() {
                        break;
                    }
                });
            }
            drop(send);
            // Owned by this closure: an early return closes the channel, which
            // lets the readers end.
            let receive = receive;
            let mut open = true;
            while open {
                let mut group = Vec::new();
                let since = Instant::now();
                while group.len() < SAVE_FILES {
                    match receive.recv_timeout(SAVE_EVERY.saturating_sub(since.elapsed())) {
                        Ok(result) => group.push(result),
                        Err(mpsc::RecvTimeoutError::Timeout) => break,
                        Err(mpsc::RecvTimeoutError::Disconnected) => {
                            open = false;
                            break;
                        }
                    }
                }
                if group.is_empty() {
                    continue;
                }
                let tx = db.transaction()?;
                for (i, hash) in group {
                    let f = &todo[i];
                    match hash {
                        Ok(h) => {
                            // Other content under the same date: nobody saved it.
                            if let Some(old) = same(f).filter(|k| &k.2 != h.as_bytes()) {
                                tx.execute(
                                    "INSERT OR IGNORE INTO damage
                                     (source_id, path, size, mtime, old_hash, found)
                                     VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                                    params![source.id, f.rel, f.size as i64, f.mtime, old.2, now],
                                )?;
                            }
                            tx.execute(
                                "INSERT OR REPLACE INTO files
                                 (source_id, path, size, mtime, hash)
                                 VALUES (?1, ?2, ?3, ?4, ?5)",
                                params![source.id, f.rel, f.size as i64, f.mtime, h.as_bytes()],
                            )?;
                            keep.insert(f.rel.clone());
                            summary.hashed += 1;
                        }
                        // Keep what was finished; the rest is read next time.
                        Err(_) if meter.stopped() => {}
                        Err(e) => issues.push((f.rel.clone(), format!("{e:#}"))),
                    }
                }
                tx.commit()?;
            }
            Ok(())
        })?;
        if meter.stopped() {
            return Err(Problem::Cancelled.into());
        }

        let tx = self.db.transaction()?;
        for path in known.keys().filter(|p| !keep.contains(*p)) {
            tx.execute(
                "DELETE FROM files WHERE source_id = ?1 AND path = ?2",
                params![source.id, path],
            )?;
            summary.removed += 1;
        }
        // Forget damage to files that were restored, saved again or removed.
        tx.execute(
            "DELETE FROM damage WHERE source_id = ?1 AND NOT EXISTS (
                 SELECT 1 FROM files f WHERE f.source_id = damage.source_id
                 AND f.path = damage.path AND f.size = damage.size
                 AND f.mtime = damage.mtime AND f.hash <> damage.old_hash)",
            [source.id],
        )?;
        crate::catalog::mark_junk(&tx, source.id)?;
        tx.execute("DELETE FROM issues WHERE source_id = ?1", [source.id])?;
        for (path, message) in &issues {
            tx.execute(
                "INSERT INTO issues (source_id, path, message) VALUES (?1, ?2, ?3)",
                params![source.id, path, message],
            )?;
        }
        tx.execute(
            "UPDATE sources SET complete = 1, last_scan = ?2 WHERE id = ?1",
            params![source.id, now],
        )?;
        tx.commit()?;
        summary.issues = issues.len();
        Ok(summary)
    }
}

/// Lists regular files, staying on one file system. Links are not followed.
fn walk(root: &Path, scope: &Scope, report: Report) -> Result<Listing> {
    let mut found: Vec<Found> = Vec::new();
    let mut issues = Vec::new();
    for (n, entry) in entries(root, scope).enumerate() {
        if n % 256 == 0 {
            let now = Progress {
                listing: true,
                files_total: found.len(),
                ..Default::default()
            };
            if !report(now) {
                return Err(Problem::Cancelled.into());
            }
        }
        let entry = match entry {
            Ok(e) => e,
            Err(e) => {
                let path = e.path().map(|p| relative(root, p).0).unwrap_or_default();
                let message = e
                    .io_error()
                    .map_or_else(|| e.to_string(), |io| io.to_string());
                issues.push((path, message));
                continue;
            }
        };
        if !entry.file_type().is_file() {
            continue;
        }
        let (rel, exact) = relative(root, entry.path());
        if !exact {
            issues.push((rel, NOT_UNICODE.into()));
            continue;
        }
        match entry.metadata() {
            Ok(m) if is_cloud_only(&m) => issues.push((rel, CLOUD_ONLY.into())),
            Ok(m) => found.push(Found {
                full: entry.path().to_path_buf(),
                rel,
                size: m.len(),
                mtime: mtime(&m),
            }),
            Err(e) => issues.push((rel, e.to_string())),
        }
    }
    Ok(Listing { found, issues })
}

/// What a source leaves out besides system data.
#[derive(Default)]
pub(crate) struct Scope {
    personal: bool,
    /// The root is the top of a drive.
    drive: bool,
    /// Folders that other sources take care of.
    others: HashSet<PathBuf>,
}

impl Scope {
    fn skips(&self, e: &walkdir::DirEntry) -> bool {
        if !self.personal || e.depth() == 0 {
            return false;
        }
        if e.file_type().is_dir() {
            self.others.contains(e.path())
                || crate::junk::skip_folder(e.path(), e.depth(), self.drive)
        } else {
            crate::junk::skip_file(&e.file_name().to_string_lossy())
        }
    }
}

impl Catalog {
    pub(crate) fn scope(&self, source: &crate::Source, root: &Path) -> Result<Scope> {
        if !source.personal {
            return Ok(Scope::default());
        }
        let others = self.sources()?.into_iter().filter(|s| s.id != source.id);
        Ok(Scope {
            personal: true,
            drive: root.parent().is_none(),
            others: others.map(|s| s.root).collect(),
        })
    }
}

/// Everything below a folder, without other disks and system data.
#[cfg(not(target_os = "linux"))]
pub(crate) fn entries<'a>(
    root: &Path,
    scope: &'a Scope,
) -> impl Iterator<Item = walkdir::Result<walkdir::DirEntry>> + 'a {
    WalkDir::new(root)
        .same_file_system(true)
        .into_iter()
        .filter_entry(|e| !is_system(e) && !scope.skips(e))
}

/// Btrfs subvolumes look like other file systems but belong to the disk, so
/// this stops at mount points instead.
#[cfg(target_os = "linux")]
pub(crate) fn entries<'a>(
    root: &Path,
    scope: &'a Scope,
) -> impl Iterator<Item = walkdir::Result<walkdir::DirEntry>> + 'a {
    let mounts: HashSet<PathBuf> = crate::linux::mounts()
        .into_iter()
        .map(|m| m.point)
        .collect();
    WalkDir::new(root).into_iter().filter_entry(move |e| {
        let other_disk = e.depth() > 0 && e.file_type().is_dir() && mounts.contains(e.path());
        !other_disk && !is_system(e) && !is_snapshots(e) && !scope.skips(e)
    })
}

/// The subvolume where Snapper keeps old states of the same disk.
#[cfg(target_os = "linux")]
fn is_snapshots(e: &walkdir::DirEntry) -> bool {
    use std::os::unix::fs::MetadataExt;
    const SUBVOLUME: u64 = 256;
    e.depth() > 0
        && e.file_type().is_dir()
        && e.file_name() == ".snapshots"
        && e.metadata().is_ok_and(|m| m.ino() == SUBVOLUME)
}

fn is_system(e: &walkdir::DirEntry) -> bool {
    let is = |names: &[&str]| names.iter().any(|n| e.file_name().eq_ignore_ascii_case(n));
    if e.file_type().is_dir() {
        e.depth() == 1 && is(&SYSTEM_FOLDERS)
    } else {
        is(&SYSTEM_FILES) || (e.depth() == 1 && is(&SWAP_FILES))
    }
}

/// Reading an online-only file (OneDrive and others) would download it.
#[cfg(windows)]
fn is_cloud_only(m: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_ATTRIBUTE_OFFLINE, FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS, FILE_ATTRIBUTE_RECALL_ON_OPEN,
    };
    const ONLINE: u32 = FILE_ATTRIBUTE_OFFLINE
        | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS
        | FILE_ATTRIBUTE_RECALL_ON_OPEN;
    m.file_attributes() & ONLINE != 0
}

#[cfg(not(windows))]
fn is_cloud_only(_: &std::fs::Metadata) -> bool {
    false
}

/// Path below the root, and whether it survived conversion to text.
fn relative(root: &Path, path: &Path) -> (String, bool) {
    let rel = path.strip_prefix(root).unwrap_or(path);
    match rel.to_str() {
        Some(s) => (s.to_string(), true),
        None => (rel.to_string_lossy().into_owned(), false),
    }
}

pub(crate) fn mtime(m: &std::fs::Metadata) -> i64 {
    m.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos() as i64)
}

struct Meter<'a> {
    report: Report<'a>,
    files: AtomicUsize,
    bytes: AtomicU64,
    files_total: usize,
    bytes_total: u64,
    stopped: AtomicBool,
}

impl Meter<'_> {
    fn stopped(&self) -> bool {
        self.stopped.load(Relaxed)
    }

    fn tick(&self) -> Result<()> {
        let go_on = (self.report)(Progress {
            listing: false,
            files_done: self.files.load(Relaxed),
            files_total: self.files_total,
            bytes_done: self.bytes.load(Relaxed),
            bytes_total: self.bytes_total,
        });
        if !go_on {
            self.stopped.store(true, Relaxed);
        }
        if self.stopped() {
            return Err(Problem::Cancelled.into());
        }
        Ok(())
    }
}

fn hash_file(f: &Found, meter: &Meter) -> Result<blake3::Hash> {
    meter.tick()?;
    let mut file = File::open(&f.full).context("cannot open")?;
    let mut hasher = blake3::Hasher::new();
    let mut buf = vec![0; (f.size + 1).min(READ_SIZE) as usize];
    loop {
        let n = match file.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e).context("cannot read"),
        };
        hasher.update(&buf[..n]);
        meter.bytes.fetch_add(n as u64, Relaxed);
        meter.tick()?;
    }
    let after = file.metadata()?;
    if hasher.count() != f.size || after.len() != f.size || mtime(&after) != f.mtime {
        bail!(CHANGED);
    }
    meter.files.fetch_add(1, Relaxed);
    Ok(hasher.finalize())
}
