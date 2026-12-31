//! The promise to users: lastcopy never changes, moves or deletes a file that
//! was there before. Runs every feature on random folders and compares.

use lastcopy_core::{BackupMode, Catalog, Problem, ScanOptions};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;
use tempfile::TempDir;

/// Small repeatable random generator, so a failing round can be run again.
struct Random(u64);

impl Random {
    fn below(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % n
    }
}

type Snapshot = BTreeMap<PathBuf, (Vec<u8>, SystemTime, bool)>;

fn snapshot(root: &Path) -> Snapshot {
    walkdir::WalkDir::new(root)
        .into_iter()
        .map(|e| e.unwrap())
        .filter(|e| e.file_type().is_file())
        .map(|e| {
            let m = e.metadata().unwrap();
            let state = (
                fs::read(e.path()).unwrap(),
                m.modified().unwrap(),
                m.permissions().readonly(),
            );
            (e.into_path(), state)
        })
        .collect()
}

/// Few names and few contents, so that repeats and name clashes are common.
fn fill(root: &Path, random: &mut Random) {
    const NAMES: [&str; 8] = [
        "a.txt",
        "A b.txt",
        "ğüşİ.jpg",
        "a (2).txt",
        "a.txt.lastcopy-part",
        "noext",
        ".hidden",
        "a.b.c",
    ];
    fs::create_dir_all(root).unwrap();
    for _ in 0..random.below(25) + 5 {
        let mut dir = root.to_path_buf();
        for _ in 0..random.below(3) {
            dir.push(["one", "two", "ek klasör"][random.below(3) as usize]);
        }
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join(NAMES[random.below(8) as usize]);
        if path.exists() {
            continue;
        }
        let content = format!("{}", random.below(12)).repeat(random.below(4) as usize * 700);
        fs::write(&path, content).unwrap();
        if random.below(6) == 0 {
            let mut p = fs::metadata(&path).unwrap().permissions();
            p.set_readonly(true);
            fs::set_permissions(&path, p).unwrap();
        }
    }
}

/// Changes a byte but keeps the date, like a failing disk.
fn damage(files: &Snapshot, random: &mut Random) {
    let i = random.below(files.len() as u64) as usize;
    let (path, (content, time, readonly)) = files.iter().nth(i).unwrap();
    if content.is_empty() || *readonly {
        return;
    }
    let mut bad = content.clone();
    bad[0] ^= 1;
    fs::write(path, bad).unwrap();
    let f = fs::File::options().write(true).open(path).unwrap();
    f.set_modified(*time).unwrap();
}

fn assert_untouched(before: &Snapshot, root: &Path, round: u64, step: &str) {
    let after = snapshot(root);
    for (path, state) in before {
        assert_eq!(
            after.get(path),
            Some(state),
            "round {round}, {step}: {} changed",
            path.display()
        );
    }
}

#[test]
fn nothing_that_existed_is_ever_touched() {
    for round in 1..=60u64 {
        let mut random = Random(round.wrapping_mul(0x9E37_79B9_7F4A_7C15));
        let dir = TempDir::new().unwrap();
        let (pc, usb) = (dir.path().join("pc"), dir.path().join("usb"));
        fill(&pc, &mut random);
        // The target already holds other files under the names a backup uses.
        fill(&usb, &mut random);
        fill(&usb.join("pc"), &mut random);
        let mut cat = Catalog::open(&dir.path().join("catalog.db")).unwrap();
        let full = ScanOptions {
            full: true,
            ..Default::default()
        };
        for (name, path) in [("pc", &pc), ("usb", &usb)] {
            cat.add_source(name, path, Some(name)).unwrap();
            cat.scan(name, &full, |_| true).unwrap();
        }
        damage(&snapshot(&pc), &mut random);
        damage(&snapshot(&usb), &mut random);
        let (pc_before, usb_before) = (snapshot(&pc), snapshot(&usb));

        for name in ["pc", "usb"] {
            cat.scan(name, &full, |_| true).unwrap();
        }
        cat.set_rule("all", 2, true).unwrap();
        cat.set_place("pc", "home").unwrap();
        cat.protection().unwrap();
        cat.groups("").unwrap();
        cat.compare(&["pc".into()], &["usb".into()]).unwrap();
        cat.can_wipe("pc").unwrap();
        assert_untouched(&pc_before, &pc, round, "reading");
        assert_untouched(&usb_before, &usb, round, "reading");

        for d in cat.damaged().unwrap() {
            // Fails when there is no good copy; that must not do harm either.
            let _ = cat.restore(&d.file.source, &d.file.path, "good", |_| true);
        }
        assert_untouched(&pc_before, &pc, round, "restore");
        assert_untouched(&usb_before, &usb, round, "restore");

        // Stop a backup at a random moment, then finish it.
        for mode in [
            BackupMode::OneOfEach,
            BackupMode::Exact,
            BackupMode::Missing,
        ] {
            let stop = random.below(20_000);
            let plan = cat.plan_backup(&["pc".into()], &usb, mode).unwrap();
            if let Err(e) = plan.run(|p| p.bytes_done < stop) {
                assert_eq!(e.downcast_ref(), Some(&Problem::Cancelled), "{e:#}");
            }
            assert_untouched(&usb_before, &usb, round, "stopped backup");
            let plan = cat.plan_backup(&["pc".into()], &usb, mode).unwrap();
            let done = plan.run(|_| true).unwrap();
            assert!(done.failed.is_empty(), "round {round}: {:?}", done.failed);
            assert_untouched(&pc_before, &pc, round, "backup");
            assert_untouched(&usb_before, &usb, round, "backup");
        }
        cat.remove_source("usb").unwrap();
        cat.remove_source("pc").unwrap();
        assert_untouched(&pc_before, &pc, round, "forget");
        assert_untouched(&usb_before, &usb, round, "forget");
        writable(&pc);
        writable(&usb);
    }
}

/// Windows cannot delete read-only files when the test cleans up.
#[allow(clippy::permissions_set_readonly_false)]
fn writable(root: &Path) {
    for path in snapshot(root).keys() {
        let mut p = fs::metadata(path).unwrap().permissions();
        p.set_readonly(false);
        fs::set_permissions(path, p).unwrap();
    }
}
