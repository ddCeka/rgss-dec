# rgssd

A fast, lightweight command-line tool written in **Rust** to inspect, unpack, pack, and repack RPG Maker encrypted archives (`.rgssad`, `.rgss2a`, and `.rgss3a`).

## Features

- **Full RGSS1 / RGSS2 / RGSS3 Support:** Handles archives from RPG Maker XP (`.rgssad`), VX (`.rgss2a`), and VX Ace (`.rgss3a`), writing compliant v1 headers for `.rgssad`/`.rgss2a` and v3 headers for `.rgss3a`.
- **Legacy Shift-JIS & Windows-1252 Decoding:** Automatically decodes non-UTF-8 Japanese (CP932) and Western European filenames into clean UTF-8 without garbled replacement characters.
- **C-Compatible Direct Mode & Subcommands:** Supports both explicit subcommands (`list`, `unpack`, `pack`, `repack`) and direct drag-and-drop archive extraction (`rgssd <archive>`).
- **Responsive Terminal Table:** Adapts column widths to your terminal size (automatically switching to a 3-column compact layout on narrow terminals `< 58` cols), uses `..` left-ellipsis truncation, and prints file count & human-readable byte totals.
- **Safe Extraction & Packing:** Blocks Zip-Slip path traversal (`..`, ASCII control characters, leading slashes, and Windows drive prefixes), validates entry bounds, and catches Windows case-insensitive filename collisions before packing.
- **Regex Filtering:** Extract only matching files using regular expressions (`-f` / `--filter`), matching against both raw archive bytes and decoded UTF-8 paths.
- **Smart Template Repacking:** Preserves original archive entry ordering and per-file encryption keys for existing assets, warns and skips deleted files, and automatically appends newly added files.
- **Header-Based Project File Generation:** Generates `Game.rxproj`, `Game.rvproj`, or `Game.rvproj2` during extraction (`-p` / `--project`) based on the parsed RGSS header version, even for renamed archives.
- **Smart Pack Exclusions:** Automatically skips dotfiles (`.git`, `.gitignore`, `.DS_Store`), existing RGSS archives, and RPG Maker project files during packing.
- **ANSI Color Output:** Highlights directories, filenames, offsets, sizes, and encryption keys in interactive terminals with separate `stdout`/`stderr` TTY detection (disabled when piped or when `NO_COLOR=1` is set).

## Installation

### Prerequisites

- **Rust 1.85.0 or newer** (required for Rust Edition 2024)

### Build from Source

```bash
git clone https://github.com/ddCeka/rgss-dec.git
cd rgss-dec
cargo build --release
```

The stripped release binary will be located at `target/release/rgssd` (`target\release\rgssd.exe` on Windows).

### Install Globally with Cargo

```bash
cargo install --path .
```

## Usage

```text
rgssd <command|archive> [options]
```

### Commands

| Command | Arguments & Flags | Description |
| :--- | :--- | :--- |
| `help` | `-h`, `--help` | Show usage information |
| `version` | `-v`, `--version` | Show the installed `rgssd` version |
| `list` | `<archive>` | Display a responsive table of archive entries (`Num`, `Offset`, `Name`, `Size`, `Key`) and total size summary |
| `unpack` | `<archive> [<folder>] [-o\|--output <dir>] [-f\|--filter <regex>] [-p\|--project] [-s\|--suppress] [-i\|--info]` | Extract files from an archive |
| `pack` | `<folder> <archive> [<version>] [-s\|--suppress]` | Pack a directory into a new RGSS archive (`version` defaults to `1`, `2`, or `3` based on file extension) |
| `repack` | `<folder> <archive> [<template>] [-s\|--suppress]` | Repack a directory using an existing `<template>` archive's entry table/keys (appending any new files), or pack directly if `<template>` is omitted |

### Direct / Drag-and-Drop Shortcuts

```bash
rgssd <archive> [-o <dir>] [-f <regex>] [-p|--project] [-s|--suppress] [-i|--info]
```

Dragging an `.rgssad`, `.rgss2a`, or `.rgss3a` file onto the `rgssd` executable—or passing an archive path directly—extracts its contents into the archive's parent directory. Use `--` to pass filenames starting with `-` (e.g., `rgssd -- -archive.rgss3a`).

### Flags

- `-o`, `--output <dir>` — Specify the extraction output directory (relative paths resolve relative to the archive's parent directory; defaults to the archive's parent directory).
- `-f`, `--filter <regex>` — Extract only entries matching the given regular expression (supports Unicode patterns on Shift-JIS / Windows-1252 archives).
- `-p`, `--project`, `--proj` — Generate the matching RPG Maker project file (`Game.rxproj`, `Game.rvproj`, or `Game.rvproj2`) in the output folder.
- `-s`, `--suppress` — Quiet mode: suppress banners, per-file progress lines (`Create`, `Overwrite`, `Pack`), and completion summaries.
- `-i`, `--info` — Print the formatted entry table instead of extracting.
- `--` — End of command-line options; treats all subsequent arguments as positional paths.

## Examples

### List archive contents

```bash
rgssd list Game.rgss3a
```

### Unpack an entire archive

```bash
# Extract directly into the archive's directory (drag-and-drop compatible)
rgssd Game.rgss3a

# Extract into a specific folder and generate Game.rvproj2
rgssd unpack Game.rgss3a ./extracted --project
```

### Unpack only specific files with a regex filter

```bash
# Extract only PNG graphics into ./extracted
rgssd unpack Game.rgss3a ./extracted -f "\.png\$"

# Extract only files inside the Data directory into the archive's default folder
rgssd unpack Game.rgssad -f "^Data\\"

# Filter Japanese filenames in a legacy Shift-JIS archive
rgssd unpack Legacy.rgssad -f "魔法"
```

### Pack a folder into an archive

```bash
# Version inferred automatically from extension (.rgssad -> v1, .rgss2a -> v2, .rgss3a -> v3)
rgssd pack ./GameFolder Game.rgss3a

# Explicitly specify RGSS version 1
rgssd pack ./GameFolder Game.rgssad 1
```

### Repack modified files

```bash
# Repack using Original.rgss3a as a template (preserves entry order/keys, warns on missing files, appends new files)
rgssd repack ./extracted Patched.rgss3a Original.rgss3a

# Direct repack without a template
rgssd repack ./extracted Patched.rgss3a
```

## Development & Testing

```bash
cargo fmt --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test
```

## License

This project is licensed under the [MIT License](LICENSE).
