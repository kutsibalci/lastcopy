use lastcopy_core::{Catalog, Problem, ScanOptions, ScanSummary};
use std::fs;
use std::path::PathBuf;
use tempfile::TempDir;

struct World {
    dir: TempDir,
    cat: Catalog,
}

impl World {
    fn new() -> Self {
        let dir = TempDir::new().unwrap();
        let cat = Catalog::open(&dir.path().join("catalog.db")).unwrap();
        Self { dir, cat }
    }
    fn path(&self, p: &str) -> PathBuf {
        self.dir.path().join(p)
    }
    fn write(&self, p: &str, text: &str) {
        let p = self.path(p);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    }
    /// Test folders share one real disk, so each gets an explicit label.
    fn add(&mut self, name: &str) {
        fs::create_dir_all(self.path(name)).unwrap();
        self.cat
            .add_source(name, &self.path(name), Some(name))
            .unwrap();
        self.scan(name);
    }
    fn scan(&mut self, name: &str) -> ScanSummary {
        self.cat
            .scan(name, &ScanOptions::default(), |_| true)
            .unwrap()
    }
}

#[test]
fn finds_single_copies_by_content_not_name() {
    let mut w = World::new();
    w.write("laptop/a.jpg", "photo");
    w.write("laptop/thesis.doc", "thesis");
    w.write("usb/renamed/b.jpg", "photo");
    w.add("laptop");
    w.add("usb");

    let single = w.cat.single_copies(None).unwrap();
    assert_eq!(single.len(), 1);
    assert_eq!(single[0].path, "thesis.doc");
    let o = w.cat.overview().unwrap();
    assert_eq!((o.single_copy, o.safe), (1, 1));
    assert_eq!((o.single_copy_bytes, o.safe_bytes), (6, 5));

    assert!(w.cat.can_wipe("usb").unwrap().all_copied());
    assert!(!w.cat.can_wipe("laptop").unwrap().all_copied());
}

#[test]
fn copies_on_the_same_disk_do_not_count() {
    let mut w = World::new();
    w.write("one/a", "x");
    w.write("two/a", "x");
    w.cat.add_source("one", &w.path("one"), None).unwrap();
    let added = w.cat.add_source("two", &w.path("two"), None).unwrap();
    assert!(added.joined);
    assert_eq!(added.disk, "one");
    w.scan("one");
    w.scan("two");
    assert_eq!(w.cat.single_copies(None).unwrap().len(), 2);
    assert!(!w.cat.can_wipe("one").unwrap().all_copied());
}

#[test]
fn rescan_reuses_updates_and_removes() {
    let mut w = World::new();
    w.write("d/keep", "1");
    w.write("d/keep2", "2");
    w.write("d/edit", "3");
    w.write("d/gone", "4");
    w.add("d");
    fs::remove_file(w.path("d/gone")).unwrap();
    w.write("d/edit", "longer now");
    let s = w.scan("d");
    assert_eq!((s.reused, s.hashed, s.removed, s.issues), (2, 1, 1, 0));
}

#[test]
fn deleting_the_backup_puts_the_file_at_risk_again() {
    let mut w = World::new();
    w.write("a/x", "same");
    w.write("b/x", "same");
    w.write("b/y", "other");
    w.add("a");
    w.add("b");
    assert!(w.cat.can_wipe("a").unwrap().all_copied());
    fs::remove_file(w.path("b/x")).unwrap();
    w.scan("b");
    assert!(!w.cat.can_wipe("a").unwrap().all_copied());
}

#[test]
fn a_different_disk_at_the_same_path_is_refused() {
    let mut w = World::new();
    w.write("usb/a", "1");
    w.write("usb/b", "2");
    w.add("usb");
    fs::remove_dir_all(w.path("usb")).unwrap();
    w.write("usb/unrelated", "3");
    let opts = ScanOptions::default();
    assert!(w.cat.scan("usb", &opts, |_| true).is_err());
    assert_eq!(w.cat.single_copies(None).unwrap().len(), 2, "catalog kept");
    let opts = ScanOptions {
        accept_changes: true,
        ..opts
    };
    w.cat.scan("usb", &opts, |_| true).unwrap();
    assert_eq!(w.cat.single_copies(None).unwrap().len(), 1);
}

