#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use anyhow::Context;
use lastcopy_core::{
    display_path, BackupMode, Catalog, FileEntry, Issue, Problem, Progress, ScanOptions,
};
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_opener::OpenerExt;

/// Rows sent to the window; it says how many more there are.
const ROWS: usize = 500;

struct App {
    catalog: PathBuf,
    scanning: AtomicBool,
    stop: AtomicBool,
}

impl App {
    /// Each command opens its own connection, so a scan never blocks the rest.
    fn open(&self) -> anyhow::Result<Catalog> {
        Catalog::open(&self.catalog)
    }
}

/// `code` lets the window show the message in the user's language.
#[derive(Serialize)]
struct Failure {
    code: &'static str,
    name: String,
    text: String,
}

impl From<anyhow::Error> for Failure {
    fn from(e: anyhow::Error) -> Self {
        let text = format!("{e:#}");
        let (code, name) = match e.downcast_ref::<Problem>() {
            Some(Problem::NotAFolder(p)) => ("not_a_folder", display_path(p)),
            Some(Problem::Overlaps(n)) => ("overlaps", n.clone()),
            Some(Problem::NotConnected(n)) => ("not_connected", n.clone()),
            Some(Problem::WrongDisk(n)) => ("wrong_disk", n.clone()),
            Some(Problem::MostlyGone { .. }) => ("mostly_gone", String::new()),
            Some(Problem::BackupInside(p)) => ("backup_inside", p.clone()),
            Some(Problem::NotScanned(n)) => ("not_scanned", n.clone()),
            Some(Problem::Unplugged) => ("unplugged", String::new()),
            Some(Problem::NoSpace) => ("no_space", String::new()),
            Some(Problem::Cancelled) => ("cancelled", String::new()),
            _ => ("other", String::new()),
        };
        Failure { code, name, text }
    }
}

type Reply<T> = Result<T, Failure>;

#[derive(Serialize)]
struct SourceView {
    name: String,
    root: String,
    disk: String,
    place: Option<String>,
    last_scan: Option<i64>,
    complete: bool,
    personal: bool,
}

#[derive(Serialize)]
struct Home {
    rules: usize,
    damaged: usize,
    sources: Vec<SourceView>,
    single: u64,
    single_bytes: u64,
    safe: u64,
    safe_bytes: u64,
    unreadable: u64,
    hidden: u64,
}

#[derive(Serialize)]
struct Row {
    source: String,
    path: String,
    size: Option<u64>,
    reason: Option<String>,
}

#[derive(Serialize)]
struct Rows {
    total: usize,
    rows: Vec<Row>,
}

impl From<Vec<FileEntry>> for Rows {
    fn from(files: Vec<FileEntry>) -> Self {
        Rows {
            total: files.len(),
            rows: files
                .into_iter()
                .take(ROWS)
                .map(|f| Row {
                    source: f.source,
                    path: f.path,
                    size: Some(f.size),
                    reason: None,
                })
                .collect(),
        }
    }
}

impl From<Vec<Issue>> for Rows {
    fn from(issues: Vec<Issue>) -> Self {
        Rows {
            total: issues.len(),
            rows: issues
                .into_iter()
                .take(ROWS)
                .map(|i| Row {
                    source: i.source,
                    path: i.path,
                    size: None,
                    reason: Some(i.message),
                })
                .collect(),
        }
    }
}

#[derive(Serialize)]
struct Picked {
    path: String,
    known_disk: Option<String>,
    label: Option<String>,
    whole: bool,
}

#[derive(Serialize)]
struct Verdict {
    copied: bool,
    whole: bool,
    roots: Vec<String>,
    only_here: Rows,
    issues: Rows,
    unfinished: bool,
    oldest_evidence: Option<i64>,
}

#[derive(Serialize, Clone)]
struct Tick {
    source: String,
    listing: bool,
    files_done: usize,
    files_total: usize,
    bytes_done: u64,
    bytes_total: u64,
}

