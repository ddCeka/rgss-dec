use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::{self, BufReader, BufWriter};
use std::path::{Path, PathBuf};
use std::process;

use bstr::{BStr, ByteSlice};
use regex::bytes::Regex;
use rgssd::{is_ignored_pack_file, is_safe_rel_path, RGSSArchive, RGSSArchiveEntry, TermColors};
use walkdir::WalkDir;

const VERSION: &str = env!("CARGO_PKG_VERSION");

fn print_usage(colors: &TermColors) {
    println!(
        "{}Cli tool to manipulate rgssad/rgss2a/rgss3a archives{}\n",
        colors.bold, colors.reset
    );
    println!(
        "    {}rgssd{} {}<command|archive>{}\n",
        colors.file, colors.reset, colors.accent, colors.reset
    );
    println!("{}Commands:{}", colors.bold, colors.reset);
    println!("    {}help{}", colors.ok, colors.reset);
    println!("    {}version{}", colors.ok, colors.reset);
    println!(
        "    {}list{}      {}<archive>{}",
        colors.ok, colors.reset, colors.accent, colors.reset
    );
    println!(
        "    {}unpack{}    {}<archive> [<folder>] [<filter>] [-o|--output <dir>] [-p|--project] [-s|--suppress]{}",
        colors.ok, colors.reset, colors.accent, colors.reset
    );
    println!(
        "    {}pack{}      {}<folder> <archive> [<version>] [-s|--suppress]{}",
        colors.ok, colors.reset, colors.accent, colors.reset
    );
    println!(
        "    {}repack{}    {}<folder> <archive> [<template>] [-s|--suppress]{}\n",
        colors.ok, colors.reset, colors.accent, colors.reset
    );
    println!(
        "{}Direct / C-Compatible Shortcuts:{}",
        colors.bold, colors.reset
    );
    println!(
        "    {}rgssd{} {}<archive> [-o <dir>] [-p] [-s] [-i|--info]{}",
        colors.file, colors.reset, colors.accent, colors.reset
    );
}

fn ensure_file(path: impl AsRef<Path>) -> io::Result<File> {
    let path = path.as_ref();
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    File::create(path)
}

/// Ported from C `str_right`: keeps at most the rightmost `max_chars` characters.
fn str_right(src: &str, max_chars: usize) -> &str {
    let char_count = src.chars().count();
    if char_count <= max_chars {
        src
    } else {
        let skip = char_count - max_chars;
        let start_byte = src
            .char_indices()
            .nth(skip)
            .map(|(idx, _)| idx)
            .unwrap_or(0);
        &src[start_byte..]
    }
}

/// Ported from C `dump_info`: renders the formatted 5-column archive entry table.
fn dump_info(archive: &RGSSArchive, colors: &TermColors) {
    println!(
        "{}{:<6}{}|{}{:<8}{}|{}{:<42}{}|{}{:<10}{}|{}{:<8}{}",
        colors.bold,
        "Num",
        colors.muted,
        colors.bold,
        "Offset",
        colors.muted,
        colors.bold,
        "Name",
        colors.muted,
        colors.bold,
        "Size Bytes",
        colors.muted,
        colors.bold,
        "Key",
        colors.reset
    );
    println!(
        "{}------|--------|------------------------------------------|----------|--------{}",
        colors.muted, colors.reset
    );

    for (i, entry) in archive.entries.iter().enumerate() {
        let display = entry.name.to_str_lossy();
        let clip_name = str_right(&display, 42);
        let name_highlight = colors.format_highlighted_name(BStr::new(clip_name), 42);

        println!(
            "{}{:>6}{}|{}{:08X}{}|{}{}|{}{:<10}{}|{}{:08X}{}",
            colors.muted,
            i,
            colors.muted,
            colors.accent,
            entry.offset,
            colors.muted,
            name_highlight,
            colors.muted,
            colors.warn,
            entry.size,
            colors.muted,
            colors.ok,
            entry.magic,
            colors.reset
        );
    }

    println!(
        "{}------|--------|------------------------------------------|----------|--------{}",
        colors.muted, colors.reset
    );
}

/// Ported from C `build_output_dir`:
/// - Absolute paths are used as-is.
/// - `None`, `""`, or `"."` resolves to the archive's parent directory (or `"."` if none).
/// - Relative paths are joined to the archive's parent directory.
fn build_output_dir(archive_path: &Path, output_arg: Option<&str>) -> PathBuf {
    if let Some(out) = output_arg {
        let out_path = Path::new(out);
        if out.starts_with('/')
            || out.starts_with('\\')
            || (out.len() > 1 && out.as_bytes()[1] == b':')
            || out_path.is_absolute()
        {
            return out_path.to_path_buf();
        }
    }

    let base_dir = match archive_path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p.to_path_buf(),
        _ => PathBuf::from("."),
    };

    match output_arg {
        None | Some("") | Some(".") => base_dir,
        Some(rel) => base_dir.join(rel),
    }
}