#[test]
fn an_unscanned_disk_is_never_wipeable() {
    let w = World::new();
    w.write("d/a", "1");
    w.cat.add_source("d", &w.path("d"), None).unwrap();
    assert!(!w.cat.can_wipe("d").unwrap().all_copied());
}

#[cfg(target_os = "linux")]
#[test]
fn unreadable_names_block_the_wipe_verdict() {
    use std::os::unix::ffi::OsStrExt;
    let mut w = World::new();
    w.write("a/x", "same");
    w.write("b/x", "same");
    let bad = std::ffi::OsStr::from_bytes(b"bad\xff");
    fs::write(w.path("a").join(bad), "same").unwrap();
    w.add("a");
    w.add("b");
    let r = w.cat.can_wipe("a").unwrap();
    assert!(r.only_here.is_empty());
    assert_eq!(r.issues.len(), 1);
    assert!(!r.all_copied());
}

#[test]
fn a_stopped_scan_continues_later() {
    let mut w = World::new();
    for i in 0..600 {
        w.write(&format!("d/{i}"), &format!("file {i}"));
    }
    w.cat.add_source("d", &w.path("d"), None).unwrap();
    let err = w
        .cat
        .scan("d", &ScanOptions::default(), |p| p.files_done < 300)
        .unwrap_err();
    assert_eq!(err.downcast_ref(), Some(&Problem::Cancelled));
    assert_eq!(w.cat.can_wipe("d").unwrap().unfinished, ["d"]);
    assert!(w.cat.issues(None).unwrap().is_empty());
    let s = w.scan("d");
    assert!(s.reused >= 256, "{s:?}");
    assert_eq!(s.reused + s.hashed, 600);
}

#[test]
fn system_leftovers_do_not_block_a_verdict() {
    let mut w = World::new();
    w.write("a/x", "same");
    w.write("a/$RECYCLE.BIN/deleted", "junk");
    w.write("a/photos/Thumbs.db", "junk2");
    w.write("a/photos/$recycle.bin/mine", "deep");
    w.write("b/x", "same");
    w.add("a");
    w.add("b");
    let r = w.cat.can_wipe("a").unwrap();
    assert_eq!(
        r.only_here.len(),
        1,
        "only the folder at the top is skipped"
    );
}

#[test]
fn overlapping_folders_are_refused() {
    let mut w = World::new();
    w.write("d/sub/x", "1");
    w.add("d");
    let err = w.cat.add_source("sub", &w.path("d/sub"), None).unwrap_err();
    assert_eq!(err.downcast_ref(), Some(&Problem::Overlaps("d".into())));
}

#[test]
fn opens_a_catalog_made_by_0_1() {
    let dir = TempDir::new().unwrap();
    let db = dir.path().join("old.db");
    rusqlite::Connection::open(&db)
        .unwrap()
        .execute_batch(
            "CREATE TABLE sources (id INTEGER PRIMARY KEY, name TEXT NOT NULL UNIQUE,
               root TEXT NOT NULL, disk TEXT NOT NULL, last_scan INTEGER,
               complete INTEGER NOT NULL DEFAULT 0);
             INSERT INTO sources (name, root, disk) VALUES ('d', '/x', 'd');",
        )
        .unwrap();
    assert_eq!(Catalog::open(&db).unwrap().sources().unwrap()[0].name, "d");
}

#[cfg(windows)]
#[test]
fn a_drive_root_is_recognised_as_whole() {
    let w = World::new();
    assert!(w.cat.probe(std::path::Path::new("C:\\")).unwrap().whole);
    assert!(!w.cat.probe(w.dir.path()).unwrap().whole);
}