#[tauri::command(async)]
fn home(app: State<App>, all: bool) -> Reply<Home> {
    let cat = app.open()?;
    let o = cat.overview(all)?;
    let places = cat.places()?;
    let sources = cat
        .sources()?
        .into_iter()
        .map(|s| SourceView {
            root: display_path(&s.root),
            place: places.get(&s.disk).cloned(),
            name: s.name,
            disk: s.disk,
            last_scan: s.last_scan,
            complete: s.complete,
            personal: s.personal,
        })
        .collect();
    Ok(Home {
        sources,
        single: o.single_copy,
        single_bytes: o.single_copy_bytes,
        safe: o.safe,
        safe_bytes: o.safe_bytes,
        unreadable: o.unreadable,
        hidden: o.hidden,
        rules: cat.rules()?.len(),
        damaged: cat.damaged()?.len(),
    })
}

/// Opens the system folder picker. None means the user closed it.
#[tauri::command(async)]
fn pick(handle: AppHandle, app: State<App>) -> Reply<Option<Picked>> {
    let Some(folder) = handle.dialog().file().blocking_pick_folder() else {
        return Ok(None);
    };
    let folder = folder.into_path().map_err(anyhow::Error::from)?;
    let p = app.open()?.probe(&folder)?;
    Ok(Some(Picked {
        path: display_path(&p.root),
        known_disk: p.known_disk,
        label: p.label,
        whole: p.whole,
    }))
}

/// Registers a folder and returns the name it was given.
#[tauri::command(async)]
fn add(app: State<App>, path: String, disk: String) -> Reply<String> {
    let cat = app.open()?;
    let folder = Path::new(&path)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.clone());
    let base = format!("{disk} / {folder}");
    let taken: Vec<String> = cat.sources()?.into_iter().map(|s| s.name).collect();
    let name = (1..)
        .map(|n| {
            if n == 1 {
                base.clone()
            } else {
                format!("{base} ({n})")
            }
        })
        .find(|n| !taken.contains(n))
        .expect("unbounded range");
    cat.add_source(&name, Path::new(&path), Some(&disk))?;
    Ok(name)
}

/// Registers the drives of this computer and returns the sources to scan.
/// Drives of another physical disk get the drive letter in their name.
#[tauri::command(async)]
fn add_computer(app: State<App>, label: String) -> Reply<Vec<String>> {
    let cat = app.open()?;
    let mut names = Vec::new();
    for root in lastcopy_core::computer_roots() {
        let path = display_path(&root);
        let taken = cat.sources()?.iter().any(|s| s.disk == label);
        let disk = if taken {
            format!("{label} ({})", path.trim_end_matches(['\\', '/']))
        } else {
            label.clone()
        };
        let name = format!("{label} / {path}");
        match cat.add_personal(&name, &root, &disk) {
            Ok(_) => names.push(name),
            Err(e) => match e.downcast_ref::<Problem>() {
                // Already in the list, by itself or as part of something larger.
                Some(Problem::Overlaps(name) | Problem::NameTaken(name)) => {
                    names.push(name.clone())
                }
                // An empty card reader or a locked drive.
                Some(Problem::NotAFolder(_)) => {}
                _ => return Err(e.into()),
            },
        }
    }
    Ok(names)
}

/// Runs one long job at a time and reports its progress to the window.
fn job<T>(
    handle: &AppHandle,
    app: &App,
    name: &str,
    work: impl FnOnce(&(dyn Fn(Progress) -> bool + Sync)) -> anyhow::Result<T>,
) -> Reply<T> {
    if app.scanning.swap(true, SeqCst) {
        return Err(anyhow::anyhow!("another job is running").into());
    }
    app.stop.store(false, SeqCst);
    let last = Mutex::new(None::<Instant>);
    let result = work(&|p| {
        let mut last = last.lock().unwrap();
        if last.is_none_or(|t| t.elapsed() > Duration::from_millis(150)) {
            *last = Some(Instant::now());
            let tick = Tick {
                source: name.to_string(),
                listing: p.listing,
                files_done: p.files_done,
                files_total: p.files_total,
                bytes_done: p.bytes_done,
                bytes_total: p.bytes_total,
            };
            let _ = handle.emit("scan", tick);
        }
        !app.stop.load(SeqCst)
    });
    app.scanning.store(false, SeqCst);
    Ok(result?)
}

