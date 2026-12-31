//! What would be lost if this computer broke today.

use crate::protect::kind_of;
use crate::{Catalog, FileEntry};
use anyhow::Result;

type Hash = [u8; 32];

#[derive(Debug, Default)]
pub struct Exposure {
    /// Files without a copy outside this computer, by kind: photo, video,
    /// music, document, other. Each content once, largest first.
    pub lost: Vec<(&'static str, Vec<FileEntry>)>,
    /// Different contents found on this computer.
    pub total: usize,
    /// Space taken by further copies on this computer.
    pub repeated_bytes: u64,
}

impl Catalog {
    /// Looks at the disks added with [`Catalog::add_personal`]. Files made by
    /// programs, empty files and damaged copies do not count.
    pub fn exposure(&self) -> Result<Exposure> {
        let mut q = self.db.prepare(
            "SELECT f.hash, s.name, f.path, f.size,
                    s.disk IN (SELECT disk FROM sources WHERE personal)
             FROM files f JOIN sources s ON s.id = f.source_id
             WHERE f.size > 0 AND (f.junk = 0 OR s.disk NOT IN (SELECT disk FROM sources WHERE personal))
               AND NOT EXISTS (SELECT 1 FROM damage d
                               WHERE d.source_id = f.source_id AND d.path = f.path)
             ORDER BY f.hash, s.name, f.path",
        )?;
        let mut rows = q.query([])?;
        let mut out = Exposure {
            lost: ["photo", "video", "music", "document", "other"]
                .map(|k| (k, Vec::new()))
                .into(),
            ..Default::default()
        };
        // First file here, number of files here, and whether one is elsewhere.
        let mut current: Option<(Hash, Option<FileEntry>, u64, bool)> = None;
        let mut finish = |c: Option<(Hash, Option<FileEntry>, u64, bool)>| {
            let Some((_, Some(file), here, elsewhere)) = c else {
                return;
            };
            out.total += 1;
            out.repeated_bytes += file.size * (here - 1);
            if !elsewhere {
                let kind = kind_of(&file.path);
                let list = out.lost.iter_mut().find(|(k, _)| *k == kind);
                list.expect("every kind is listed").1.push(file);
            }
        };
        while let Some(r) = rows.next()? {
            let hash: Hash = r.get(0)?;
            if current.as_ref().map(|c| c.0) != Some(hash) {
                finish(current.replace((hash, None, 0, false)));
            }
            let (_, first, here, elsewhere) = current.as_mut().expect("set above");
            if r.get(4)? {
                *here += 1;
                if first.is_none() {
                    *first = Some(FileEntry {
                        source: r.get(1)?,
                        path: r.get(2)?,
                        size: r.get::<_, i64>(3)? as u64,
                    });
                }
            } else {
                *elsewhere = true;
            }
        }
        finish(current);
        out.lost.retain(|(_, files)| !files.is_empty());
        for (_, files) in &mut out.lost {
            files.sort_by_key(|f| std::cmp::Reverse(f.size));
        }
        Ok(out)
    }
}
