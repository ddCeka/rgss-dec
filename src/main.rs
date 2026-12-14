use std::collections::HashSet;
use std::env;
use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::{self, BufReader, BufWriter, IsTerminal};
use std::path::{Path, PathBuf};
use std::process;

use bstr::ByteSlice;
use regex::bytes::Regex;
use rgssd::{RGSSArchive, RGSSArchiveEntry, TermColors, is_ignored_pack_file, is_safe_rel_path};
use terminal_size::{Width, terminal_size};
use walkdir::WalkDir;

const VERSION: &str = env!("CARGO_PKG_VERSION");

fn count_digits(mut n: usize) -> usize {
    let mut digits = 1;
    while n >= 10 {
        n /= 10;
        digits += 1;
    }
    digits
}

fn get_terminal_width() -> usize {
    if let Some((Width(w), _)) = terminal_size()
        && w > 0
    {
        return usize::from(w);
    }
    if let Ok(cols) = env::var("COLUMNS")
        && let Ok(w) = cols.parse::<usize>()
        && w > 0
    {
        return w;
    }
    80
}

fn format_human_size(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["B", "KB", "MB", "GB"];
    let mut val = bytes as f64;
    let mut idx = 0;
    while val >= 1024.0 && idx < 3 {
        val /= 1024.0;
        idx += 1;
    }
    if idx == 0 {
        format!("{bytes} B")
    } else {
        format!("{val:.2} {}", UNITS[idx])
    }
}

fn stderr_colors() -> (&'static str, &'static str) {
    let no_color = env::var_os("NO_COLOR").is_some_and(|v| !v.is_empty());
    let dumb_term = env::var("TERM").is_ok_and(|t| t == "dumb");
    if !no_color && !dumb_term && io::stderr().is_terminal() {
        ("\x1B[91m", "\x1B[0m")
    } else {
        ("", "")
    }
}

