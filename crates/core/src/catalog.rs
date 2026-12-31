use crate::volume::{relocate, volume_of};
use crate::Problem;
use anyhow::{Context, Result};
use rusqlite::{params, Connection, OptionalExtension};
use std::path::{Path, PathBuf};

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS sources (
    id        INTEGER PRIMARY KEY,
    name      TEXT NOT NULL UNIQUE,
    root      TEXT NOT NULL,
    disk      TEXT NOT NULL,          -- copies on the same disk count once
    last_scan INTEGER,                -- unix seconds of last finished scan
    complete  INTEGER NOT NULL DEFAULT 0,
    volume    TEXT,                   -- volume serial, where known
    whole     INTEGER NOT NULL DEFAULT 0, -- root is the top of its volume
    personal  INTEGER NOT NULL DEFAULT 0  -- skips programs and their data
);
CREATE TABLE IF NOT EXISTS files (
    source_id INTEGER NOT NULL REFERENCES sources(id) ON DELETE CASCADE,
    path      TEXT NOT NULL,          -- relative to the source root
    size      INTEGER NOT NULL,
    mtime     INTEGER NOT NULL,       -- nanoseconds
    hash      BLOB NOT NULL,
    junk      INTEGER NOT NULL DEFAULT 0, -- made by a program, see junk.rs
    PRIMARY KEY (source_id, path)
) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS files_by_hash ON files(hash);
CREATE TABLE IF NOT EXISTS issues (
    source_id INTEGER NOT NULL REFERENCES sources(id) ON DELETE CASCADE,
    path      TEXT NOT NULL,
    message   TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS damage (
    source_id INTEGER NOT NULL REFERENCES sources(id) ON DELETE CASCADE,
    path      TEXT NOT NULL,
    size      INTEGER NOT NULL,
    mtime     INTEGER NOT NULL,
    old_hash  BLOB NOT NULL,          -- content before it changed by itself
    found     INTEGER NOT NULL,
    PRIMARY KEY (source_id, path)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS rules (
    id     INTEGER PRIMARY KEY,
    kind   TEXT NOT NULL UNIQUE,
    copies INTEGER NOT NULL,
    apart  INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS jobs (
    id      INTEGER PRIMARY KEY,
    sources TEXT NOT NULL,            -- names, one per line
    target  TEXT NOT NULL,
    disk    TEXT NOT NULL,
    exact   INTEGER NOT NULL,         -- 0 one of each, 1 exact, 2 missing
    token   TEXT NOT NULL,
    volume  TEXT
);
CREATE TABLE IF NOT EXISTS places (disk TEXT PRIMARY KEY, place TEXT NOT NULL);
";

/// Number of distinct disks holding each content. Empty files are ignored.
const COPIES: &str = "
    SELECT f.hash AS hash, MAX(f.size) AS size, COUNT(DISTINCT s.disk) AS disks, MIN(f.junk) AS junk
    FROM files f JOIN sources s ON s.id = f.source_id
    WHERE f.size > 0 GROUP BY f.hash";

pub struct Catalog {
    pub(crate) db: Connection,
}

#[derive(Debug, Clone)]
pub struct Source {
    pub id: i64,
    pub name: String,
    pub root: PathBuf,
    pub disk: String,
    pub last_scan: Option<i64>,
    pub complete: bool,
    pub volume: Option<String>,
    /// The whole volume is covered, not just a folder on it.
    pub whole: bool,
    /// A whole computer without its programs. Never a basis for wiping.
    pub personal: bool,
}

/// What would happen if a folder were added.
#[derive(Debug, Clone)]
pub struct Probe {
    pub root: PathBuf,
    /// Disk of an existing source that this folder shares.
    pub known_disk: Option<String>,
    pub label: Option<String>,
    pub whole: bool,
}

#[derive(Debug)]
pub struct AddedSource {
    pub disk: String,
    /// The disk was recognised as one that another source is on.
    pub joined: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FileEntry {
    pub source: String,
    pub path: String,
    pub size: u64,
}

#[derive(Debug, Clone)]
pub struct Issue {
    pub source: String,
    pub path: String,
    pub message: String,
}

#[derive(Debug, Default)]
pub struct Overview {
    /// Distinct contents, not file names.
    pub single_copy: u64,
    pub single_copy_bytes: u64,
    pub safe: u64,
    pub safe_bytes: u64,
    pub unreadable: u64,
    /// Contents made by programs, left out of the numbers above.
    pub hidden: u64,
}

#[derive(Debug)]
pub struct WipeReport {
    pub disk: String,
    /// The verdict covers these folders only, not the rest of the disk.
    pub roots: Vec<PathBuf>,
    pub only_here: Vec<FileEntry>,
    pub issues: Vec<Issue>,
    pub unfinished: Vec<String>,
    /// Every scanned root is a whole volume.
    pub whole: bool,
    /// Oldest scan the verdict relies on for the copies elsewhere.
    pub oldest_evidence: Option<i64>,
}

impl WipeReport {
    pub fn all_copied(&self) -> bool {
        self.only_here.is_empty() && self.issues.is_empty() && self.unfinished.is_empty()
    }
}

impl Catalog {
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let db = Connection::open(path)
            .with_context(|| format!("cannot open catalog {}", path.display()))?;
        db.execute_batch(
            "PRAGMA journal_mode = WAL; PRAGMA busy_timeout = 10000; PRAGMA foreign_keys = ON;",
        )?;
        db.execute_batch(SCHEMA)?;
        // Catalogs made by 0.1 lack the volume columns.
        if db.prepare("SELECT volume FROM sources").is_err() {
            db.execute_batch(
                "ALTER TABLE sources ADD COLUMN volume TEXT;
                 ALTER TABLE sources ADD COLUMN whole INTEGER NOT NULL DEFAULT 0;",
            )?;
        }
        let old_files = db.prepare("SELECT junk FROM files").is_err();
        if db.prepare("SELECT personal FROM sources").is_err() {
            db.execute_batch("ALTER TABLE sources ADD COLUMN personal INTEGER NOT NULL DEFAULT 0")?;
        }
        if old_files {
            db.execute_batch("ALTER TABLE files ADD COLUMN junk INTEGER NOT NULL DEFAULT 0")?;
            let tx = db.unchecked_transaction()?;
            for s in Self::list(&tx)? {
                mark_junk(&tx, s.id)?;
            }
            tx.commit()?;
        }
        Ok(Self { db })
    }

    /// Looks at a folder without registering it.
    pub fn probe(&self, root: &Path) -> Result<Probe> {
        self.probe_as(root, false)
    }

    fn probe_as(&self, root: &Path, personal: bool) -> Result<Probe> {
        let root = root
            .canonicalize()
            .ok()
            .filter(|r| r.is_dir())
            .ok_or_else(|| Problem::NotAFolder(root.to_path_buf()))?;
        let volume = volume_of(&root);
        let mut known_disk = None;
        for s in self.sources()? {
            let there = volume_of(&s.root);
            let connected = s.volume.is_none() || s.volume == there.serial;
            let same_volume = match (&s.volume, &volume.serial) {
                (Some(a), Some(b)) => a == b,
                _ => connected && there.device.is_some() && there.device == volume.device,
            };
            // Inside a whole computer, other sources look after themselves.
            let allowed = root != s.root
                && ((s.personal && root.starts_with(&s.root))
                    || (personal && s.root.starts_with(&root)));
            let overlaps = root.starts_with(&s.root) || s.root.starts_with(&root);
            if same_volume && overlaps && !allowed {
                return Err(Problem::Overlaps(s.name).into());
            }
            let same_device = connected && there.device.is_some() && there.device == volume.device;
            if known_disk.is_none() && (same_volume || same_device) {
                known_disk = Some(s.disk);
            }
        }
        Ok(Probe {
            root,
            known_disk,
            label: volume.label,
            whole: volume.is_root,
        })
    }

    /// Registers a folder. Without an explicit `disk`, a folder on the same
    /// physical disk as a known source joins that source's disk.
    pub fn add_source(&self, name: &str, root: &Path, disk: Option<&str>) -> Result<AddedSource> {
        self.register(name, root, disk, false)
    }

    /// Registers a drive or home folder without programs and their data. Folders
    /// that are registered on their own are left to those sources.
    /// The disk is called `new_disk` unless it is already known.
    pub fn add_personal(&self, name: &str, root: &Path, new_disk: &str) -> Result<AddedSource> {
        let known = self.probe_as(root, true)?.known_disk;
        let disk = known.as_deref().unwrap_or(new_disk);
        self.register(name, root, Some(disk), true)
    }

    fn register(
        &self,
        name: &str,
        root: &Path,
        disk: Option<&str>,
        personal: bool,
    ) -> Result<AddedSource> {
        let sources = self.sources()?;
        if sources.iter().any(|s| s.name == name) {
            return Err(Problem::NameTaken(name.into()).into());
        }
        let probe = self.probe_as(root, personal)?;
        let root_text = probe
            .root
            .to_str()
            .context("folder path is not valid Unicode")?;
        let joined = disk.is_none() && probe.known_disk.is_some();
        let disk = disk
            .map(String::from)
            .or(probe.known_disk)
            .unwrap_or_else(|| name.to_string());
        let volume = volume_of(&probe.root).serial;
        let tx = self.db.unchecked_transaction()?;
        // The new source takes over its files; counted twice, one file would
        // look like two copies.
        for s in sources.iter().filter(|s| s.personal && s.volume == volume) {
            if let Ok(below) = probe.root.strip_prefix(&s.root) {
                let mut from = below.to_string_lossy().into_owned();
                from.push(std::path::MAIN_SEPARATOR);
                for table in ["files", "issues", "damage"] {
                    tx.execute(
                        &format!(
                            "DELETE FROM {table}
                             WHERE source_id = ?1 AND substr(path, 1, length(?2)) = ?2"
                        ),
                        params![s.id, from],
                    )?;
                }
            }
        }
        tx.execute(
            "INSERT INTO sources (name, root, disk, volume, whole, personal)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                name,
                root_text,
                disk,
                volume,
                probe.whole && !personal,
                personal
            ],
        )?;
        tx.commit()?;
        Ok(AddedSource { disk, joined })
    }

    /// Current location of a source, following a changed drive letter.
    pub fn locate(&self, name: &str, accept_changes: bool) -> Result<PathBuf> {
        let s = self.source(name)?;
        let here = volume_of(&s.root);
        if s.root.is_dir() && (s.volume.is_none() || s.volume == here.serial) {
            return Ok(s.root);
        }
        if let Some(root) = s.volume.as_deref().and_then(|v| relocate(&s.root, v)) {
            self.db.execute(
                "UPDATE sources SET root = ?2 WHERE id = ?1",
                params![s.id, root.to_str()],
            )?;
            return Ok(root);
        }
        if !s.root.is_dir() {
            return Err(Problem::NotConnected(s.name).into());
        }
        if !accept_changes {
            return Err(Problem::WrongDisk(s.name).into());
        }
        self.db.execute(
            "UPDATE sources SET volume = ?2 WHERE id = ?1",
            params![s.id, here.serial],
        )?;
        Ok(s.root)
    }

    pub fn remove_source(&self, name: &str) -> Result<()> {
        if self
            .db
            .execute("DELETE FROM sources WHERE name = ?1", [name])?
            == 0
        {
            return Err(Problem::UnknownSource(name.into()).into());
        }
        Ok(())
    }

    pub fn sources(&self) -> Result<Vec<Source>> {
        Self::list(&self.db)
    }

    fn list(db: &Connection) -> Result<Vec<Source>> {
        let mut q = db.prepare(
            "SELECT id, name, root, disk, last_scan, complete, volume, whole, personal FROM sources ORDER BY name",
        )?;
        let rows = q.query_map([], |r| {
            Ok(Source {
                id: r.get(0)?,
                name: r.get(1)?,
                root: PathBuf::from(r.get::<_, String>(2)?),
                disk: r.get(3)?,
                last_scan: r.get(4)?,
                complete: r.get(5)?,
                volume: r.get(6)?,
                whole: r.get(7)?,
                personal: r.get(8)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn source(&self, name: &str) -> Result<Source> {
        self.sources()?
            .into_iter()
            .find(|s| s.name == name)
            .ok_or_else(|| Problem::UnknownSource(name.into()).into())
    }

    /// Unless `all`, contents made by programs are only counted in `hidden`.
    pub fn overview(&self, all: bool) -> Result<Overview> {
        let mut o = self.db.query_row(
            &format!(
                "SELECT COALESCE(SUM(shown * (disks = 1)), 0),
                        COALESCE(SUM(shown * size * (disks = 1)), 0),
                        COALESCE(SUM(shown * (disks > 1)), 0),
                        COALESCE(SUM(shown * size * (disks > 1)), 0),
                        COALESCE(SUM(junk), 0)
                 FROM (SELECT *, (?1 OR junk = 0) AS shown FROM ({COPIES}))"
            ),
            [all],
            |r| {
                Ok(Overview {
                    single_copy: r.get::<_, i64>(0)? as u64,
                    single_copy_bytes: r.get::<_, i64>(1)? as u64,
                    safe: r.get::<_, i64>(2)? as u64,
                    safe_bytes: r.get::<_, i64>(3)? as u64,
                    unreadable: 0,
                    hidden: r.get::<_, i64>(4)? as u64,
                })
            },
        )?;
        o.unreadable = self
            .db
            .query_row("SELECT COUNT(*) FROM issues", [], |r| r.get::<_, i64>(0))?
            as u64;
        Ok(o)
    }

    /// Files whose content is on a single disk, largest first. Those made by
    /// programs come last, or not at all unless `all`.
    pub fn single_copies(&self, disk: Option<&str>, all: bool) -> Result<Vec<FileEntry>> {
        let mut q = self.db.prepare(&format!(
            "SELECT s.name, f.path, f.size
             FROM files f JOIN sources s ON s.id = f.source_id
             JOIN ({COPIES}) c ON c.hash = f.hash
             WHERE c.disks = 1 AND (?1 IS NULL OR s.disk = ?1) AND (?2 OR c.junk = 0)
             ORDER BY c.junk, f.size DESC, s.name, f.path"
        ))?;
        let rows = q.query_map(params![disk, all], |r| {
            Ok(FileEntry {
                source: r.get(0)?,
                path: r.get(1)?,
                size: r.get::<_, i64>(2)? as u64,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn issues(&self, disk: Option<&str>) -> Result<Vec<Issue>> {
        let mut q = self.db.prepare(
            "SELECT s.name, i.path, i.message
             FROM issues i JOIN sources s ON s.id = i.source_id
             WHERE ?1 IS NULL OR s.disk = ?1 ORDER BY s.name, i.path",
        )?;
        let rows = q.query_map([disk], |r| {
            Ok(Issue {
                source: r.get(0)?,
                path: r.get(1)?,
                message: r.get(2)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Is everything scanned on this disk also present on another disk?
    pub fn can_wipe(&self, disk: &str) -> Result<WipeReport> {
        let here: Vec<Source> = self
            .sources()?
            .into_iter()
            .filter(|s| s.disk == disk)
            .collect();
        if here.is_empty() {
            return Err(Problem::UnknownDisk(disk.into()).into());
        }
        let oldest_evidence = self
            .db
            .query_row(
                "SELECT MIN(o.last_scan) FROM sources o
                 WHERE o.disk <> ?1 AND EXISTS (
                     SELECT 1 FROM files x
                     WHERE x.source_id = o.id AND x.size > 0 AND x.hash IN (
                         SELECT f.hash FROM files f JOIN sources s ON s.id = f.source_id
                         WHERE s.disk = ?1))",
                [disk],
                |r| r.get::<_, Option<i64>>(0),
            )
            .optional()?
            .flatten();
        Ok(WipeReport {
            disk: disk.to_string(),
            roots: here.iter().map(|s| s.root.clone()).collect(),
            only_here: self.single_copies(Some(disk), true)?,
            issues: self.issues(Some(disk))?,
            unfinished: here
                .iter()
                .filter(|s| !s.complete)
                .map(|s| s.name.clone())
                .collect(),
            whole: here.iter().all(|s| s.whole),
            oldest_evidence,
        })
    }
}

/// Records which files of a source were made by programs.
pub(crate) fn mark_junk(db: &Connection, source: i64) -> Result<()> {
    let rows: Vec<(String, bool)> = db
        .prepare("SELECT path, junk FROM files WHERE source_id = ?1")?
        .query_map([source], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    let (paths, before): (Vec<String>, Vec<bool>) = rows.into_iter().unzip();
    let mut q = db.prepare("UPDATE files SET junk = ?3 WHERE source_id = ?1 AND path = ?2")?;
    for ((path, before), junk) in paths.iter().zip(before).zip(crate::junk::classify(&paths)) {
        if junk != before {
            q.execute(params![source, path, junk])?;
        }
    }
    Ok(())
}
