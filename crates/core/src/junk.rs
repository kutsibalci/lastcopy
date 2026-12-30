//! Tells files people care about from those that programs made and can make
//! again. Only used to hide things and to scan a whole computer: verdicts on
//! wiping a disk always count every file.

use std::collections::HashSet;
use std::path::Path;

/// Folders that only ever hold tool data.
const TOOL_FOLDERS: [&str; 28] = [
    "node_modules",
    ".git",
    ".svn",
    ".hg",
    "__pycache__",
    ".gradle",
    ".dart_tool",
    ".idea",
    ".vs",
    ".vscode",
    ".next",
    ".nuxt",
    ".expo",
    ".cache",
    ".venv",
    "venv",
    "site-packages",
    ".tox",
    ".mypy_cache",
    ".pytest_cache",
    "deriveddatacache",
    ".terraform",
    ".pub-cache",
    ".cxx",
    ".nuget",
    ".m2",
    "appdata",
    "steamapps",
];
/// Build output, but only next to a project file: anyone may name a folder so.
const OUTPUT_FOLDERS: [&str; 8] = [
    "build",
    "bin",
    "obj",
    "target",
    "dist",
    "out",
    "intermediate",
    "pods",
];
const PROJECT_FILES: [&str; 13] = [
    "pubspec.yaml",
    "package.json",
    "build.gradle",
    "build.gradle.kts",
    "settings.gradle",
    "settings.gradle.kts",
    "cargo.toml",
    "pom.xml",
    "cmakelists.txt",
    "pyproject.toml",
    "setup.py",
    "makefile",
    "podfile",
];
const PROJECT_ENDINGS: [&str; 5] = [".csproj", ".vcxproj", ".fsproj", ".sln", ".uproject"];
const LEFTOVER_ENDINGS: [&str; 11] = [
    ".tmp",
    ".temp",
    ".pyc",
    ".class",
    ".dex",
    ".o",
    ".obj",
    ".ilk",
    ".pdb",
    ".crdownload",
    ".lnk",
];

/// Windows, programs and games at the top of a drive.
const DRIVE_FOLDERS: [&str; 21] = [
    "windows",
    "windows.old",
    "program files",
    "program files (x86)",
    "programdata",
    "recovery",
    "perflogs",
    "$winreagent",
    "$windows.~bt",
    "$windows.~ws",
    "$sysreset",
    "$getcurrent",
    "config.msi",
    "msocache",
    "intel",
    "amd",
    "nvidia",
    "xboxgames",
    "riot games",
    "epic games",
    "onedrivetemp",
];

fn is_project_file(name: &str) -> bool {
    PROJECT_FILES.contains(&name) || PROJECT_ENDINGS.iter().any(|e| name.ends_with(e))
}

/// One answer per path. Paths are relative to one source and seen together,
/// because build folders are recognised by the project file beside them.
pub fn classify(paths: &[String]) -> Vec<bool> {
    let lower: Vec<String> = paths
        .iter()
        .map(|p| p.to_lowercase().replace('\\', "/"))
        .collect();
    let split = |p: &str| -> (usize, usize) {
        let start = p.rfind('/').map_or(0, |i| i + 1);
        (start.saturating_sub(1), start)
    };
    let projects: HashSet<&str> = lower
        .iter()
        .filter(|p| is_project_file(&p[split(p).1..]))
        .map(|p| &p[..split(p).0])
        .collect();
    lower
        .iter()
        .map(|p| {
            let name = &p[split(p).1..];
            if name.starts_with("~$") || LEFTOVER_ENDINGS.iter().any(|e| name.ends_with(e)) {
                return true;
            }
            let mut start = 0;
            while let Some(len) = p[start..].find('/') {
                let folder = &p[start..start + len];
                let parent = &p[..start.saturating_sub(1)];
                if TOOL_FOLDERS.contains(&folder)
                    || (OUTPUT_FOLDERS.contains(&folder) && projects.contains(parent))
                {
                    return true;
                }
                start += len + 1;
            }
            false
        })
        .collect()
}

/// Whether a scan of the whole computer passes over a folder.
pub fn skip_folder(path: &Path, depth: usize, drive: bool) -> bool {
    let Some(name) = path.file_name() else {
        return false;
    };
    let name = name.to_string_lossy().to_lowercase();
    if name.starts_with('.') || TOOL_FOLDERS.contains(&name.as_str()) {
        return true;
    }
    if drive && depth == 1 && DRIVE_FOLDERS.contains(&name.as_str()) {
        return true;
    }
    OUTPUT_FOLDERS.contains(&name.as_str())
        && path
            .parent()
            .and_then(|p| std::fs::read_dir(p).ok())
            .is_some_and(|dir| {
                dir.flatten()
                    .any(|e| is_project_file(&e.file_name().to_string_lossy().to_lowercase()))
            })
}

/// Parts of the user profile that Windows keeps open.
pub fn skip_file(name: &str) -> bool {
    name.to_lowercase().starts_with("ntuser.")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn build_folders_count_only_beside_a_project() {
        let paths: Vec<String> = [
            "app\\pubspec.yaml",
            "app\\build\\x\\icon.png",
            "app\\lib\\main.dart",
            "photos\\Build\\house.jpg",
            "build\\plan.pdf",
            "site/node_modules/a/readme.md",
            "Tez/~$tez.docx",
            "Tez/tez.docx",
            "a.TMP",
        ]
        .map(String::from)
        .to_vec();
        assert_eq!(
            classify(&paths),
            [false, true, false, false, false, true, true, false, true]
        );
    }

    #[test]
    fn whole_computer_scans_pass_over_programs() {
        assert!(skip_folder(Path::new("/x/Windows"), 1, true));
        assert!(!skip_folder(Path::new("/x/Windows"), 1, false));
        assert!(!skip_folder(Path::new("/x/docs/Windows"), 2, true));
        assert!(skip_folder(Path::new("/x/Users/a/AppData"), 3, true));
        assert!(skip_folder(Path::new("/x/Users/a/.gradle"), 3, true));
        assert!(!skip_folder(Path::new("/x/Users/a/Pictures"), 3, true));
    }
}
