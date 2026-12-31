//! Backups that were started but not finished: stopped, unplugged or cut off
//! by a crash. They are remembered so that the user can continue them.

use crate::volume::{relocate, volume_of};
use crate::{BackupMode, Catalog};
use anyhow::{Context, Result};
use rusqlite::params;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone)]
pub struct Job {
    pub id: i64,
    pub sources: Vec<String>,
    pub target: PathBuf,
    /// Name of the disk the backup goes to.
    pub disk: String,
    pub mode: BackupMode,
    /// Marks the temporary files of this backup as ours.
    pub token: String,
    volume: Option<String>,
}

impl Job {
    /// Where the target is now, or None while its disk is not connected.
    pub fn locate(&self) -> Option<PathBuf> {
        if self.target.is_dir()
            && (self.volume.is_none() || volume_of(&self.target).serial == self.volume)
        {
            return Some(self.target.clone());
        }
        relocate(&self.target, self.volume.as_deref()?)
    }
}

impl Catalog {
    /// Remembers a backup before it starts. Starting the same one again
    /// continues it.
    pub fn start_job(
        &self,
        sources: &[String],
        target: &Path,
        disk: &str,
        mode: BackupMode,
    ) -> Result<Job> {
        let target = target.canonicalize().context("cannot open the target")?;
        let volume = volume_of(&target).serial;
        let same = self.jobs()?.into_iter().find(|j| {
            j.sources == sources && j.mode == mode && j.locate().as_deref() == Some(&target)
        });
        if let Some(job) = same {
            return Ok(Job { target, ..job });
        }
        let now = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
        let seed = format!("{now} {} {}", std::process::id(), target.display());
        let token = blake3::hash(seed.as_bytes()).to_hex()[..16].to_string();
        let text = target
            .to_str()
            .context("folder path is not valid Unicode")?;
        self.db.execute(
            "INSERT INTO jobs (sources, target, disk, exact, token, volume)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                sources.join("\n"),
                text,
                disk,
                match mode {
                    BackupMode::OneOfEach => 0,
                    BackupMode::Exact => 1,
                    BackupMode::Missing => 2,
                },
                token,
                volume
            ],
        )?;
        Ok(Job {
            id: self.db.last_insert_rowid(),
            sources: sources.to_vec(),
            target,
            disk: disk.into(),
            mode,
            token,
            volume,
        })
    }

    /// Called when a backup is complete, or when the user drops it. Files that
    /// were already copied stay.
    pub fn end_job(&self, id: i64) -> Result<()> {
        self.db.execute("DELETE FROM jobs WHERE id = ?1", [id])?;
        Ok(())
    }

    /// Unfinished backups. Those of removed sources are left out.
    pub fn jobs(&self) -> Result<Vec<Job>> {
        let known: Vec<String> = self.sources()?.into_iter().map(|s| s.name).collect();
        let mut q = self.db.prepare(
            "SELECT id, sources, target, disk, exact, token, volume FROM jobs ORDER BY id",
        )?;
        let rows = q.query_map([], |r| {
            let mode: i64 = r.get(4)?;
            Ok(Job {
                id: r.get(0)?,
                sources: r
                    .get::<_, String>(1)?
                    .split('\n')
                    .map(String::from)
                    .collect(),
                target: PathBuf::from(r.get::<_, String>(2)?),
                disk: r.get(3)?,
                mode: match mode {
                    0 => BackupMode::OneOfEach,
                    1 => BackupMode::Exact,
                    _ => BackupMode::Missing,
                },
                token: r.get(5)?,
                volume: r.get(6)?,
            })
        })?;
        let mut jobs = rows.collect::<rusqlite::Result<Vec<_>>>()?;
        jobs.retain(|j| j.sources.iter().all(|s| known.contains(s)));
        Ok(jobs)
    }
}