fn create_project_file(archive_path: &Path, out_dir: &Path, colors: &TermColors) -> io::Result<()> {
    let ext = archive_path
        .extension()
        .and_then(OsStr::to_str)
        .map(|s| s.to_ascii_lowercase());

    let (proj_name, proj_content) = match ext.as_deref() {
        Some("rgssad") => ("Game.rxproj", "RPGXP 1.02"),
        Some("rgss2a") => ("Game.rvproj", "RPGVX 1.02"),
        Some("rgss3a") => ("Game.rvproj2", "RPGVXAce 1.00"),
        _ => {
            eprintln!(
                "{}Couldn't determine RPG Maker version for project file{}",
                colors.warn, colors.reset
            );
            return Ok(());
        }
    };

    fs::write(out_dir.join(proj_name), proj_content)
}

fn archive_entry_to_disk_path(base_dir: &Path, entry_name: &[u8]) -> io::Result<PathBuf> {
    if !is_safe_rel_path(entry_name) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!(
                "Unsafe path traversal detected in entry: {}",
                entry_name.as_bstr()
            ),
        ));
    }

    let rel = entry_name.to_str_lossy().replace('\\', "/");
    Ok(base_dir.join(rel))
}

#[derive(Default)]
struct ParsedFlags<'a> {
    positional: Vec<&'a str>,
    output_dir: Option<&'a str>,
    make_project: bool,
    suppress: bool,
    info_dump: bool,
}

fn parse_flags<'a>(raw_args: &'a [String], start_idx: usize) -> io::Result<ParsedFlags<'a>> {
    let mut parsed = ParsedFlags::default();
    let mut i = start_idx;

    while i < raw_args.len() {
        match raw_args[i].as_str() {
            "-s" | "--suppress" => parsed.suppress = true,
            "-p" | "--project" => parsed.make_project = true,
            "-i" | "--info" => parsed.info_dump = true,
            "-o" | "--output" => {
                i += 1;
                let dir = raw_args.get(i).ok_or_else(|| {
                    io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "Missing directory after -o/--output",
                    )
                })?;
                parsed.output_dir = Some(dir.as_str());
            }
            flag if flag.starts_with('-') => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("Unknown option: {flag}"),
                ));
            }
            val => parsed.positional.push(val),
        }
        i += 1;
    }

    Ok(parsed)
}

fn perform_unpack(
    archive_path: &Path,
    out_dir: &Path,
    filter: Option<&Regex>,
    make_project: bool,
    suppress: bool,
    colors: &TermColors,
) -> io::Result<()> {
    let mut archive = RGSSArchive::default();
    let mut file = BufReader::new(File::open(archive_path)?);
    archive.read_header(&mut file)?;
    archive.read_entries(&mut file)?;

    let matching: Vec<&RGSSArchiveEntry> = archive
        .entries
        .iter()
        .filter(|e| filter.is_none_or(|re| re.is_match(&e.name)))
        .collect();

    let file_count = matching.len();
    let digits = if file_count > 0 {
        file_count.to_string().len()
    } else {
        1
    };

    println!(
        "{}----------------------------------------{}",
        colors.muted, colors.reset
    );
    println!(
        "{}Extract{} {}{}{} files {}(RGSS v{}){}",
        colors.bold,
        colors.reset,
        colors.ok,
        file_count,
        colors.reset,
        colors.muted,
        archive.version,
        colors.reset
    );
    println!(
        "{}Output{}  {}{}{}",
        colors.bold,
        colors.reset,
        colors.dir,
        out_dir.display(),
        colors.reset
    );
    println!(
        "{}----------------------------------------{}",
        colors.muted, colors.reset
    );

    let mut buf = vec![0; 16 * 1024];
    for (i, entry) in matching.iter().enumerate() {
        let target_path = archive_entry_to_disk_path(out_dir, &entry.name)?;
        if !suppress {
            let name_highlight = colors.highlight_name(entry.name.as_bstr());
            if target_path.exists() {
                println!(
                    "{}[{:>width$}/{}] Overwrite:{} {}",
                    colors.warn,
                    i + 1,
                    file_count,
                    colors.reset,
                    name_highlight,
                    width = digits
                );
            } else {
                println!(
                    "{}[{:>width$}/{}] Create   :{} {}",
                    colors.ok,
                    i + 1,
                    file_count,
                    colors.reset,
                    name_highlight,
                    width = digits
                );
            }
        }

        let mut out = BufWriter::new(ensure_file(&target_path)?);
        entry.read(&mut buf, &mut file, &mut out)?;
    }

    if make_project {
        create_project_file(archive_path, out_dir, colors)?;
    }

    Ok(())
}