fn print_usage(colors: &TermColors) {
    println!(
        "{}CLI tool to manipulate rgssad/rgss2a/rgss3a archives{}\n",
        colors.bold, colors.reset
    );
    println!("{}Usage:{}", colors.bold, colors.reset);
    println!(
        "    {}rgssd{} {}<command|archive>{} {}[options]{}\n",
        colors.file, colors.reset, colors.accent, colors.reset, colors.muted, colors.reset
    );
    println!("{}Commands:{}", colors.bold, colors.reset);
    println!("    {}help{}", colors.ok, colors.reset);
    println!("    {}version{}", colors.ok, colors.reset);
    println!(
        "    {}list{}      {}<archive>{}",
        colors.ok, colors.reset, colors.accent, colors.reset
    );
    println!(
        "    {}unpack{}    {}<archive> [<folder>] [-o|--output <dir>] [-f|--filter <regex>] [-p|--project] [-s|--suppress]{}",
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
        "    {}rgssd{} {}<archive> [-o <dir>] [-f <regex>] [-p] [-s] [-i|--info]{}",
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

/// Keeps at most `max_chars` characters from the right, prepending `..` when truncated.
fn str_right_ellipsis(src: &str, max_chars: usize) -> String {
    let char_count = src.chars().count();
    if char_count <= max_chars {
        return src.to_string();
    }
    if max_chars <= 2 {
        return String::new();
    }
    let skip = char_count - (max_chars - 2);
    let start_byte = src.char_indices().nth(skip).map_or(0, |(idx, _)| idx);
    format!("..{}", &src[start_byte..])
}

/// Renders a responsive archive entry table (adapting to terminal width + compact mode) with footer.
fn dump_info(archive: &RGSSArchive, colors: &TermColors) {
    let term_w = get_terminal_width();
    let num_w = count_digits(archive.entries.len().saturating_sub(1)).max(3);
    let size_w = 10;

    let compact = term_w < 58;
    let fixed_w = if compact {
        num_w + size_w + 2
    } else {
        num_w + 8 + size_w + 8 + 4
    };
    let name_w = term_w.saturating_sub(fixed_w).clamp(14, 64);

    let print_divider = || {
        if compact {
            println!(
                "{}{}|{}|{}{}",
                colors.muted,
                "-".repeat(num_w),
                "-".repeat(name_w),
                "-".repeat(size_w),
                colors.reset
            );
        } else {
            println!(
                "{}{}|--------|{}|{}|--------{}",
                colors.muted,
                "-".repeat(num_w),
                "-".repeat(name_w),
                "-".repeat(size_w),
                colors.reset
            );
        }
    };

    if compact {
        println!(
            "{}{:<num_w$}{}|{}{:<name_w$}{}|{}{:>size_w$}{}",
            colors.bold,
            "Num",
            colors.muted,
            colors.bold,
            "Name",
            colors.muted,
            colors.bold,
            "Size",
            colors.reset
        );
    } else {
        println!(
            "{}{:<num_w$}{}|{}{:<8}{}|{}{:<name_w$}{}|{}{:>size_w$}{}|{}{:<8}{}",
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
            "Size",
            colors.muted,
            colors.bold,
            "Key",
            colors.reset
        );
    }
    print_divider();

    let mut total_bytes = 0u64;
    for (i, entry) in archive.entries.iter().enumerate() {
        total_bytes += u64::from(entry.size);
        let display = entry.name.to_str_lossy();
        let clip_name = str_right_ellipsis(&display, name_w);
        let name_highlight = colors.format_highlighted_name(&clip_name, name_w);

        if compact {
            println!(
                "{}{:>num_w$}{}|{}{}|{}{:>size_w$}{}",
                colors.muted,
                i,
                colors.muted,
                name_highlight,
                colors.muted,
                colors.warn,
                entry.size,
                colors.reset
            );
        } else {
            println!(
                "{}{:>num_w$}{}|{}{:08X}{}|{}{}|{}{:>size_w$}{}|{}{:08X}{}",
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
    }

    print_divider();

    let human_size = format_human_size(total_bytes);
    println!(
        "{}Total:{} {}{}{} files {}|{} {}{}{} {}({total_bytes} bytes) | RGSS v{}{}",
        colors.bold,
        colors.reset,
        colors.ok,
        archive.entries.len(),
        colors.reset,
        colors.muted,
        colors.reset,
        colors.warn,
        human_size,
        colors.reset,
        colors.muted,
        archive.version,
        colors.reset
    );
}

/// Resolves the output directory relative to the archive unless an absolute path is supplied.
fn build_output_dir(archive_path: &Path, output_arg: Option<&str>) -> PathBuf {
    if let Some(out) = output_arg {
        let out_path = Path::new(out);
        if out.starts_with('/')
            || out.starts_with('\\')
            || out.as_bytes().get(1) == Some(&b':')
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

fn create_project_file(
    archive_path: &Path,
    archive_version: u8,
    out_dir: &Path,
    colors: &TermColors,
) -> io::Result<()> {
    let ext = archive_path
        .extension()
        .and_then(OsStr::to_str)
        .map(str::to_ascii_lowercase);

    let (proj_name, proj_content) = match (archive_version, ext.as_deref()) {
        (2, _) | (1, Some("rgss2a")) => ("Game.rvproj", "RPGVX 1.02"),
        (1, _) => ("Game.rxproj", "RPGXP 1.02"),
        (3, _) => ("Game.rvproj2", "RPGVXAce 1.00"),
        _ => {
            eprintln!(
                "{}Couldn't determine RPG Maker version for project file{}",
                colors.warn, colors.reset
            );
            return Ok(());
        }
    };

    fs::create_dir_all(out_dir)?;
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
    filter: Option<&'a str>,
    make_project: bool,
    suppress: bool,
    info_dump: bool,
}

fn parse_flags<'a>(raw_args: &'a [String], start_idx: usize) -> io::Result<ParsedFlags<'a>> {
    let mut parsed = ParsedFlags::default();
    let mut i = start_idx;
    let mut end_of_opts = false;

    while i < raw_args.len() {
        let arg = raw_args[i].as_str();
        if !end_of_opts && arg == "--" {
            end_of_opts = true;
            i += 1;
            continue;
        }

        if !end_of_opts && arg.starts_with('-') {
            match arg {
                "-s" | "--suppress" => parsed.suppress = true,
                "-p" | "--project" | "--proj" => parsed.make_project = true,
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
                "-f" | "--filter" => {
                    i += 1;
                    let pat = raw_args.get(i).ok_or_else(|| {
                        io::Error::new(
                            io::ErrorKind::InvalidInput,
                            "Missing regex pattern after -f/--filter",
                        )
                    })?;
                    parsed.filter = Some(pat.as_str());
                }
                flag => {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        format!("Unknown option: {flag}"),
                    ));
                }
            }
        } else {
            parsed.positional.push(arg);
        }
        i += 1;
    }

    Ok(parsed)
}

fn scan_directory_entries(dir_path: &Path) -> io::Result<Vec<RGSSArchiveEntry>> {
    let mut entries = Vec::new();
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

            entries.push(RGSSArchiveEntry {
                name: rel_str.replace('/', "\\").into(),
                size,
                offset: 0,
                magic: 0,
            });
        }
    }

    entries.sort_by(|a, b| {
        a.name
            .to_ascii_uppercase()
            .cmp(&b.name.to_ascii_uppercase())
    });

    for pair in entries.windows(2) {
        if pair[0].name.eq_ignore_ascii_case(&pair[1].name) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!(
                    "Case-insensitive filename collision: {} vs {}",
                    pair[0].name.as_bstr(),
                    pair[1].name.as_bstr()
                ),
            ));
        }
    }

    Ok(entries)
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
    let digits = count_digits(file_count);

    if !suppress {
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
    }

    let mut total_bytes = 0u64;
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
        total_bytes += u64::from(entry.size);
    }

    if make_project {
        create_project_file(archive_path, archive.version, out_dir, colors)?;
    }

    if !suppress {
        println!(
            "{}Done:{} {}{}{} files extracted {}({}){}",
            colors.bold,
            colors.reset,
            colors.ok,
            file_count,
            colors.reset,
            colors.muted,
            format_human_size(total_bytes),
            colors.reset
        );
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
    let entries = scan_directory_entries(dir_path)?;
    if entries.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("No packable files found in {}", dir_path.display()),
        ));
    }

    let mut archive = RGSSArchive {
        version: version_override.unwrap_or_else(|| {
            match archive_path.extension().and_then(OsStr::to_str) {
                Some(ext) if ext.eq_ignore_ascii_case("rgss3a") => 3,
                Some(ext) if ext.eq_ignore_ascii_case("rgss2a") => 2,
                _ => 1,
            }
        }),
        entries,
        ..RGSSArchive::default()
    };

    write_packed_archive(&mut archive, dir_path, archive_path, suppress, colors)
}

