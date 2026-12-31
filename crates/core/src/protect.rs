//! Rules such as "photos on at least two disks, in different places".

use crate::{Catalog, FileEntry};
use anyhow::{bail, Result};
use rusqlite::params;
use std::collections::{HashMap, HashSet};

pub const KINDS: [&str; 5] = ["all", "photo", "video", "music", "document"];

#[derive(Debug, Clone, PartialEq)]
pub struct Rule {
    pub id: i64,
    /// One of `KINDS`.
    pub kind: String,
    /// Disks that must hold each file.
    pub copies: usize,
    /// The disks must be kept in at least two places.
    pub apart: bool,
}

#[derive(Debug, Clone)]
pub struct Unprotected {
    /// One of the places the content is in.
    pub file: FileEntry,
    pub disks: usize,
    /// Enough disks, but not known to be in different places.
    pub together: bool,
}

#[derive(Debug)]
pub struct RuleStatus {
    pub rule: Rule,
    /// Distinct contents the rule covers.
    pub total: usize,
    pub unmet: Vec<Unprotected>,
}

impl Catalog {
    pub fn rules(&self) -> Result<Vec<Rule>> {
        let mut q = self
            .db
            .prepare("SELECT id, kind, copies, apart FROM rules ORDER BY id")?;
        let rows = q.query_map([], |r| {
            Ok(Rule {
                id: r.get(0)?,
                kind: r.get(1)?,
                copies: r.get::<_, i64>(2)? as usize,
                apart: r.get(3)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Adds a rule, replacing an earlier one for the same kind of file.
    pub fn set_rule(&self, kind: &str, copies: usize, apart: bool) -> Result<()> {
        if !KINDS.contains(&kind) || !(2..=9).contains(&copies) {
            bail!("invalid rule");
        }
        self.db.execute(
            "INSERT INTO rules (kind, copies, apart) VALUES (?1, ?2, ?3)
             ON CONFLICT (kind) DO UPDATE SET copies = ?2, apart = ?3",
            params![kind, copies as i64, apart],
        )?;
        Ok(())
    }

    pub fn remove_rule(&self, id: i64) -> Result<()> {
        self.db.execute("DELETE FROM rules WHERE id = ?1", [id])?;
        Ok(())
    }

    /// Where each disk is kept, for the disks that have been given a place.
    pub fn places(&self) -> Result<HashMap<String, String>> {
        let mut q = self.db.prepare("SELECT disk, place FROM places")?;
        let rows = q.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Records where a disk is kept. An empty place clears it.
    pub fn set_place(&self, disk: &str, place: &str) -> Result<()> {
        let place = place.trim();
        if place.is_empty() {
            self.db
                .execute("DELETE FROM places WHERE disk = ?1", [disk])?;
        } else {
            self.db.execute(
                "INSERT OR REPLACE INTO places (disk, place) VALUES (?1, ?2)",
                [disk, place],
            )?;
        }
        Ok(())
    }

    /// Checks every rule. Damaged files do not count as copies, and files made
    /// by programs need no protection.
    pub fn protection(&self) -> Result<Vec<RuleStatus>> {
        let mut status: Vec<RuleStatus> = self
            .rules()?
            .into_iter()
            .map(|rule| RuleStatus {
                rule,
                total: 0,
                unmet: Vec::new(),
            })
            .collect();
        if status.is_empty() {
            return Ok(status);
        }
        let places: HashMap<String, String> = self
            .places()?
            .into_iter()
            .map(|(disk, place)| (disk, place.to_lowercase()))
            .collect();

        let mut q = self.db.prepare(
            "SELECT f.hash, s.name, f.path, f.size, s.disk
             FROM files f JOIN sources s ON s.id = f.source_id
             WHERE f.size > 0 AND f.junk = 0 AND NOT EXISTS (
                 SELECT 1 FROM damage d WHERE d.source_id = f.source_id AND d.path = f.path)
             ORDER BY f.hash, s.name, f.path",
        )?;
        let mut rows = q.query([])?;
        let mut current: Option<Content> = None;
        while let Some(r) = rows.next()? {
            let hash: [u8; 32] = r.get(0)?;
            let path: String = r.get(2)?;
            let kind = kind_of(&path);
            if current.as_ref().map(|c| c.hash) != Some(hash) {
                let file = FileEntry {
                    source: r.get(1)?,
                    path,
                    size: r.get::<_, i64>(3)? as u64,
                };
                let next = Content {
                    hash,
                    file,
                    kinds: HashSet::new(),
                    disks: HashSet::new(),
                };
                if let Some(done) = current.replace(next) {
                    done.check(&mut status, &places);
                }
            }
            let c = current.as_mut().expect("set above");
            c.kinds.insert(kind);
            c.disks.insert(r.get(4)?);
        }
        if let Some(done) = current {
            done.check(&mut status, &places);
        }
        for s in &mut status {
            s.unmet.sort_by_key(|u| std::cmp::Reverse(u.file.size));
        }
        Ok(status)
    }
}

struct Content {
    hash: [u8; 32],
    file: FileEntry,
    kinds: HashSet<&'static str>,
    disks: HashSet<String>,
}

impl Content {
    fn check(self, status: &mut [RuleStatus], places: &HashMap<String, String>) {
        // A disk without a place proves nothing, so it is not counted.
        let known: HashSet<&String> = self.disks.iter().filter_map(|d| places.get(d)).collect();
        for s in status {
            if s.rule.kind != "all" && !self.kinds.contains(s.rule.kind.as_str()) {
                continue;
            }
            s.total += 1;
            let enough = self.disks.len() >= s.rule.copies;
            let apart = !s.rule.apart || known.len() >= 2;
            if !enough || !apart {
                s.unmet.push(Unprotected {
                    file: self.file.clone(),
                    disks: self.disks.len(),
                    together: enough,
                });
            }
        }
    }
}

pub(crate) fn kind_of(path: &str) -> &'static str {
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    let ext = name.rsplit_once('.').map_or("", |(_, e)| e).to_lowercase();
    match ext.as_str() {
        "jpg" | "jpeg" | "png" | "heic" | "heif" | "webp" | "gif" | "bmp" | "tif" | "tiff"
        | "avif" | "dng" | "cr2" | "cr3" | "nef" | "arw" | "orf" | "rw2" | "raf" | "psd" => "photo",
        "mp4" | "mov" | "mkv" | "avi" | "m4v" | "wmv" | "webm" | "3gp" | "mts" | "m2ts" | "mpg"
        | "mpeg" => "video",
        "mp3" | "flac" | "wav" | "m4a" | "aac" | "ogg" | "opus" | "wma" | "aiff" => "music",
        "pdf" | "doc" | "docx" | "xls" | "xlsx" | "ppt" | "pptx" | "odt" | "ods" | "odp"
        | "txt" | "md" | "rtf" | "csv" | "tex" | "epub" | "pages" | "numbers" | "key" | "udf" => {
            "document"
        }
        _ => "other",
    }
}