#[tauri::command(async)]
fn scan(handle: AppHandle, app: State<App>, name: String, accept: bool, full: bool) -> Reply<()> {
    let opts = ScanOptions {
        accept_changes: accept,
        full,
        ..Default::default()
    };
    job(&handle, &app, &name, |progress| {
        app.open()?.scan(&name, &opts, progress).map(|_| ())
    })
}

#[derive(Serialize)]
struct RuleView {
    id: i64,
    kind: String,
    copies: usize,
    apart: bool,
    total: usize,
    unmet_bytes: u64,
    unmet: Rows,
}

#[tauri::command(async)]
fn protection(app: State<App>) -> Reply<Vec<RuleView>> {
    let status = app.open()?.protection()?;
    Ok(status
        .into_iter()
        .map(|s| RuleView {
            id: s.rule.id,
            kind: s.rule.kind,
            copies: s.rule.copies,
            apart: s.rule.apart,
            total: s.total,
            unmet_bytes: s.unmet.iter().map(|u| u.file.size).sum(),
            unmet: Rows {
                total: s.unmet.len(),
                rows: s
                    .unmet
                    .into_iter()
                    .take(ROWS)
                    .map(|u| Row {
                        source: u.file.source,
                        path: u.file.path,
                        size: Some(u.file.size),
                        reason: Some(if u.together {
                            "same place".into()
                        } else {
                            format!("disks {}", u.disks)
                        }),
                    })
                    .collect(),
            },
        })
        .collect())
}

#[tauri::command(async)]
fn set_rule(app: State<App>, kind: String, copies: usize, apart: bool) -> Reply<()> {
    Ok(app.open()?.set_rule(&kind, copies, apart)?)
}

#[tauri::command(async)]
fn remove_rule(app: State<App>, id: i64) -> Reply<()> {
    Ok(app.open()?.remove_rule(id)?)
}

#[tauri::command(async)]
fn set_place(app: State<App>, disk: String, place: String) -> Reply<()> {
    Ok(app.open()?.set_place(&disk, &place)?)
}

#[derive(Serialize)]
struct DamagedView {
    source: String,
    path: String,
    size: u64,
    found: i64,
    healthy: Rows,
}

#[tauri::command(async)]
fn damaged(app: State<App>) -> Reply<Vec<DamagedView>> {
    let all = app.open()?.damaged()?;
    Ok(all
        .into_iter()
        .map(|d| DamagedView {
            source: d.file.source,
            path: d.file.path,
            size: d.file.size,
            found: d.found,
            healthy: d.healthy.into(),
        })
        .collect())
}

/// Puts a good copy next to a damaged file and returns its name.
#[tauri::command(async)]
fn restore(
    handle: AppHandle,
    app: State<App>,
    source: String,
    path: String,
    label: String,
) -> Reply<String> {
    let made = job(&handle, &app, "restore", |progress| {
        app.open()?.restore(&source, &path, &label, progress)
    })?;
    Ok(made
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default())
}

#[tauri::command(async)]
fn accept_change(app: State<App>, source: String, path: String) -> Reply<()> {
    Ok(app.open()?.accept_change(&source, &path)?)
}

#[derive(Serialize)]
struct Compared {
    complete: bool,
    unfinished: bool,
    matched: usize,
    matched_bytes: u64,
    missing: Rows,
    missing_bytes: u64,
    extra: Rows,
    issues: Rows,
    oldest_scan: Option<i64>,
}

/// Row reason for a file whose backup holds other content.
const OTHER_VERSION: &str = "other version in backup";