fn perform_repack_with_template(
    dir_path: &Path,
    archive_path: &Path,
    template_path: &Path,
    suppress: bool,
    colors: &TermColors,
) -> io::Result<()> {
    let mut template = RGSSArchive::default();
    let mut file = BufReader::new(File::open(template_path)?);
    template.read_header(&mut file)?;
    template.read_entries(&mut file)?;

    let disk_entries = scan_directory_entries(dir_path)?;
    let mut disk_map = std::collections::HashMap::with_capacity(disk_entries.len());
    for entry in &disk_entries {
        disk_map.insert(entry.name.to_ascii_uppercase(), entry);
    }

    let mut seen_upper = HashSet::with_capacity(template.entries.len());
    let mut final_entries = Vec::with_capacity(disk_entries.len().max(template.entries.len()));

    // 1. Preserve template order and original encryption keys for existing files
    for mut tmpl_entry in template.entries {
        let upper = tmpl_entry.name.to_ascii_uppercase();
        if let Some(disk_entry) = disk_map.get(&upper) {
            tmpl_entry.size = disk_entry.size;
            seen_upper.insert(upper);
            final_entries.push(tmpl_entry);
        } else if !suppress {
            eprintln!(
                "{}Warning: Skipping template entry missing from disk: {}{}",
                colors.warn,
                tmpl_entry.name.as_bstr(),
                colors.reset
            );
        }
    }

    // 2. Append any newly added files found in dir_path that weren't in the template
    let mut added_count = 0usize;
    for disk_entry in disk_entries {
        let upper = disk_entry.name.to_ascii_uppercase();
        if !seen_upper.contains(&upper) {
            added_count += 1;
            final_entries.push(disk_entry);
        }
    }

    if final_entries.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("No packable files found in {}", dir_path.display()),
        ));
    }

    if added_count > 0 && !suppress {
        println!(
            "{}Info:{} Appended {}{}{} new file(s) not present in template",
            colors.accent, colors.reset, colors.ok, added_count, colors.reset
        );
    }

    template.entries = final_entries;
    write_packed_archive(&mut template, dir_path, archive_path, suppress, colors)
}

