use crate::{Catalog, FileEntry, Issue};
use anyhow::Result;
use std::collections::{HashMap, HashSet};

type Hash = [u8; 32];

/// A file of the original that the backup lacks.
#[derive(Debug, Clone)]
pub struct Missing {
    pub file: FileEntry,
    /// The backup has a file at the same place, with other content.
    pub changed: bool,
}

#[derive(Debug)]
pub struct Comparison {
    pub missing: Vec<Missing>,
    pub extra: Vec<FileEntry>,
    /// Files of the original whose content is in the backup.
    pub matched: usize,
    pub matched_bytes: u64,
    pub issues: Vec<Issue>,
    pub unfinished: Vec<String>,
    pub oldest_scan: Option<i64>,
}

impl Comparison {
    pub fn complete(&self) -> bool {
        self.missing.is_empty() && self.issues.is_empty() && self.unfinished.is_empty()
    }
}

/// One content and every place it was found.
#[derive(Debug, Clone)]
pub struct Group {
    pub size: u64,
    pub disks: usize,
    pub places: Vec<FileEntry>,
    /// Every place is one that a program filled.
    pub junk: bool,
}

impl Catalog {
    /// Checks by content whether everything in `original` is also in `backup`.
    /// Both are lists of source names.
    pub fn compare(&self, original: &[String], backup: &[String]) -> Result<Comparison> {
        let ours = self.contents(original)?;
        let theirs = self.contents(backup)?;
        let our_hashes: HashSet<Hash> = ours.iter().map(|f| f.1).collect();
        let their_hashes: HashSet<Hash> = theirs.iter().map(|f| f.1).collect();
        let mut by_name: HashMap<&str, Vec<&str>> = HashMap::new();
        for (f, _) in &theirs {
            by_name.entry(file_name(&f.path)).or_default().push(&f.path);
        }

        let mut c = Comparison {
            missing: Vec::new(),
            extra: Vec::new(),
            matched: 0,
            matched_bytes: 0,
            issues: Vec::new(),
            unfinished: Vec::new(),
            oldest_scan: None,
        };
        for (file, hash) in ours {
            if their_hashes.contains(&hash) {
                c.matched += 1;
                c.matched_bytes += file.size;
            } else {
                let changed = by_name
                    .get(file_name(&file.path))
                    .is_some_and(|paths| paths.iter().any(|p| same_place(p, &file.path)));
                c.missing.push(Missing { file, changed });
            }
        }
        c.missing.sort_by_key(|m| std::cmp::Reverse(m.file.size));
        c.extra = theirs
            .into_iter()
            .filter(|(_, h)| !our_hashes.contains(h))
            .map(|(f, _)| f)
            .collect();
        c.extra.sort_by_key(|f| std::cmp::Reverse(f.size));

        for name in original.iter().chain(backup) {
            let s = self.source(name)?;
            if s.complete {
                c.oldest_scan = c.oldest_scan.into_iter().chain(s.last_scan).min();
            } else {
                c.unfinished.push(s.name);
            }
        }
        c.issues = self.issues(None)?;
        c.issues.retain(|i| original.contains(&i.source));
        Ok(c)
    }

    /// Contents found in more than one place, most wasted space first. With a
    /// search text, contents with a matching path, however many places.
    pub fn groups(&self, search: &str) -> Result<Vec<Group>> {
        let search = search.trim().to_lowercase();
        let mut q = self.db.prepare(
            "SELECT f.hash, s.name, f.path, f.size, s.disk, f.junk
             FROM files f JOIN sources s ON s.id = f.source_id
             WHERE f.size > 0 ORDER BY f.hash, s.name, f.path",
        )?;
        let mut rows = q.query([])?;
        let mut groups = Vec::new();
        let mut current: Option<(Hash, Group, HashSet<String>)> = None;
        let mut finish = |g: Option<(Hash, Group, HashSet<String>)>| {
            let Some((_, mut g, disks)) = g else { return };
            g.disks = disks.len();
            let wanted = if search.is_empty() {
                g.places.len() > 1
            } else {
                g.places
                    .iter()
                    .any(|p| p.path.to_lowercase().contains(&search))
            };
            if wanted {
                groups.push(g);
            }
        };
        while let Some(r) = rows.next()? {
            let hash: Hash = r.get(0)?;
            let file = FileEntry {
                source: r.get(1)?,
                path: r.get(2)?,
                size: r.get::<_, i64>(3)? as u64,
            };
            if current.as_ref().map(|c| c.0) != Some(hash) {
                let group = Group {
                    size: file.size,
                    disks: 0,
                    places: Vec::new(),
                    junk: true,
                };
                finish(current.replace((hash, group, HashSet::new())));
            }
            let (_, group, disks) = current.as_mut().expect("set above");
            group.places.push(file);
            group.junk &= r.get::<_, bool>(5)?;
            disks.insert(r.get(4)?);
        }
        finish(current);
        groups.sort_by_key(|g| std::cmp::Reverse(g.size * g.places.len() as u64));
        Ok(groups)
    }

    fn contents(&self, sources: &[String]) -> Result<Vec<(FileEntry, Hash)>> {
        let mut all = Vec::new();
        let mut q = self.db.prepare(
            "SELECT path, size, hash FROM files WHERE source_id = ?1 AND size > 0 ORDER BY path",
        )?;
        for name in sources {
            let id = self.source(name)?.id;
            let mut rows = q.query([id])?;
            while let Some(r) = rows.next()? {
                let file = FileEntry {
                    source: name.clone(),
                    path: r.get(0)?,
                    size: r.get::<_, i64>(1)? as u64,
                };
                all.push((file, r.get(2)?));
            }
        }
        Ok(all)
    }
}

fn file_name(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

/// Same path, allowing for one of the two being scanned from a folder higher.
fn same_place(a: &str, b: &str) -> bool {
    let (long, short) = if a.len() >= b.len() { (a, b) } else { (b, a) };
    long.strip_suffix(short)
        .is_some_and(|rest| rest.is_empty() || rest.ends_with(['/', '\\']))
}