#[tauri::command(async)]
fn compare(app: State<App>, original: Vec<String>, backup: Vec<String>) -> Reply<Compared> {
    let c = app.open()?.compare(&original, &backup)?;
    Ok(Compared {
        complete: c.complete(),
        unfinished: !c.unfinished.is_empty(),
        matched: c.matched,
        matched_bytes: c.matched_bytes,
        missing_bytes: c.missing.iter().map(|m| m.file.size).sum(),
        missing: Rows {
            total: c.missing.len(),
            rows: c
                .missing
                .into_iter()
                .take(ROWS)
                .map(|m| Row {
                    source: m.file.source,
                    path: m.file.path,
                    size: Some(m.file.size),
                    reason: m.changed.then(|| OTHER_VERSION.to_string()),
                })
                .collect(),
        },
        extra: c.extra.into(),
        issues: c.issues.into(),
        oldest_scan: c.oldest_scan,
    })
}

#[derive(Serialize)]
struct GroupView {
    size: u64,
    disks: usize,
    places: Rows,
}

#[derive(Serialize)]
struct Groups {
    /// Contents made by programs, listed last when shown.
    hidden: usize,
    total: usize,
    /// Space taken by all copies but the first.
    repeated_bytes: u64,
    groups: Vec<GroupView>,
}

#[tauri::command(async)]
fn groups(app: State<App>, search: String, all: bool) -> Reply<Groups> {
    let show_junk = all || !search.trim().is_empty();
    let (junk, mut all): (Vec<_>, Vec<_>) = app
        .open()?
        .groups(&search)?
        .into_iter()
        .partition(|g| g.junk);
    let hidden = junk.len();
    if show_junk {
        all.extend(junk);
    }
    Ok(Groups {
        hidden,
        total: all.len(),
        repeated_bytes: all
            .iter()
            .map(|g| g.size * (g.places.len() as u64 - 1))
            .sum(),
        groups: all
            .into_iter()
            .take(300)
            .map(|g| GroupView {
                size: g.size,
                disks: g.disks,
                places: g.places.into(),
            })
            .collect(),
    })
}

#[derive(Serialize)]
struct Target {
    path: String,
    known_disk: Option<String>,
    label: Option<String>,
    whole: bool,
    /// Registered source that contains the folder or lies inside it.
    covered_by: Option<String>,
}

/// Lets the user choose where a backup goes.
#[tauri::command(async)]
fn pick_target(handle: AppHandle, app: State<App>) -> Reply<Option<Target>> {
    let Some(folder) = handle.dialog().file().blocking_pick_folder() else {
        return Ok(None);
    };
    let folder = folder.into_path().map_err(anyhow::Error::from)?;
    Ok(Some(target_view(&app.open()?, &folder)?))
}

fn target_view(cat: &Catalog, folder: &Path) -> Reply<Target> {
    let target = match cat.probe(folder) {
        Ok(p) => Target {
            path: display_path(&p.root),
            known_disk: p.known_disk,
            label: p.label,
            whole: p.whole,
            covered_by: None,
        },
        Err(e) => match e.downcast_ref::<Problem>() {
            // Only a source around the folder can check the backup afterwards.
            Some(Problem::Overlaps(name))
                if folder
                    .canonicalize()
                    .is_ok_and(|f| cat.source(name).is_ok_and(|s| f.starts_with(s.root))) =>
            {
                Target {
                    path: display_path(folder),
                    known_disk: None,
                    label: None,
                    whole: false,
                    covered_by: Some(name.clone()),
                }
            }
            _ => return Err(e.into()),
        },
    };
    Ok(target)
}

fn mode(name: &str) -> anyhow::Result<BackupMode> {
    MODES
        .into_iter()
        .find(|(n, _)| *n == name)
        .map(|(_, m)| m)
        .context("unknown kind of backup")
}

const MODES: [(&str, BackupMode); 3] = [
    ("one", BackupMode::OneOfEach),
    ("exact", BackupMode::Exact),
    ("missing", BackupMode::Missing),
];