fn write_packed_archive(
    archive: &mut RGSSArchive,
    dir_path: &Path,
    archive_path: &Path,
    suppress: bool,
    colors: &TermColors,
) -> io::Result<()> {
    let count = archive.entries.len();
    let digits = count_digits(count);

    if !suppress {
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
    }

    let mut file = BufWriter::new(File::create(archive_path)?);
    archive.write_header(&mut file)?;
    archive.write_entries(&mut file)?;

    let mut total_bytes = 0u64;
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
        total_bytes += u64::from(entry.size);
    }

    if !suppress {
        println!(
            "{}Done:{} {}{}{} files packed {}({}){}",
            colors.bold,
            colors.reset,
            colors.ok,
            count,
            colors.reset,
            colors.muted,
            format_human_size(total_bytes),
            colors.reset
        );
    }

    Ok(())
}

fn compile_filter(pattern: Option<&str>) -> io::Result<Option<Regex>> {
    pattern.map(Regex::new).transpose().map_err(|e| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("Invalid regex filter: {e}"),
        )
    })
}

fn run(colors: &TermColors) -> io::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    match args.get(1).map(String::as_str) {
        None => {
            print_usage(colors);
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "No command or archive specified (run `rgssd help` for usage)",
            ));
        }
        Some("help" | "-h" | "--help") => {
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
            if flags.positional.is_empty() || flags.positional.len() > 2 {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "Usage: rgssd unpack <archive> [<folder>] [-o|--output <dir>] [-f|--filter <regex>] [-p|--project] [-s|--suppress]",
                ));
            }

            let archive_path = Path::new(flags.positional[0]);
            let chosen_out = flags
                .output_dir
                .or_else(|| flags.positional.get(1).copied());
            let out_dir = build_output_dir(archive_path, chosen_out);
            let filter = compile_filter(flags.filter)?;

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
            if flags.make_project
                || flags.info_dump
                || flags.output_dir.is_some()
                || flags.filter.is_some()
            {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "pack cannot be combined with -i, -p, -o, or -f",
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
            if flags.make_project
                || flags.info_dump
                || flags.output_dir.is_some()
                || flags.filter.is_some()
            {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "repack cannot be combined with -i, -p, -o, or -f",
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
        // C-compatible direct invocation: `rgssd <archive> [-o <dir>] [-f <regex>] [-p] [-s] [-i|--info]`
        Some(_) => {
            let flags = parse_flags(&args, 1)?;
            if flags.positional.len() != 1 {
                print_usage(colors);
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "Expected a single <archive> argument or valid subcommand",
                ));
            }

            let archive_path = Path::new(flags.positional[0]);
            let filter = compile_filter(flags.filter)?;

            if flags.info_dump {
                let mut archive = RGSSArchive::default();
                let mut file = BufReader::new(File::open(archive_path)?);
                archive.read_header(&mut file)?;
                archive.read_entries(&mut file)?;
                dump_info(&archive, colors);
            } else {
                let out_dir = build_output_dir(archive_path, flags.output_dir);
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
    }

    Ok(())
}

fn main() {
    let colors = TermColors::detect();
    if let Err(err) = run(&colors) {
        let (err_col, reset_col) = stderr_colors();
        eprintln!("{err_col}Error: {err}{reset_col}");
        process::exit(1);
    }
}
