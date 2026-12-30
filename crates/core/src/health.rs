//! Files whose content changed although their size and date did not: a sign of
//! a failing disk. Found by a full scan, which reads every file again.

use crate::{Catalog, FileEntry};
use anyhow::Result;

/// Issue message for damaged originals left out of a backup.
pub const DAMAGED: &str = "content changed by itself, may be damaged";

#[derive(Debug, Clone)]
pub struct Damaged {
    pub file: FileEntry,
    pub found: i64,
    /// Places that still have the earlier content.
    pub healthy: Vec<FileEntry>,
}

impl Catalog {
    pub fn damaged(&self) -> Result<Vec<Damaged>> {
        let mut q = self.db.prepare(
            "SELECT s.name, d.path, d.size, d.found, d.old_hash
             FROM damage d JOIN sources s ON s.id = d.source_id ORDER BY s.name, d.path",
        )?;
        let mut copies = self.db.prepare(
            "SELECT s.name, f.path, f.size FROM files f JOIN sources s ON s.id = f.source_id
             WHERE f.hash = ?1 ORDER BY s.name, f.path",
        )?;
        let mut rows = q.query([])?;
        let mut all = Vec::new();
        while let Some(r) = rows.next()? {
            let hash: [u8; 32] = r.get(4)?;
            let healthy = copies
                .query_map([hash], |c| {
                    Ok(FileEntry {
                        source: c.get(0)?,
                        path: c.get(1)?,
                        size: c.get::<_, i64>(2)? as u64,
                    })
                })?
                .collect::<rusqlite::Result<_>>()?;
            all.push(Damaged {
                file: FileEntry {
                    source: r.get(0)?,
                    path: r.get(1)?,
                    size: r.get::<_, i64>(2)? as u64,
                },
                found: r.get(3)?,
                healthy,
            });
        }
        Ok(all)
    }

    /// The user says the change was intended: treat the file as normal again.
    pub fn accept_change(&self, source: &str, path: &str) -> Result<()> {
        let id = self.source(source)?.id;
        self.db.execute(
            "DELETE FROM damage WHERE source_id = ?1 AND path = ?2",
            rusqlite::params![id, path],
        )?;
        Ok(())
    }
}