/// What would be lost with this computer, for the first page.
#[derive(Serialize)]
struct Loss {
    kinds: Vec<KindLoss>,
    total: usize,
    repeated_bytes: u64,
}

#[derive(Serialize)]
struct KindLoss {
    kind: &'static str,
    bytes: u64,
    files: Rows,
}

#[tauri::command(async)]
fn loss(app: State<App>) -> Reply<Loss> {
    let e = app.open()?.exposure()?;
    Ok(Loss {
        total: e.total,
        repeated_bytes: e.repeated_bytes,
        kinds: e
            .lost
            .into_iter()
            .map(|(kind, files)| KindLoss {
                kind,
                bytes: files.iter().map(|f| f.size).sum(),
                files: files.into(),
            })
            .collect(),
    })
}

#[derive(Serialize)]
struct DriveView {
    path: String,
    label: Option<String>,
    free: Option<u64>,
}

#[tauri::command(async)]
fn drives() -> Vec<DriveView> {
    lastcopy_core::external_drives()
        .into_iter()
        .map(|d| DriveView {
            path: display_path(&d.path),
            label: d.label,
            free: d.free,
        })
        .collect()
}

/// A disk chosen from the list. When only a folder of it is known, the backup
/// goes there, so that what was found in it counts.
#[tauri::command(async)]
fn use_drive(app: State<App>, path: String) -> Reply<Target> {
    let cat = app.open()?;
    let folder = Path::new(&path);
    match cat.probe(folder) {
        Err(e) => match e.downcast_ref::<Problem>() {
            Some(Problem::Overlaps(name)) => {
                let root = cat.locate(name, false)?;
                let there = folder.canonicalize().map_err(anyhow::Error::from)?;
                target_view(
                    &cat,
                    if there.starts_with(&root) {
                        &there
                    } else {
                        &root
                    },
                )
            }
            _ => Err(e.into()),
        },
        Ok(_) => target_view(&cat, folder),
    }
}

#[derive(Serialize)]
struct PlanView {
    files: usize,
    bytes: u64,
    present: usize,
    repeats: usize,
    free: Option<u64>,
    same_disk: bool,
    issues: Rows,
}

#[tauri::command(async)]
fn plan(app: State<App>, sources: Vec<String>, target: String, mode: String) -> Reply<PlanView> {
    let p = app
        .open()?
        .plan_backup(&sources, Path::new(&target), self::mode(&mode)?)?;
    Ok(PlanView {
        files: p.files,
        bytes: p.bytes,
        present: p.present,
        repeats: p.repeats,
        free: p.free,
        same_disk: p.same_disk,
        issues: p.issues.into(),
    })
}

#[derive(Serialize)]
struct Copied {
    copied: usize,
    bytes: u64,
    failed: Rows,
}

#[tauri::command(async)]
fn backup(
    handle: AppHandle,
    app: State<App>,
    sources: Vec<String>,
    target: String,
    mode: String,
    disk: String,
) -> Reply<Copied> {
    job(&handle, &app, "backup", |progress| {
        let cat = app.open()?;
        let mode = self::mode(&mode)?;
        let plan = cat.plan_backup(&sources, Path::new(&target), mode)?;
        let job = cat.start_job(&sources, Path::new(&target), &disk, mode)?;
        let plan = plan.for_job(&job);
        let done = plan.run(progress)?;
        cat.end_job(job.id)?;
        Ok(Copied {
            copied: done.copied,
            bytes: done.bytes,
            failed: done.failed.into(),
        })
    })
}

#[tauri::command]
fn stop(app: State<App>) {
    app.stop.store(true, SeqCst);
}

#[tauri::command(async)]
fn single(app: State<App>, disk: Option<String>, all: bool) -> Reply<Rows> {
    Ok(app.open()?.single_copies(disk.as_deref(), all)?.into())
}

#[tauri::command(async)]
fn issues(app: State<App>, disk: Option<String>) -> Reply<Rows> {
    Ok(app.open()?.issues(disk.as_deref())?.into())
}

