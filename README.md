## Rgssd

A CLI tool to manipulate `rgssad` / `rgss2a` / `rgss3a` files.

### Usage
```
    rgssd       <commands>
    rgssd       <archive> [-o <folder>] [-p|--project] [-s|--suppress]

Commands:
    help
    version
    list        <archive>
    unpack      <archive> [<folder>] [<filter>] [-o <folder>] [-p|--project] [-s|--suppress]
    pack        <folder> <archive> [<version>] [-s|--suppress]
    repack      <folder> <archive> [<template>] [-s|--suppress]
```

### Options & Behavior
- **Default Unpack Folder**: Omitting `<folder>` (or dragging an archive onto `rgssd`) extracts directly into the archive's parent directory, matching the C tool's default behavior. Relative `<folder>` values resolve relative to the archive's directory.
- `-o, --output <folder>`: Specify the output directory when unpacking.
- `-p, --project`: Generate the matching RPG Maker project file (`Game.rxproj`, `Game.rvproj`, or `Game.rvproj2`) upon unpacking.
- `-s, --suppress`: Suppress per-file progress output during `unpack`, `pack`, or `repack`.
- **`repack` Behavior**:
  - `rgssd repack <folder> <archive>`: Acts as an alias of `pack` (matching the C tool's `--repack`), automatically detecting the archive version from the output extension (`.rgssad`, `.rgss2a`, `.rgss3a`).
  - `rgssd repack <folder> <archive> <template>`: Repacks using an existing archive's file order and encryption keys.
- **Pack Exclusions**: Automatically skips hidden dotfiles (`.git`, `.DS_Store`), existing `.rgssad`/`.rgss2a`/`.rgss3a` archives, and `Game.rxproj` / `Game.rvproj` / `Game.rvproj2` project files.

### Building
```bash
cargo build --release
```

### Examples
```bash
# Unpack directly into the archive's directory (or drag-and-drop onto rgssd)
rgssd Game.rgss3a
rgssd unpack Game.rgss3a -p

# Unpack into a specific folder (resolved relative to the archive's directory)
rgssd unpack Game.rgss3a extracted -p

# Unpack only audio files matching a regex filter
rgssd unpack Game.rgss3a extracted "^Audio\\\\BGM"

# Pack or repack a folder into an archive
rgssd pack ./extracted Game.rgss3a
rgssd repack ./extracted Game.rgss3a
```
