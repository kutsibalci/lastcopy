//! The only part of lastcopy that writes: it adds files to a folder the user
//! chose, or puts a good copy next to a damaged file. It never deletes or overwrites a file that was already there.

use crate::scan::{mtime, Progress, CHANGED, DUPLICATE_LIST};
use crate::volume::volume_of;
use crate::{display_path, Catalog, FileEntry, Issue, Problem};
use anyhow::{bail, Context, Result};
use std::collections::{HashMap, HashSet};
use std::fs::{self, File, FileTimes};
use std::io::{ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

const PART: &str = ".lastcopy-part";

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum BackupMode {
    /// Each content once, in the folder where it was first found.
    OneOfEach,
    /// Every file and folder, repeats included.
    Exact,
    /// Each content that no other disk holds, without files made by programs.
    /// Goes below one folder for the whole computer.
    Missing,
}

#[derive(Debug)]
struct Item {
    from: PathBuf,
    to: PathBuf,
    file: FileEntry,
    mtime: i64,
    hash: [u8; 32],
}

/// A file left out because its content is stored elsewhere on the target.
#[derive(Debug)]
struct Skipped {
    folder: PathBuf,
    path: String,
    kept: String,
}

#[derive(Debug)]
pub struct BackupPlan {
    /// Folders that must stay reachable: the originals and the target.
    needed: Vec<PathBuf>,
    token: String,
    items: Vec<Item>,
    folders: Vec<PathBuf>,
    skipped: Vec<Skipped>,
    /// Files to copy.
    pub files: usize,
    pub bytes: u64,
    /// Files already in place from an earlier backup.
    pub present: usize,
    /// Repeats that are left out.
    pub repeats: usize,
    /// Files the scan could not read; they will not be in the backup.
    pub issues: Vec<Issue>,
    pub free: Option<u64>,
    /// The target is on the same physical disk as an original.
    pub same_disk: bool,
}

#[derive(Debug, Default)]
pub struct BackupResult {
    pub copied: usize,
    pub bytes: u64,
    pub failed: Vec<Issue>,
}

impl Catalog {
    /// Works out what a backup would copy. Uses the last scans, so scan first.
    pub fn plan_backup(
        &self,
        sources: &[String],
        target: &Path,
        mode: BackupMode,
    ) -> Result<BackupPlan> {
        let target = target
            .canonicalize()
            .ok()
            .filter(|t| t.is_dir())
            .ok_or_else(|| Problem::NotAFolder(target.to_path_buf()))?;
        let target_volume = volume_of(&target);
        let mut plan = BackupPlan {
            needed: vec![target.clone()],
            token: String::new(),
            items: Vec::new(),
            folders: Vec::new(),
            skipped: Vec::new(),
            files: 0,
            bytes: 0,
            present: 0,
            repeats: 0,
            issues: self.issues(None)?,
            free: fs4::available_space(&target).ok(),
            same_disk: false,
        };
        plan.issues.retain(|i| sources.contains(&i.source));

        // Damaged copies on the target do not count, and damaged originals are
        // left out, so that a backup never spreads bad content.
        let mut bad_copies = HashSet::new();
        let mut bad_originals = HashSet::new();
        for d in self.damaged()? {
            if sources.contains(&d.file.source) {
                plan.issues.push(Issue {
                    source: d.file.source.clone(),
                    path: d.file.path.clone(),
                    message: crate::DAMAGED.into(),
                });
                bad_originals.insert((d.file.source, d.file.path));
            } else {
                bad_copies.insert(self.source(&d.file.source)?.root.join(d.file.path));
            }
        }
        let already_there = |item: &Item| !bad_copies.contains(&item.to) && holds(&item.to, item);

        let mut names = HashSet::new();
        let mut files = Vec::new();
        for name in sources {
            let root = self.locate(name, false)?;
            if target.starts_with(&root) || root.starts_with(&target) {
                return Err(Problem::BackupInside(display_path(&root)).into());
            }
            plan.needed.push(root.clone());
            let source = self.source(name)?;
            if !source.complete {
                return Err(Problem::NotScanned(name.clone()).into());
            }
            let device = volume_of(&root).device;
            plan.same_disk |= device.is_some() && device == target_volume.device;

            let base = match root.file_name() {
                Some(n) => n.to_string_lossy().into_owned(),
                None => safe_name(&source.disk),
            };
            let folder_name = (1..)
                .map(|n| {
                    if n == 1 {
                        base.clone()
                    } else {
                        format!("{base} ({n})")
                    }
                })
                .find(|n| names.insert(n.to_lowercase()))
                .expect("unbounded range");
            let folder = if mode == BackupMode::Missing {
                target.join(safe_name(&source.disk)).join(below(&root))
            } else {
                target.join(folder_name)
            };

            if mode == BackupMode::Exact {
                let scope = self.scope(&source, &root)?;
                let dirs = crate::scan::entries(&root, &scope)
                    .filter_map(|e| e.ok())
                    .filter(|e| e.file_type().is_dir());
                for d in dirs {
                    if let Ok(rel) = d.path().strip_prefix(&root) {
                        plan.folders.push(folder.join(rel));
                    }
                }
            }
            let mut q = self.db.prepare(
                "SELECT path, size, mtime, hash FROM files
                 WHERE source_id = ?1 AND (?2 OR (size > 0 AND junk = 0)) ORDER BY path",
            )?;
            let mut rows = q.query(rusqlite::params![source.id, mode != BackupMode::Missing])?;
            while let Some(r) = rows.next()? {
                let path: String = r.get(0)?;
                let item = Item {
                    from: root.join(&path),
                    to: folder.join(&path),
                    mtime: r.get(2)?,
                    hash: r.get(3)?,
                    file: FileEntry {
                        source: name.clone(),
                        path,
                        size: r.get::<_, i64>(1)? as u64,
                    },
                };
                if !bad_originals.contains(&(name.clone(), item.file.path.clone())) {
                    files.push((folder.clone(), item));
                }
            }
        }

        if mode == BackupMode::Missing {
            let safe = self.held_elsewhere(sources, &target)?;
            let before = files.len();
            files.retain(|(_, item)| !safe.contains(&item.hash));
            plan.repeats += before - files.len();
        }

        // Where each content already is, or will be, on the target.
        let mut kept: HashMap<[u8; 32], PathBuf> = HashMap::new();
        if mode != BackupMode::Exact {
            for (_, item) in files.iter().filter(|(_, i)| i.file.size > 0) {
                if !kept.contains_key(&item.hash) && already_there(item) {
                    kept.insert(item.hash, item.to.clone());
                }
            }
            self.find_on_target(&target, sources, &mut kept)?;
        }
        for (folder, mut item) in files {
            let single = mode != BackupMode::Exact && item.file.size > 0;
            match kept.get(&item.hash).filter(|_| single) {
                Some(place) if *place == item.to => {
                    plan.present += 1;
                    continue;
                }
                Some(place) => {
                    plan.repeats += 1;
                    if mode == BackupMode::OneOfEach {
                        plan.skipped.push(Skipped {
                            folder,
                            path: item.file.path,
                            kept: display_path(place),
                        });
                    }
                    continue;
                }
                None if already_there(&item) => {
                    plan.present += 1;
                    continue;
                }
                None => {}
            }
            // Another version is there: keep it and put ours next to it.
            match free_place(&item) {
                Some(to) => item.to = to,
                None => {
                    plan.present += 1;
                    continue;
                }
            }
            if single {
                kept.insert(item.hash, item.to.clone());
            }
            plan.files += 1;
            plan.bytes += item.file.size;
            plan.items.push(item);
        }
        Ok(plan)
    }

    /// Contents with a good copy on a disk that neither holds these sources nor
    /// is the target, whose files are checked one by one instead.
    fn held_elsewhere(&self, sources: &[String], target: &Path) -> Result<HashSet<[u8; 32]>> {
        let volume = volume_of(target);
        let all = self.sources()?;
        let own: HashSet<&str> = all
            .iter()
            .filter(|s| sources.contains(&s.name))
            .map(|s| s.disk.as_str())
            .collect();
        let mut held = HashSet::new();
        for s in &all {
            if own.contains(s.disk.as_str()) || is_on(s, &volume) {
                continue;
            }
            let mut q = self.db.prepare(
                "SELECT hash FROM files f WHERE source_id = ?1 AND NOT EXISTS (
                     SELECT 1 FROM damage d WHERE d.source_id = f.source_id AND d.path = f.path)",
            )?;
            for hash in q.query_map([s.id], |r| r.get(0))? {
                held.insert(hash?);
            }
        }
        Ok(held)
    }

    /// Contents that other scans found on the target disk and that are still
    /// there, unchanged.
    fn find_on_target(
        &self,
        target: &Path,
        except: &[String],
        kept: &mut HashMap<[u8; 32], PathBuf>,
    ) -> Result<()> {
        let volume = volume_of(target);
        for s in self.sources()? {
            if except.contains(&s.name) {
                continue;
            }
            if !is_on(&s, &volume) {
                continue;
            }
            let mut q = self
                .db
                .prepare("SELECT path, size, mtime, hash FROM files WHERE source_id = ?1")?;
            let mut rows = q.query([s.id])?;
            while let Some(r) = rows.next()? {
                let hash: [u8; 32] = r.get(3)?;
                if kept.contains_key(&hash) {
                    continue;
                }
                let path = s.root.join(r.get::<_, String>(0)?);
                if unchanged(&path, r.get::<_, i64>(1)? as u64, r.get(2)?) {
                    kept.insert(hash, path);
                }
            }
        }
        Ok(())
    }
}