fn perform_pack_from_dir(
    dir_path: &Path,
    archive_path: &Path,
    version_override: Option<u8>,
    suppress: bool,
    colors: &TermColors,
) -> io::Result<()> {
    let mut archive = RGSSArchive {
        version: version_override.unwrap_or_else(|| {
            match archive_path.extension().and_then(OsStr::to_str) {
                Some(ext) if ext.eq_ignore_ascii_case("rgss3a") => 3,
                Some(ext) if ext.eq_ignore_ascii_case("rgss2a") => 2,
                _ => 1,
            }
        }),
        ..RGSSArchive::default()
    };

    for entry in WalkDir::new(dir_path)
        .follow_links(true)
        .sort_by_key(|e| e.file_name().to_ascii_uppercase())
    {
        let entry = entry.map_err(io::Error::other)?;
        let file_name = entry.file_name().to_string_lossy();
        if is_ignored_pack_file(&file_name) {
            continue;
        }

        if entry.file_type().is_file() {
            let rel_path = entry.path().strip_prefix(dir_path).map_err(|e| {
                io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("Path prefix error: {e}"),
                )
            })?;
            let rel_str = rel_path.to_str().ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!(
                        "Non-UTF-8 file path cannot be packed: {}",
                        rel_path.display()
                    ),
                )
            })?;
            let size: u32 = entry.metadata()?.len().try_into().map_err(|_| {
                io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("File {} exceeds 4GB RGSS limit", rel_path.display()),
                )
            })?;

            archive.entries.push(RGSSArchiveEntry {
                name: rel_str.replace('/', "\\").into(),
                size,
                offset: 0,
                magic: 0,
            });
        }
    }

    if archive.entries.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("No packable files found in {}", dir_path.display()),
        ));
    }

    write_packed_archive(&mut archive, dir_path, archive_path, suppress, colors)
}

fn perform_repack_with_template(
    dir_path: &Path,
    archive_path: &Path,
    template_path: &Path,
    suppress: bool,
    colors: &TermColors,
) -> io::Result<()> {
    let mut archive = RGSSArchive::default();
    let mut file = BufReader::new(File::open(template_path)?);
    archive.read_header(&mut file)?;
    archive.read_entries(&mut file)?;

    for entry in &mut archive.entries {
        let rel = entry.name.to_str_lossy().replace('\\', "/");
        let disk_path = dir_path.join(&rel);
        entry.size = fs::metadata(&disk_path)?.len().try_into().map_err(|_| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("File {} exceeds 4GB RGSS limit", disk_path.display()),
            )
        })?;
    }

    write_packed_archive(&mut archive, dir_path, archive_path, suppress, colors)
}

fn write_packed_archive(
    archive: &mut RGSSArchive,
    dir_path: &Path,
    archive_path: &Path,
    suppress: bool,
    colors: &TermColors,
) -> io::Result<()> {
    let count = archive.entries.len();
    let digits = if count > 0 {
        count.to_string().len()
    } else {
        1
    };

    println!(
        "{}----------------------------------------{}",
        colors.muted, colors.reset
    );
    println!(
        "{}Packing{}  {}{}{} files {}(RGSS v{}){}",
        colors.bold,
        colors.reset,
        colors.ok,
        count,
        colors.reset,
        colors.muted,
        archive.version,
        colors.reset
    );
    println!(
        "{}Archive{}  {}{}{}",
        colors.bold,
        colors.reset,
        colors.dir,
        archive_path.display(),
        colors.reset
    );
    println!(
        "{}----------------------------------------{}",
        colors.muted, colors.reset
    );

    let mut file = BufWriter::new(File::create(archive_path)?);
    archive.write_header(&mut file)?;
    archive.write_entries(&mut file)?;

    let mut buf = vec![0; 16 * 1024];
    for (i, entry) in archive.entries.iter().enumerate() {
        if !suppress {
            println!(
                "{}[{:>width$}/{}] Pack     :{} {}",
                colors.ok,
                i + 1,
                count,
                colors.reset,
                colors.highlight_name(entry.name.as_bstr()),
                width = digits
            );
        }
        let rel = entry.name.to_str_lossy().replace('\\', "/");
        let mut src = BufReader::new(File::open(dir_path.join(rel))?);
        entry.write(&mut buf, &mut file, &mut src)?;
    }

    Ok(())
}

