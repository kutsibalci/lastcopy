use lastcopy_core::{BackupMode::*, Catalog, Problem, ScanOptions};
use std::fs;
use std::path::{Path, PathBuf};
use tempfile::TempDir;

struct World {
    dir: TempDir,
    cat: Catalog,
}

impl World {
    fn new() -> Self {
        let dir = TempDir::new().unwrap();
        let cat = Catalog::open(&dir.path().join("catalog.db")).unwrap();
        fs::create_dir(dir.path().join("target")).unwrap();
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
    fn read(&self, p: &str) -> String {
        fs::read_to_string(self.path(p)).unwrap()
    }
    fn add(&mut self, name: &str) {
        self.cat
            .add_source(name, &self.path(name), Some(name))
            .unwrap();
        self.scan(name);
    }
    fn scan(&mut self, name: &str) {
        self.cat
            .scan(name, &ScanOptions::default(), |_| true)
            .unwrap();
    }
    fn backup(&self, mode: lastcopy_core::BackupMode) -> (usize, usize, usize) {
        let plan = self
            .cat
            .plan_backup(&["pc".into()], &self.path("target"), mode)
            .unwrap();
        let done = plan.run(|_| true).unwrap();
        assert!(done.failed.is_empty(), "{:?}", done.failed);
        assert_eq!(done.copied, plan.files);
        (plan.files, plan.present, plan.repeats)
    }
}

fn files(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = walkdir::WalkDir::new(dir)
        .into_iter()
        .map(|e| e.unwrap())
        .filter(|e| e.file_type().is_file())
        .map(|e| {
            e.path()
                .strip_prefix(dir)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/")
        })
        .collect();
    v.sort();
    v
}

fn sample() -> World {
    let mut w = World::new();
    w.write("pc/photos/2024/a.jpg", "photo");
    w.write("pc/photos/copy of a.jpg", "photo");
    w.write("pc/work/report.txt", "report");
    w.write("pc/work/empty1", "");
    w.write("pc/work/empty2", "");
    fs::create_dir_all(w.path("pc/bare/inner")).unwrap();
    w.add("pc");
    w
}

#[test]
fn one_of_each_keeps_folders_and_lists_repeats() {
    let w = sample();
    assert_eq!(w.backup(OneOfEach), (4, 0, 1));
    assert_eq!(
        files(&w.path("target/pc")),
        [
            "lastcopy-duplicates.csv",
            "photos/2024/a.jpg",
            "work/empty1",
            "work/empty2",
            "work/report.txt"
        ]
    );
    let list = w.read("target/pc/lastcopy-duplicates.csv");
    assert!(
        list.contains("copy of a.jpg") && list.contains("2024"),
        "{list}"
    );
    assert_eq!(files(&w.path("pc")).len(), 5, "originals untouched");
    assert_eq!(w.backup(OneOfEach), (0, 4, 1), "second run copies nothing");
}

#[test]
fn exact_copies_everything_with_dates_and_empty_folders() {
    let w = sample();
    assert_eq!(w.backup(Exact), (5, 0, 0));
    assert_eq!(files(&w.path("target/pc")), files(&w.path("pc")));
    assert!(w.path("target/pc/bare/inner").is_dir());
    let time = |p: &str| fs::metadata(w.path(p)).unwrap().modified().unwrap();
    assert_eq!(
        time("pc/work/report.txt"),
        time("target/pc/work/report.txt")
    );
    assert_eq!(w.backup(Exact), (0, 5, 0));
}

#[test]
fn an_older_version_in_the_backup_is_kept() {
    for mode in [OneOfEach, Exact] {
        let mut w = sample();
        w.backup(mode);
        w.write("pc/work/report.txt", "report, second version");
        w.scan("pc");
        assert_eq!(w.backup(mode).0, 1);
        assert_eq!(w.read("target/pc/work/report.txt"), "report");
        assert_eq!(
            w.read("target/pc/work/report (2).txt"),
            "report, second version"
        );
        assert_eq!(w.backup(mode).0, 0, "and it is not copied again");
    }
}

#[test]
fn content_elsewhere_on_the_target_disk_is_not_copied_again() {
    let mut w = sample();
    w.write("target/old/renamed.txt", "report");
    w.cat
        .add_source("usb", &w.path("target"), Some("usb"))
        .unwrap();
    w.scan("usb");
    let (copied, _, repeats) = w.backup(OneOfEach);
    assert_eq!((copied, repeats), (3, 2));
    fs::remove_file(w.path("target/old/renamed.txt")).unwrap();
    assert_eq!(
        w.backup(OneOfEach).0,
        1,
        "the stale catalog entry is not trusted"
    );
}

#[test]
fn overlapping_targets_are_refused() {
    let w = sample();
    for target in ["pc", "pc/work", "."] {
        let err = w
            .cat
            .plan_backup(&["pc".into()], &w.path(target), Exact)
            .unwrap_err();
        assert!(
            matches!(err.downcast_ref(), Some(Problem::BackupInside(_))),
            "{target}"
        );
    }
}

#[test]
fn stopping_leaves_no_partial_file_and_changed_files_are_reported() {
    let w = sample();
    let plan = w
        .cat
        .plan_backup(&["pc".into()], &w.path("target"), Exact)
        .unwrap();
    let err = plan.run(|p| p.bytes_done < 6).unwrap_err();
    assert_eq!(err.downcast_ref(), Some(&Problem::Cancelled));
    assert!(files(&w.path("target"))
        .iter()
        .all(|f| !f.contains("lastcopy-part")));

    w.write("pc/work/report.txt", "edited after the scan");
    let plan = w
        .cat
        .plan_backup(&["pc".into()], &w.path("target"), Exact)
        .unwrap();
    let done = plan.run(|_| true).unwrap();
    assert_eq!(done.failed.len(), 1);
    assert!(!w.path("target/pc/work/report.txt").exists());
}

#[test]
fn compare_finds_missing_changed_and_extra() {
    let mut w = sample();
    w.write("target/pc/photos/moved.jpg", "photo");
    w.write("target/pc/work/report.txt", "old report");
    w.write("target/only-here", "x");
    w.write("pc/new", "new");
    w.scan("pc");
    w.add("target");
    let c = w.cat.compare(&["pc".into()], &["target".into()]).unwrap();
    let missing: Vec<_> = c
        .missing
        .iter()
        .map(|m| (m.file.path.replace('\\', "/"), m.changed))
        .collect();
    assert_eq!(
        missing,
        [("work/report.txt".into(), true), ("new".to_string(), false)]
    );
    assert_eq!(c.matched, 2);
    assert_eq!(c.extra.len(), 2);
    assert!(!c.complete());

    w.backup(OneOfEach);
    w.scan("target");
    assert!(w
        .cat
        .compare(&["pc".into()], &["target".into()])
        .unwrap()
        .complete());
}

#[test]
fn groups_show_every_place_of_a_file() {
    let w = sample();
    let g = w.cat.groups("").unwrap();
    assert_eq!(g.len(), 1);
    assert_eq!((g[0].places.len(), g[0].disks), (2, 1));
    assert_eq!(w.cat.groups("REPORT").unwrap()[0].places.len(), 1);
    assert!(w.cat.groups("nothing").unwrap().is_empty());
}

/// Changes a file but keeps its size and date, like a failing disk does.
fn rot(path: &Path) {
    let time = fs::metadata(path).unwrap().modified().unwrap();
    let mut data = fs::read(path).unwrap();
    data[0] ^= 1;
    fs::write(path, data).unwrap();
    let file = fs::File::options().write(true).open(path).unwrap();
    file.set_modified(time).unwrap();
}

#[test]
fn silent_damage_is_found_and_never_spread() {
    let full = ScanOptions {
        full: true,
        ..Default::default()
    };
    let mut w = sample();
    w.backup(Exact);
    w.cat
        .add_source("usb", &w.path("target"), Some("usb"))
        .unwrap();
    w.scan("usb");

    rot(&w.path("target/pc/work/report.txt"));
    w.scan("usb");
    assert!(
        w.cat.damaged().unwrap().is_empty(),
        "a quick scan does not read it"
    );
    w.cat.scan("usb", &full, |_| true).unwrap();
    let d = w.cat.damaged().unwrap();
    assert_eq!(d.len(), 1);
    assert_eq!(d[0].healthy.len(), 1);
    assert_eq!(d[0].healthy[0].source, "pc");
    w.cat.scan("usb", &full, |_| true).unwrap();
    assert_eq!(
        w.cat.damaged().unwrap().len(),
        1,
        "remembered by later scans"
    );

    // A new backup adds the good version next to the damaged one.
    for mode in [OneOfEach, Exact] {
        w.backup(mode);
        assert_eq!(w.read("target/pc/work/report (2).txt"), "report");
        assert_eq!(w.backup(mode).0, 0);
    }

    // A damaged original stays out of the backup.
    rot(&w.path("pc/photos/2024/a.jpg"));
    w.cat.scan("pc", &full, |_| true).unwrap();
    let plan = w
        .cat
        .plan_backup(&["pc".into()], &w.path("target"), Exact)
        .unwrap();
    assert_eq!((plan.files, plan.issues.len()), (0, 1));

    // Restoring the file clears the warning; so does saving a new version.
    fs::copy(
        w.path("pc/photos/copy of a.jpg"),
        w.path("pc/photos/2024/a.jpg"),
    )
    .unwrap();
    w.scan("pc");
    w.write("target/pc/work/report.txt", "saved again");
    w.scan("usb");
    assert!(w.cat.damaged().unwrap().is_empty());
}

#[test]
fn rules_count_disks_and_places() {
    let mut w = sample();
    w.write("target/x.jpg", "photo");
    w.add("target");
    w.cat.set_rule("photo", 2, false).unwrap();
    w.cat.set_rule("document", 2, false).unwrap();
    let p = w.cat.protection().unwrap();
    assert_eq!((p[0].total, p[0].unmet.len()), (1, 0));
    assert_eq!((p[1].total, p[1].unmet.len()), (1, 1));
    assert_eq!(p[1].unmet[0].disks, 1);

    w.cat.set_rule("photo", 2, true).unwrap();
    let unmet = |w: &World| w.cat.protection().unwrap()[0].unmet.clone();
    assert!(unmet(&w)[0].together, "places are unknown");
    w.cat.set_place("pc", "Ev").unwrap();
    w.cat.set_place("target", "ev ").unwrap();
    assert_eq!(unmet(&w).len(), 1, "same place, written differently");
    w.cat.set_place("target", "Ofis").unwrap();
    assert!(unmet(&w).is_empty());
    w.cat.set_rule("photo", 3, true).unwrap();
    assert!(!unmet(&w)[0].together);
    assert_eq!(w.cat.rules().unwrap().len(), 2, "one rule per kind");
}

#[test]
fn restore_puts_a_good_copy_next_to_the_damaged_file() {
    let full = ScanOptions {
        full: true,
        ..Default::default()
    };
    let mut w = sample();
    w.backup(Exact);
    w.cat
        .add_source("usb", &w.path("target"), Some("usb"))
        .unwrap();
    w.scan("usb");
    let damaged = w.path("pc/work/report.txt");
    rot(&damaged);
    w.cat.scan("pc", &full, |_| true).unwrap();
    let bad = fs::read(&damaged).unwrap();
    let path = w.cat.damaged().unwrap()[0].file.path.clone();

    let made = w.cat.restore("pc", &path, "good", |_| true).unwrap();
    assert_eq!(made.file_name().unwrap(), "report (good).txt");
    assert_eq!(fs::read_to_string(&made).unwrap(), "report");
    assert_eq!(
        fs::read(&damaged).unwrap(),
        bad,
        "the damaged file is untouched"
    );
    assert_eq!(w.cat.restore("pc", &path, "good", |_| true).unwrap(), made);
    assert_eq!(files(&w.path("pc/work")).len(), 4, "not made twice");

    // An unrelated file with that name is kept.
    fs::write(&made, "mine").unwrap();
    let other = w.cat.restore("pc", &path, "good", |_| true).unwrap();
    assert_eq!(other.file_name().unwrap(), "report (good) (2).txt");
    assert_eq!(fs::read_to_string(&made).unwrap(), "mine");

    // If the other copy went bad as well, nothing is written.
    fs::remove_file(&other).unwrap();
    rot(&w.path("target/pc/work/report.txt"));
    assert!(w.cat.restore("pc", &path, "good", |_| true).is_err());
    assert!(!other.exists());

    // Putting the good file in place of the damaged one clears the warning.
    // The restored copy has the same size and date, which a quick scan trusts.
    fs::write(&made, "report").unwrap();
    let time = fs::metadata(&damaged).unwrap().modified().unwrap();
    let file = fs::File::options().write(true).open(&made).unwrap();
    file.set_modified(time).unwrap();
    drop(file);
    fs::rename(&made, &damaged).unwrap();
    w.scan("pc");
    assert!(w.cat.damaged().unwrap().is_empty());
}

#[test]
fn an_unfinished_backup_is_remembered_and_continued() {
    let w = sample();
    let (from, target) = (["pc".to_string()], w.path("target"));
    let job = w.cat.start_job(&from, &target, "Red USB", Exact).unwrap();
    let plan = w
        .cat
        .plan_backup(&from, &target, Exact)
        .unwrap()
        .for_job(&job);
    plan.run(|p| p.files_done < 2).unwrap_err();
    // What a crash leaves behind: our own temporary file, and someone else's.
    let ours = format!("target/pc/work/report.txt.lastcopy-part-{}", job.token);
    w.write(&ours, "half");
    w.write("target/pc/work/report.txt.lastcopy-part", "not ours");

    let jobs = w.cat.jobs().unwrap();
    assert_eq!(jobs.len(), 1);
    assert_eq!((jobs[0].disk.as_str(), jobs[0].mode), ("Red USB", Exact));
    assert_eq!(jobs[0].locate(), Some(target.canonicalize().unwrap()));
    let again = w.cat.start_job(&from, &target, "Red USB", Exact).unwrap();
    assert_eq!((again.id, &again.token), (job.id, &job.token));

    let plan = w
        .cat
        .plan_backup(&from, &target, Exact)
        .unwrap()
        .for_job(&again);
    assert!(
        plan.present >= 1 && plan.files < 5,
        "finished files are kept"
    );
    assert!(plan.run(|_| true).unwrap().failed.is_empty());
    w.cat.end_job(again.id).unwrap();
    assert!(w.cat.jobs().unwrap().is_empty());
    assert!(!w.path(&ours).exists());
    assert_eq!(
        w.read("target/pc/work/report.txt.lastcopy-part"),
        "not ours"
    );
    assert_eq!(w.read("target/pc/work/report.txt"), "report");
}

#[test]
fn unplugging_stops_the_backup_instead_of_failing_every_file() {
    let w = sample();
    let (from, target) = (["pc".to_string()], w.path("target"));
    let job = w.cat.start_job(&from, &target, "usb", Exact).unwrap();
    let plan = w
        .cat
        .plan_backup(&from, &target, Exact)
        .unwrap()
        .for_job(&job);
    let pulled = std::cell::Cell::new(false);
    let err = plan
        .run(|p| {
            if p.files_done == 1 && !pulled.replace(true) {
                fs::rename(w.path("pc"), w.path("away")).unwrap();
            }
            true
        })
        .unwrap_err();
    assert_eq!(err.downcast_ref(), Some(&Problem::Unplugged));
    assert_eq!(w.cat.jobs().unwrap().len(), 1);
    fs::rename(w.path("away"), w.path("pc")).unwrap();
    let plan = w
        .cat
        .plan_backup(&from, &target, Exact)
        .unwrap()
        .for_job(&job);
    assert!(plan.run(|_| true).unwrap().failed.is_empty());

    fs::rename(&target, w.path("unplugged")).unwrap();
    assert_eq!(w.cat.jobs().unwrap()[0].locate(), None);
}

#[test]
fn only_what_no_other_disk_holds_is_saved() {
    let mut w = World::new();
    w.write("pc/a/photo.jpg", "photo");
    w.write("pc/b/photo again.jpg", "photo");
    w.write("pc/b/film.mp4", "a film");
    w.write("pc/thesis.docx", "thesis");
    w.write("pc/x.tmp", "leftover");
    w.write("other/film.mp4", "a film");
    w.write("usb/old/thesis.docx", "thesis");
    let root = w.path("pc");
    w.cat.add_personal("pc", &root, "pc").unwrap();
    w.cat
        .add_source("other", &w.path("other"), Some("other"))
        .unwrap();
    w.cat
        .add_source("usb", &w.path("usb"), Some("usb"))
        .unwrap();
    w.cat.scan("pc", &ScanOptions::default(), |_| true).unwrap();
    let e = w.cat.exposure().unwrap();
    assert_eq!(e.total, 3);
    assert_eq!(e.repeated_bytes, 5);
    assert_eq!(
        e.lost
            .iter()
            .map(|(k, f)| (*k, f.len()))
            .collect::<Vec<_>>(),
        [("photo", 1), ("video", 1), ("document", 1)]
    );
    for s in ["other", "usb"] {
        w.cat.scan(s, &ScanOptions::default(), |_| true).unwrap();
    }
    let e = w.cat.exposure().unwrap();
    assert_eq!(e.lost.len(), 1);

    let names = ["pc".to_string()];
    let plan = w.cat.plan_backup(&names, &w.path("usb"), Missing).unwrap();
    assert_eq!(plan.files, 1, "the film and the thesis have a copy");
    let job = w
        .cat
        .start_job(&names, &w.path("usb"), "usb", Missing)
        .unwrap();
    assert_eq!(w.cat.jobs().unwrap()[0].mode, Missing);
    plan.for_job(&job).run(|_| true).unwrap();
    assert_eq!(files(&w.path("usb")).len(), 2, "no list of repeats");
    w.cat
        .scan("usb", &ScanOptions::default(), |_| true)
        .unwrap();
    assert!(w.cat.exposure().unwrap().lost.is_empty());
    let again = w.cat.plan_backup(&names, &w.path("usb"), Missing).unwrap();
    assert_eq!(again.files, 0);
}
