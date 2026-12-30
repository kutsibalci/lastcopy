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
    whole     INTEGER NOT NULL DEFAULT 0  -- root is the top of its volume
);
CREATE TABLE IF NOT EXISTS files (
    source_id INTEGER NOT NULL REFERENCES sources(id) ON DELETE CASCADE,
    path      TEXT NOT NULL,          -- relative to the source root
    size      INTEGER NOT NULL,
    mtime     INTEGER NOT NULL,       -- nanoseconds
    hash      BLOB NOT NULL,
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
    exact   INTEGER NOT NULL,
    token   TEXT NOT NULL,
    volume  TEXT
);
CREATE TABLE IF NOT EXISTS places (disk TEXT PRIMARY KEY, place TEXT NOT NULL);
";

/// Number of distinct disks holding each content. Empty files are ignored.
const COPIES: &str = "
    SELECT f.hash AS hash, MAX(f.size) AS size, COUNT(DISTINCT s.disk) AS disks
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
        Ok(Self { db })
    }

    /// Looks at a folder without registering it.
    pub fn probe(&self, root: &Path) -> Result<Probe> {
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
            if same_volume && (root.starts_with(&s.root) || s.root.starts_with(&root)) {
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
        if self.sources()?.iter().any(|s| s.name == name) {
            return Err(Problem::NameTaken(name.into()).into());
        }
        let probe = self.probe(root)?;
        let root_text = probe
            .root
            .to_str()
            .context("folder path is not valid Unicode")?;
        let joined = disk.is_none() && probe.known_disk.is_some();
        let disk = disk
            .map(String::from)
            .or(probe.known_disk)
            .unwrap_or_else(|| name.to_string());
        self.db.execute(
            "INSERT INTO sources (name, root, disk, volume, whole) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                name,
                root_text,
                disk,
                volume_of(&probe.root).serial,
                probe.whole
            ],
        )?;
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
        let mut q = self.db.prepare(
            "SELECT id, name, root, disk, last_scan, complete, volume, whole FROM sources ORDER BY name",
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

    pub fn overview(&self) -> Result<Overview> {
        let mut o = self.db.query_row(
            &format!(
                "SELECT COALESCE(SUM(disks = 1), 0), COALESCE(SUM(size * (disks = 1)), 0),
                        COALESCE(SUM(disks > 1), 0), COALESCE(SUM(size * (disks > 1)), 0)
                 FROM ({COPIES})"
            ),
            [],
            |r| {
                Ok(Overview {
                    single_copy: r.get::<_, i64>(0)? as u64,
                    single_copy_bytes: r.get::<_, i64>(1)? as u64,
                    safe: r.get::<_, i64>(2)? as u64,
                    safe_bytes: r.get::<_, i64>(3)? as u64,
                    unreadable: 0,
                })
            },
        )?;
        o.unreadable = self
            .db
            .query_row("SELECT COUNT(*) FROM issues", [], |r| r.get::<_, i64>(0))?
            as u64;
        Ok(o)
    }

    /// Files whose content is on a single disk, largest first.
    pub fn single_copies(&self, disk: Option<&str>) -> Result<Vec<FileEntry>> {
        let mut q = self.db.prepare(&format!(
            "SELECT s.name, f.path, f.size
             FROM files f JOIN sources s ON s.id = f.source_id
             JOIN ({COPIES}) c ON c.hash = f.hash
             WHERE c.disks = 1 AND (?1 IS NULL OR s.disk = ?1)
             ORDER BY f.size DESC, s.name, f.path"
        ))?;
        let rows = q.query_map([disk], |r| {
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
            only_here: self.single_copies(Some(disk))?,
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