fn run(colors: &TermColors) -> io::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    match args.get(1).map(String::as_str) {
        None | Some("help" | "-h" | "--help") => {
            print_usage(colors);
        }
        Some("version" | "-v" | "--version") => {
            println!(
                "{}rgssd{} {}v{}{}",
                colors.bold, colors.reset, colors.ok, VERSION, colors.reset
            );
        }
        Some("list") => {
            let flags = parse_flags(&args, 2)?;
            if flags.positional.len() != 1 {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "Usage: rgssd list <archive>",
                ));
            }

            let archive_path = Path::new(flags.positional[0]);
            let mut archive = RGSSArchive::default();
            let mut file = BufReader::new(File::open(archive_path)?);
            archive.read_header(&mut file)?;
            archive.read_entries(&mut file)?;

            dump_info(&archive, colors);
        }
        Some("unpack") => {
            let flags = parse_flags(&args, 2)?;
            if flags.positional.is_empty() || flags.positional.len() > 3 {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "Usage: rgssd unpack <archive> [<folder>] [<filter>] [-o|--output <dir>] [-p|--project] [-s|--suppress]",
                ));
            }

            let archive_path = Path::new(flags.positional[0]);
            let chosen_out = flags
                .output_dir
                .or_else(|| flags.positional.get(1).copied());
            let out_dir = build_output_dir(archive_path, chosen_out);

            let filter = flags
                .positional
                .get(2)
                .map(|s| Regex::new(s))
                .transpose()
                .map_err(|e| {
                    io::Error::new(
                        io::ErrorKind::InvalidInput,
                        format!("Invalid regex filter: {e}"),
                    )
                })?;

            if flags.info_dump {
                let mut archive = RGSSArchive::default();
                let mut file = BufReader::new(File::open(archive_path)?);
                archive.read_header(&mut file)?;
                archive.read_entries(&mut file)?;
                dump_info(&archive, colors);
            } else {
                perform_unpack(
                    archive_path,
                    &out_dir,
                    filter.as_ref(),
                    flags.make_project,
                    flags.suppress,
                    colors,
                )?;
            }
        }
        Some("pack") => {
            let flags = parse_flags(&args, 2)?;
            if flags.positional.len() < 2 || flags.positional.len() > 3 {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "Usage: rgssd pack <folder> <archive> [<version>] [-s|--suppress]",
                ));
            }
            if flags.make_project || flags.info_dump || flags.output_dir.is_some() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "pack cannot be combined with -i, -p, or -o",
                ));
            }

            let dir_path = Path::new(flags.positional[0]);
            let archive_path = Path::new(flags.positional[1]);
            let version = flags
                .positional
                .get(2)
                .map(|s| s.parse::<u8>())
                .transpose()
                .map_err(|e| {
                    io::Error::new(io::ErrorKind::InvalidInput, format!("Invalid version: {e}"))
                })?;

            perform_pack_from_dir(dir_path, archive_path, version, flags.suppress, colors)?;
        }
        Some("repack") => {
            let flags = parse_flags(&args, 2)?;
            if flags.positional.len() < 2 || flags.positional.len() > 3 {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "Usage: rgssd repack <folder> <archive> [<template>] [-s|--suppress]",
                ));
            }
            if flags.make_project || flags.info_dump || flags.output_dir.is_some() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "repack cannot be combined with -i, -p, or -o",
                ));
            }

            let dir_path = Path::new(flags.positional[0]);
            let archive_path = Path::new(flags.positional[1]);

            if let Some(template) = flags.positional.get(2) {
                perform_repack_with_template(
                    dir_path,
                    archive_path,
                    Path::new(template),
                    flags.suppress,
                    colors,
                )?;
            } else {
                perform_pack_from_dir(dir_path, archive_path, None, flags.suppress, colors)?;
            }
        }
        // C-compatible direct invocation: `rgssd <archive> [-o <dir>] [-p] [-s] [-i|--info]`
        Some(_) => {
            let flags = parse_flags(&args, 1)?;
            if flags.positional.len() != 1 {
                print_usage(colors);
                return Ok(());
            }

            let archive_path = Path::new(flags.positional[0]);
            let mut archive = RGSSArchive::default();
            let mut file = BufReader::new(File::open(archive_path)?);
            archive.read_header(&mut file)?;
            archive.read_entries(&mut file)?;

            if flags.info_dump {
                dump_info(&archive, colors);
            } else {
                let out_dir = build_output_dir(archive_path, flags.output_dir);
                perform_unpack(
                    archive_path,
                    &out_dir,
                    None,
                    flags.make_project,
                    flags.suppress,
                    colors,
                )?;
            }
        }
    }

    Ok(())
}

fn main() {
    let colors = TermColors::detect();
    if let Err(err) = run(&colors) {
        eprintln!("{}Error: {}{}", colors.err, err, colors.reset);
        process::exit(1);
    }
}