#[tauri::command(async)]
fn can_wipe(app: State<App>, disk: String) -> Reply<Verdict> {
    let r = app.open()?.can_wipe(&disk)?;
    Ok(Verdict {
        copied: r.all_copied(),
        whole: r.whole,
        roots: r.roots.iter().map(|p| display_path(p)).collect(),
        unfinished: !r.unfinished.is_empty(),
        oldest_evidence: r.oldest_evidence,
        only_here: r.only_here.into(),
        issues: r.issues.into(),
    })
}

#[tauri::command(async)]
fn forget(app: State<App>, name: String) -> Reply<()> {
    if app.scanning.load(SeqCst) {
        return Err(anyhow::anyhow!("a scan is running").into());
    }
    Ok(app.open()?.remove_source(&name)?)
}

/// Shows a catalogued file in the system file manager.
#[tauri::command(async)]
fn reveal(handle: AppHandle, app: State<App>, source: String, path: String) -> Reply<()> {
    let full = app.open()?.locate(&source, false)?.join(path);
    handle
        .opener()
        .reveal_item_in_dir(PathBuf::from(display_path(&full)))
        .map_err(anyhow::Error::from)?;
    Ok(())
}

#[derive(Serialize)]
struct PendingBackup {
    id: i64,
    sources: Vec<String>,
    disk: String,
    mode: &'static str,
    connected: bool,
}

#[derive(Serialize)]
struct PendingScan {
    name: String,
    connected: bool,
}

#[derive(Serialize)]
struct Pending {
    backups: Vec<PendingBackup>,
    scans: Vec<PendingScan>,
}

/// Unfinished work, and whether its disks are connected right now.
#[tauri::command(async)]
fn pending(app: State<App>) -> Reply<Pending> {
    let cat = app.open()?;
    let reachable = |name: &String| cat.locate(name, false).is_ok();
    let backups = cat
        .jobs()?
        .into_iter()
        .map(|j| PendingBackup {
            id: j.id,
            connected: j.locate().is_some() && j.sources.iter().all(reachable),
            mode: MODES
                .iter()
                .find(|(_, m)| *m == j.mode)
                .map_or("one", |(n, _)| n),
            sources: j.sources,
            disk: j.disk,
        })
        .collect();
    let scans = cat
        .sources()?
        .into_iter()
        .filter(|s| !s.complete)
        .map(|s| PendingScan {
            connected: reachable(&s.name),
            name: s.name,
        })
        .collect();
    Ok(Pending { backups, scans })
}

/// Current place of the target of an unfinished backup.
#[tauri::command(async)]
fn job_target(app: State<App>, id: i64) -> Reply<Target> {
    let cat = app.open()?;
    let job = cat.jobs()?.into_iter().find(|j| j.id == id);
    let folder = job
        .and_then(|j| j.locate())
        .ok_or_else(|| anyhow::Error::from(Problem::Unplugged))?;
    target_view(&cat, &folder)
}

#[tauri::command(async)]
fn drop_job(app: State<App>, id: i64) -> Reply<()> {
    Ok(app.open()?.end_job(id)?)
}

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            // Same place as the command line tool, so both share one catalog.
            let catalog = match std::env::var_os("LASTCOPY_CATALOG") {
                Some(p) => PathBuf::from(p),
                None => app.path().data_dir()?.join("lastcopy").join("catalog.db"),
            };
            app.manage(App {
                catalog,
                scanning: AtomicBool::new(false),
                stop: AtomicBool::new(false),
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            home,
            pick,
            add,
            add_computer,
            loss,
            drives,
            use_drive,
            scan,
            stop,
            single,
            issues,
            can_wipe,
            forget,
            reveal,
            compare,
            groups,
            protection,
            set_rule,
            remove_rule,
            set_place,
            damaged,
            accept_change,
            restore,
            pending,
            job_target,
            drop_job,
            pick_target,
            plan,
            backup
        ])
        .run(tauri::generate_context!())
        .expect("cannot start lastcopy");
}