impl Catalog {
    /// Puts a good copy next to a damaged file, named "photo (label).jpg", and
    /// returns its path. The damaged file stays for the user to judge.
    pub fn restore(
        &self,
        source: &str,
        path: &str,
        label: &str,
        progress: impl Fn(Progress) -> bool,
    ) -> Result<PathBuf> {
        let id = self.source(source)?.id;
        let hash: [u8; 32] = self
            .db
            .query_row(
                "SELECT old_hash FROM damage WHERE source_id = ?1 AND path = ?2",
                rusqlite::params![id, path],
                |r| r.get(0),
            )
            .context("this file is not marked as damaged")?;
        let damaged = self.locate(source, false)?.join(path);
        let stem = damaged.file_stem().unwrap_or_default().to_string_lossy();
        let ext = damaged
            .extension()
            .map(|e| format!(".{}", e.to_string_lossy()))
            .unwrap_or_default();
        let to = damaged.with_file_name(format!("{stem} ({}){ext}", safe_name(label)));

        let mut q = self.db.prepare(
            "SELECT s.name, f.path, f.size, f.mtime
             FROM files f JOIN sources s ON s.id = f.source_id
             WHERE f.hash = ?1 ORDER BY s.name, f.path",
        )?;
        let copies = q
            .query_map([hash], |r| {
                let file = FileEntry {
                    source: r.get(0)?,
                    path: r.get(1)?,
                    size: r.get::<_, i64>(2)? as u64,
                };
                Ok((file, r.get::<_, i64>(3)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let mut last = anyhow::anyhow!("no good copy is known");
        for (file, mtime) in copies {
            let root = match self.locate(&file.source, false) {
                Ok(root) => root,
                Err(e) => {
                    last = e;
                    continue;
                }
            };
            let total = file.size;
            let mut item = Item {
                from: root.join(&file.path),
                to: to.clone(),
                file,
                mtime,
                hash,
            };
            if to.symlink_metadata().is_ok() {
                // The date may match by chance here, so only content counts.
                if same_content(&to, &item) {
                    return Ok(to);
                }
                match free_place(&item) {
                    Some(place) => item.to = place,
                    None => return Ok(to),
                }
            }
            let mut read = 0;
            // The copy is checked while it is made; a bad one is not used.
            let result = copy(&item, "", |bytes| {
                read += bytes;
                progress(Progress {
                    listing: false,
                    files_done: 0,
                    files_total: 1,
                    bytes_done: read,
                    bytes_total: total,
                })
            });
            match result {
                Ok(()) => return Ok(item.to),
                Err(e) if e.downcast_ref() == Some(&Problem::Cancelled) => return Err(e),
                Err(e) if is_full(&e) => return Err(Problem::NoSpace.into()),
                Err(e) => last = e,
            }
        }
        Err(last)
    }
}

impl BackupPlan {
    /// Makes this the run of a remembered backup. Temporary files that an
    /// earlier run left behind carry the same token and are replaced.
    pub fn for_job(mut self, job: &crate::Job) -> Self {
        self.token = format!("-{}", job.token);
        self
    }

    /// Copies the files. Each copy is checked against the scan while it is
    /// written and appears under its own name only once it is whole.
    /// Returning false from `progress` stops; the next backup continues.
    pub fn run(&self, progress: impl Fn(Progress) -> bool) -> Result<BackupResult> {
        if self.free.is_some_and(|free| free < self.bytes) {
            return Err(Problem::NoSpace.into());
        }
        for f in &self.folders {
            fs::create_dir_all(f).with_context(|| format!("cannot create {}", display_path(f)))?;
        }
        let mut done = BackupResult::default();
        let mut read = 0;
        for (n, item) in self.items.iter().enumerate() {
            let before = read;
            let result = copy(item, &self.token, |bytes| {
                read += bytes;
                progress(Progress {
                    listing: false,
                    files_done: n,
                    files_total: self.files,
                    bytes_done: read,
                    bytes_total: self.bytes,
                })
            });
            read = before + item.file.size;
            match result {
                Ok(()) => {
                    done.copied += 1;
                    done.bytes += item.file.size;
                }
                Err(e) if e.downcast_ref() == Some(&Problem::Cancelled) => return Err(e),
                Err(e) if is_full(&e) => return Err(Problem::NoSpace.into()),
                // Without this, every remaining file would fail one by one.
                Err(_) if self.needed.iter().any(|f| !f.is_dir()) => {
                    return Err(Problem::Unplugged.into())
                }
                Err(e) => done.failed.push(Issue {
                    source: item.file.source.clone(),
                    path: item.file.path.clone(),
                    message: format!("{e:#}"),
                }),
            }
        }
        self.write_lists()?;
        Ok(done)
    }

    /// Notes next to each copied folder where the left out repeats can be found.
    fn write_lists(&self) -> Result<()> {
        let mut by_folder: HashMap<&Path, Vec<&Skipped>> = HashMap::new();
        for s in &self.skipped {
            by_folder.entry(&s.folder).or_default().push(s);
        }
        for (folder, skipped) in by_folder {
            fs::create_dir_all(folder)?;
            // The mark and semicolons let Excel open it directly.
            let mut text = String::from("\u{feff}file;same content is at\r\n");
            for s in skipped {
                text += &format!("{};{}\r\n", quoted(&s.path), quoted(&s.kept));
            }
            fs::write(folder.join(DUPLICATE_LIST), text)?;
        }
        Ok(())
    }
}

fn quoted(s: &str) -> String {
    format!("\"{}\"", s.replace('"', "\"\""))
}

fn is_full(e: &anyhow::Error) -> bool {
    e.chain()
        .filter_map(|c| c.downcast_ref::<std::io::Error>())
        .any(|io| io.kind() == ErrorKind::StorageFull)
}

fn copy(item: &Item, token: &str, mut go_on: impl FnMut(u64) -> bool) -> Result<()> {
    if !go_on(0) {
        return Err(Problem::Cancelled.into());
    }
    if let Some(parent) = item.to.parent() {
        fs::create_dir_all(parent).context("cannot create folder")?;
    }
    let (part, file) = new_part(&item.to, token)?;
    let result = copy_to_part(item, file, go_on).and_then(|()| {
        // rename() would replace a file that appeared in the meantime.
        if item.to.symlink_metadata().is_ok() {
            bail!("a file with this name appeared in the backup");
        }
        fs::rename(&part, &item.to).context("cannot finish copy")
    });
    if result.is_err() {
        let _ = fs::remove_file(&part);
    }
    result
}

/// A temporary file next to the target, never one that belongs to others.
fn new_part(to: &Path, token: &str) -> Result<(PathBuf, File)> {
    for n in 1.. {
        let mut name = to.as_os_str().to_owned();
        name.push(PART);
        name.push(token);
        if n > 1 {
            name.push(format!("-{n}"));
        }
        let path = PathBuf::from(name);
        if !token.is_empty() {
            // Only this backup knows the token, so the file is our own.
            let _ = fs::remove_file(&path);
        }
        match File::create_new(&path) {
            Ok(file) => return Ok((path, file)),
            Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e).context("cannot write"),
        }
    }
    unreachable!("unbounded range")
}

fn copy_to_part(item: &Item, mut to: File, mut go_on: impl FnMut(u64) -> bool) -> Result<()> {
    let mut from = File::open(&item.from).context("cannot open")?;
    let mut hasher = blake3::Hasher::new();
    let mut buf = vec![0; (item.file.size + 1).min(1 << 20) as usize];
    loop {
        let n = match from.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            Err(e) => return Err(e).context("cannot read"),
        };
        hasher.update(&buf[..n]);
        to.write_all(&buf[..n]).context("cannot write")?;
        if !go_on(n as u64) {
            return Err(Problem::Cancelled.into());
        }
    }
    if hasher.finalize() != blake3::Hash::from(item.hash) {
        bail!(CHANGED);
    }
    if item.mtime > 0 {
        let time = UNIX_EPOCH + Duration::from_nanos(item.mtime as u64);
        // Some file systems refuse old dates; the content still counts.
        let _ = to.set_times(FileTimes::new().set_modified(time));
    }
    // On the disk before it gets its real name: after a power cut or a pulled
    // plug, a file under that name is never half written.
    to.sync_all().context("cannot write")?;
    Ok(())
}

/// Same size and date. FAT keeps dates to two seconds.
fn unchanged(path: &Path, size: u64, time: i64) -> bool {
    path.metadata()
        .is_ok_and(|m| m.is_file() && m.len() == size && (mtime(&m) - time).abs() <= 2_000_000_000)
}

fn holds(path: &Path, item: &Item) -> bool {
    if unchanged(path, item.file.size, item.mtime) {
        return true;
    }
    same_content(path, item)
}

fn same_content(path: &Path, item: &Item) -> bool {
    path.metadata()
        .is_ok_and(|m| m.is_file() && m.len() == item.file.size)
        && File::open(path).is_ok_and(|f| {
            let mut h = blake3::Hasher::new();
            h.update_reader(f).is_ok() && h.finalize() == blake3::Hash::from(item.hash)
        })
}

/// First unused name: "a.txt", then "a (2).txt". None if one of them already
/// holds this content.
fn free_place(item: &Item) -> Option<PathBuf> {
    if item.to.symlink_metadata().is_err() {
        return Some(item.to.clone());
    }
    let stem = item.to.file_stem().unwrap_or_default().to_string_lossy();
    let ext = item
        .to
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_default();
    for n in 2.. {
        let path = item.to.with_file_name(format!("{stem} ({n}){ext}"));
        if path.symlink_metadata().is_err() {
            return Some(path);
        }
        if holds(&path, item) {
            return None;
        }
    }
    unreachable!("unbounded range")
}

fn safe_name(name: &str) -> String {
    let clean: String = name
        .chars()
        .map(|c| {
            if c.is_control() || r#"<>:"/\|?*"#.contains(c) {
                '_'
            } else {
                c
            }
        })
        .collect();
    let clean = clean.trim().trim_end_matches('.').to_string();
    if clean.is_empty() {
        "disk".into()
    } else {
        clean
    }
}

/// Whether a source is on a volume, and connected.
fn is_on(s: &crate::Source, volume: &crate::volume::Volume) -> bool {
    let there = volume_of(&s.root);
    if volume.serial.is_some() {
        volume.serial == s.volume && there.serial == s.volume
    } else {
        there.device.is_some() && there.device == volume.device
    }
}

/// A full path as folders below another one: C:\\Users\\x becomes C\\Users\\x.
fn below(root: &Path) -> PathBuf {
    use std::path::{Component, Prefix};
    root.components()
        .filter_map(|c| match c {
            Component::Normal(n) => Some(PathBuf::from(n)),
            Component::Prefix(p) => match p.kind() {
                Prefix::Disk(d) | Prefix::VerbatimDisk(d) => {
                    Some(PathBuf::from((d as char).to_string()))
                }
                _ => None,
            },
            _ => None,
        })
        .collect()
}
