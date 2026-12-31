# lastcopy

**If your computer broke today, which files would you lose? Find out, and back them up with one button.**

[![CI](https://github.com/kutsibalci/lastcopy/actions/workflows/ci.yml/badge.svg)](https://github.com/kutsibalci/lastcopy/actions/workflows/ci.yml)
[![License: GPL v3](https://img.shields.io/badge/license-GPL--3.0-blue)](LICENSE)

[Türkçe](README.md)

lastcopy compares the files on your computer and external disks by content. It shows what has a backup and what does
not, and can back up the rest. **It never deletes, moves or changes your existing files.**

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/dark.png">
  <img src="docs/light.png" alt="The first page, in Turkish: files that would be lost with this computer, by kind">
</picture>

> [!NOTE]
> Version 0.11 is an early release. Try it on unimportant files first, and do not wipe a disk on lastcopy's word alone.

## How to use it

1. Press **Check**. It tells how many files on your computer have no copy on another disk.
2. Connect your external disk, press **Back up to my disk** and choose it. What is already there is skipped.

The first check reads every file and can take long on a large disk. You can stop it and continue later.

## Other tools

| | |
|---|---|
| **Scan this computer** | Scans the whole computer with one click, leaving out Windows and programs. |
| **Single copies** | Lists the files that are on one disk only, largest first. |
| **Can I wipe it?** | Tells whether everything scanned on a disk is also on another disk. |
| **Same files** | Shows every place a file is in, even under other names. |
| **Compare** | Finds what is missing or different in the backup of a disk. |
| **Back up** | Copies with folders intact: one of each file, or an exact copy. |
| **Continue** | Remembers a backup cut off by a pulled plug or power cut, and copies the rest. |
| **Protection rules** | "My photos on at least 2 disks, in different places", and what falls short. |
| **Health check** | Finds silently damaged files, shows where a good copy is and restores it next to them. |

It hides build output, caches and temporary files unless you ask for them. It also remembers disks that are not connected, counts partitions of one physical disk as one disk (Windows and Linux),
leaves online-only OneDrive files alone, and comes in English and Turkish with light and dark themes. No account, no
ads, no data collection.

## Install

Download `lastcopy-kurulum.exe` (the setup file) from
[Releases](https://github.com/kutsibalci/lastcopy/releases) and run it (64-bit Windows 10 and 11). It needs no administrator rights. Run it again to reinstall or remove
lastcopy. It is not signed yet, so Windows may warn about an unknown publisher.

To build from source, install [Rust](https://rustup.rs) and the
[packages Tauri needs](https://tauri.app/start/prerequisites/), then:

    cargo build --release -p lastcopy-app     # desktop app
    cargo install --path crates/cli           # command line tool

## Trust

Backups never overwrite a file in the target; another version is saved as `name (2).ext`. The content of every copy is
verified. The [no_harm.rs](crates/core/tests/no_harm.rs) test runs every feature on random folders and checks that
earlier files stay as they were. Details and known limits: [SECURITY.md](SECURITY.md)

## Good to know

- Results cover only the places you added. Before wiping a disk, add all of it and scan the other disks again.
- "Scan this computer" skips data kept by programs (AppData and folders starting with `.`). Add such a folder
  separately to include it.
- A quick scan does not read files whose size and date are unchanged. The health check does.
- Damage from before the first scan cannot be detected.
- A recompressed photo counts as a different file.
- Symlinks, empty files, recycle bins and system leftovers are not compared.
- Partitions of one disk are not recognised on macOS.

## Contributing

[Open an issue](https://github.com/kutsibalci/lastcopy/issues) for bugs and ideas. Run `cargo fmt` and `cargo test`
before sending code. Contributions are published under the project's license.

## License

Copyright © 2026 Hüseyin Kutsi Balcı

[GNU GPL v3](LICENSE) or later. You may use, study, change and share it. If you distribute a changed version, you must
publish its source under the same license and keep the copyright notice.
