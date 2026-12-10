# rgssd

A fast, lightweight command-line tool written in **Rust (Edition 2024)** to inspect, unpack, pack, and repack RPG Maker encrypted archives (`.rgssad`, `.rgss2a`, and `.rgss3a`).

## Features

- **Full RGSS1 / RGSS2 / RGSS3 Support:** Handles archives from RPG Maker XP (`.rgssad`), VX (`.rgss2a`), and VX Ace (`.rgss3a`).
- **C-Compatible Direct Mode & Subcommands:** Supports both explicit subcommands (`list`, `unpack`, `pack`, `repack`) and direct drag-and-drop archive extraction (`rgssd <archive>`).
- **Safe Extraction:** Blocks Zip-Slip path traversal (`..`, leading slashes, and Windows drive prefixes) and validates archive entry bounds before reading or writing.
- **Regex Filtering:** Extract only matching files using regular expressions.
- **Template Repacking:** Preserve original archive entry ordering and per-file encryption keys when repacking modified assets, or pack a folder directly.
- **Project File Generation:** Optionally generate `Game.rxproj`, `Game.rvproj`, or `Game.rvproj2` during extraction (`-p` / `--project`).
- **Smart Pack Exclusions:** Automatically skips dotfiles (`.git`, `.gitignore`, `.DS_Store`), existing RGSS archives, and RPG Maker project files during packing.
- **ANSI Color Output:** Highlights directories, filenames, offsets, sizes, and encryption keys in interactive terminals (automatically disabled when piped or when `NO_COLOR=1` is set).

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
rgssd <command|archive>
```

### Commands

| Command | Arguments & Flags | Description |
| :--- | :--- | :--- |
| `help` | `-h`, `--help` | Show usage information |
| `version` | `-v`, `--version` | Show the installed `rgssd` version |
| `list` | `<archive>` | Display a formatted 5-column table of all entries (`Num`, `Offset`, `Name`, `Size Bytes`, `Key`) |
| `unpack` | `<archive> [<folder>] [<filter>] [-o\|--output <dir>] [-p\|--project] [-s\|--suppress] [-i\|--info]` | Extract files from an archive |
| `pack` | `<folder> <archive> [<version>] [-s\|--suppress]` | Pack a directory into a new RGSS archive (`version` defaults to `1`, `2`, or `3` based on file extension) |
| `repack` | `<folder> <archive> [<template>] [-s\|--suppress]` | Repack a directory using an existing `<template>` archive's entry table/keys, or pack directly if `<template>` is omitted |

### Direct / Drag-and-Drop Shortcuts

```bash
rgssd <archive> [-o <dir>] [-p|--project] [-s|--suppress] [-i|--info]
```

Dragging an `.rgssad`, `.rgss2a`, or `.rgss3a` file onto the `rgssd` executable—or passing an archive path directly—extracts its contents into the archive's parent directory.

### Flags

- `-o`, `--output <dir>` — Specify the extraction output directory (relative paths resolve relative to the archive's parent directory; defaults to the archive's parent directory).
- `-p`, `--project` — Generate the matching RPG Maker project file (`Game.rxproj`, `Game.rvproj`, or `Game.rvproj2`) in the output folder.
- `-s`, `--suppress` — Suppress per-file progress lines (`Create`, `Overwrite`, `Pack`) while keeping summary headers.
- `-i`, `--info` — Print the formatted entry table instead of extracting.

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
# Extract only PNG graphics
rgssd unpack Game.rgss3a ./extracted "\.png$"

# Extract only files inside the Data directory
rgssd unpack Game.rgssad ./extracted "^Data\\"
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
# Repack using Original.rgss3a as a template (preserves entry order and keys)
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
