use std::borrow::Cow;
use std::env;
use std::io::{self, IsTerminal, Read, Seek, SeekFrom, Write};

use bstr::{BStr, BString, ByteSlice};
use encoding_rs::{SHIFT_JIS, WINDOWS_1252};

const E_INVALID_HEADER: &str = "Invalid header";
const E_UNSUPPORTED_VERSION: &str = "Unsupported version";
const RGSS_V1_INITIAL_KEY: u32 = 0xDEAD_CAFE;
const RGSS_V3_DEFAULT_SEED: u32 = 0x0397_5A21;
const MAX_ENTRY_NAME_LEN: u32 = 4096;

#[must_use]
pub fn decode_entry_name(raw: &[u8]) -> Cow<'_, str> {
    if let Ok(s) = std::str::from_utf8(raw) {
        return Cow::Borrowed(s);
    }

    let (decoded, _, had_errors) = SHIFT_JIS.decode(raw);
    if !had_errors {
        return decoded;
    }

    let (latin1, _, _) = WINDOWS_1252.decode(raw);
    latin1
}

#[derive(Clone, Copy, Debug, Default)]
pub struct TermColors {
    pub reset: &'static str,
    pub bold: &'static str,
    pub err: &'static str,
    pub ok: &'static str,
    pub warn: &'static str,
    pub accent: &'static str,
    pub dir: &'static str,
    pub file: &'static str,
    pub muted: &'static str,
}

impl TermColors {
    #[must_use]
    pub fn detect() -> Self {
        if env::var_os("NO_COLOR").is_some_and(|v| !v.is_empty()) {
            return Self::default();
        }
        if env::var("TERM").is_ok_and(|t| t == "dumb") {
            return Self::default();
        }
        if !io::stdout().is_terminal() {
            return Self::default();
        }

        Self {
            reset: "\x1B[0m",
            bold: "\x1B[1m",
            err: "\x1B[91m",
            ok: "\x1B[92m",
            warn: "\x1B[93m",
            accent: "\x1B[94m",
            dir: "\x1B[36m",
            file: "\x1B[97m",
            muted: "\x1B[90m",
        }
    }

    #[must_use]
    pub fn highlight_name(&self, name: &BStr) -> String {
        let display = decode_entry_name(name.as_bytes());
        match display.rfind(['\\', '/']) {
            Some(idx) => {
                let (dir_part, file_part) = display.split_at(idx + 1);
                format!(
                    "{}{}{}{}{}",
                    self.dir, dir_part, self.file, file_part, self.reset
                )
            }
            None => format!("{}{}{}", self.file, display, self.reset),
        }
    }

    #[must_use]
    pub fn format_highlighted_name(&self, display: &str, pad_width: usize) -> String {
        let visible_len = display.chars().count();
        let padding = " ".repeat(pad_width.saturating_sub(visible_len));
        match display.rfind(['\\', '/']) {
            Some(idx) => {
                let (dir_part, file_part) = display.split_at(idx + 1);
                format!(
                    "{}{}{}{}{}{}",
                    self.dir, dir_part, self.file, file_part, self.reset, padding
                )
            }
            None => format!("{}{}{}{}", self.file, display, self.reset, padding),
        }
    }
}

#[must_use]
pub fn is_safe_rel_path(rel_path: &[u8]) -> bool {
    if rel_path.is_empty() {
        return false;
    }
    if rel_path.iter().any(|&b| b < 32) {
        return false;
    }
    if rel_path[0] == b'/' || rel_path[0] == b'\\' {
        return false;
    }
    if rel_path.len() >= 2 && rel_path[0].is_ascii_alphabetic() && rel_path[1] == b':' {
        return false;
    }

    for seg in rel_path.split(|&b| b == b'/' || b == b'\\') {
        if seg == b".." {
            return false;
        }
    }
    true
}

#[must_use]
pub fn is_ignored_pack_file(name: &str) -> bool {
    if name.starts_with('.') {
        return true;
    }
    if matches!(name, "Game.rxproj" | "Game.rvproj" | "Game.rvproj2") {
        return true;
    }
    if let Some((_, ext)) = name.rsplit_once('.')
        && matches!(
            ext.to_ascii_lowercase().as_str(),
            "rgssad" | "rgss2a" | "rgss3a"
        )
    {
        return true;
    }
    false
}

#[inline]
fn read_u32_le(r: &mut impl Read) -> io::Result<u32> {
    let mut buf = [0u8; 4];
    r.read_exact(&mut buf)?;
    Ok(u32::from_le_bytes(buf))
}

#[inline]
fn write_u32_le(w: &mut impl Write, val: u32) -> io::Result<()> {
    w.write_all(&val.to_le_bytes())
}

const fn advance_magic(magic: &mut u32) -> u32 {
    std::mem::replace(magic, magic.wrapping_mul(7).wrapping_add(3))
}

fn read_as_much_as_possible(mut r: impl Read, buf: &mut [u8]) -> io::Result<usize> {
    let mut pos = 0;
    while pos < buf.len() {
        match r.read(&mut buf[pos..]) {
            Ok(0) => break,
            Ok(n) => pos += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(pos)
}

fn run_codec(
    buf: &mut [u8],
    mut input: impl Read,
    mut output: impl Write,
    mut size: u32,
    mut magic: u32,
) -> io::Result<u32> {
    let limit = buf.len();
    assert!(limit.is_multiple_of(4));
    let mut total_processed = 0u32;

    while size > 0 {
        let buf = &mut buf[..limit.min(size as usize)];
        let read = read_as_much_as_possible(&mut input, buf)?;
        if read == 0 {
            break;
        }
        let buf = &mut buf[..read];

        let (words, tail) = buf.as_chunks_mut::<4>();
        for word in words {
            let val = u32::from_le_bytes(*word) ^ advance_magic(&mut magic);
            *word = val.to_le_bytes();
        }

        let tail_mask = magic.to_le_bytes();
        for (i, b) in tail.iter_mut().enumerate() {
            *b ^= tail_mask[i];
        }

        let processed = u32::try_from(read).unwrap_or(u32::MAX);
        size -= processed;
        total_processed += processed;
        output.write_all(buf)?;
    }

    Ok(total_processed)
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct RGSSArchiveEntry {
    pub name: BString,
    pub offset: u32,
    pub size: u32,
    pub magic: u32,
}

impl RGSSArchiveEntry {
    pub fn read(&self, buf: &mut [u8], mut r: impl Read + Seek, w: impl Write) -> io::Result<()> {
        r.seek(SeekFrom::Start(u64::from(self.offset)))?;
        let processed = run_codec(buf, r, w, self.size, self.magic)?;
        if processed < self.size {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                format!(
                    "Incomplete file {} ({processed}/{} bytes)",
                    decode_entry_name(self.name.as_bytes()),
                    self.size
                ),
            ));
        }
        Ok(())
    }

    pub fn write(&self, buf: &mut [u8], mut w: impl Write + Seek, r: impl Read) -> io::Result<()> {
        w.seek(SeekFrom::Start(u64::from(self.offset)))?;
        let processed = run_codec(buf, r, w, self.size, self.magic)?;
        if processed < self.size {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                format!(
                    "Short read packing {} ({processed}/{} bytes)",
                    decode_entry_name(self.name.as_bytes()),
                    self.size
                ),
            ));
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RGSSArchive {
    pub version: u8,
    pub entries: Vec<RGSSArchiveEntry>,
    pub magic: u32,
}

impl Default for RGSSArchive {
    fn default() -> Self {
        Self {
            version: 1,
            entries: Vec::new(),
            magic: RGSS_V3_DEFAULT_SEED,
        }
    }
}

impl RGSSArchive {
    pub fn read_header(&mut self, mut r: impl Read) -> io::Result<()> {
        let mut header = [0; 8];
        r.read_exact(&mut header)?;
        if &header[..7] != b"RGSSAD\0" {
            return Err(io::Error::new(io::ErrorKind::InvalidData, E_INVALID_HEADER));
        }
        self.version = header[7];
        if !(1..=3).contains(&self.version) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                E_UNSUPPORTED_VERSION,
            ));
        }
        Ok(())
    }

    pub fn read_entries(&mut self, mut r: impl Read + Seek) -> io::Result<()> {
        let file_size = r.seek(SeekFrom::End(0))?;
        r.seek(SeekFrom::Start(8))?;

        match self.version {
            1 | 2 => self.read_entries_rgssad(r, file_size),
            3 => self.read_entries_rgss3a(r, file_size),
            _ => Err(io::Error::new(
                io::ErrorKind::InvalidData,
                E_UNSUPPORTED_VERSION,
            )),
        }
    }

    fn read_entries_rgssad(&mut self, mut r: impl Read + Seek, file_size: u64) -> io::Result<()> {
        let mut magic = RGSS_V1_INITIAL_KEY;
        while r.stream_position()? < file_size {
            let first = read_u32_le(&mut r)?;
            let name_len = first ^ advance_magic(&mut magic);
            if name_len == 0 || name_len > MAX_ENTRY_NAME_LEN {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("Invalid filename length ({name_len})"),
                ));
            }

            let mut name = vec![0; name_len as usize];
            r.read_exact(&mut name)?;
            for b in &mut name {
                *b ^= (advance_magic(&mut magic) & 0xFF) as u8;
            }

            let size = read_u32_le(&mut r)? ^ advance_magic(&mut magic);
            let offset = r.stream_position()?;
            if offset.saturating_add(u64::from(size)) > file_size {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("Entry {} exceeds archive bounds", decode_entry_name(&name)),
                ));
            }

            let offset_u32 = u32::try_from(offset).map_err(|_| {
                io::Error::new(io::ErrorKind::InvalidData, "Archive offset exceeds 4GB")
            })?;

            r.seek(SeekFrom::Current(i64::from(size)))?;
            self.entries.push(RGSSArchiveEntry {
                name: name.into(),
                offset: offset_u32,
                size,
                magic,
            });
        }
        Ok(())
    }

    fn read_entries_rgss3a(&mut self, mut r: impl Read, file_size: u64) -> io::Result<()> {
        let magic = read_u32_le(&mut r)?;
        self.magic = magic;
        let xor = magic.wrapping_mul(9).wrapping_add(3);
        loop {
            let offset = read_u32_le(&mut r)? ^ xor;
            if offset == 0 {
                break;
            }
            let size = read_u32_le(&mut r)? ^ xor;
            let entry_magic = read_u32_le(&mut r)? ^ xor;
            let name_len = read_u32_le(&mut r)? ^ xor;

            if name_len == 0 || name_len > MAX_ENTRY_NAME_LEN {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("Invalid RGSS3 filename length ({name_len})"),
                ));
            }

            let mut name = vec![0; name_len as usize];
            r.read_exact(&mut name)?;
            for (i, b) in name.iter_mut().enumerate() {
                *b ^= xor.to_le_bytes()[i % 4];
            }

            if u64::from(offset).saturating_add(u64::from(size)) > file_size {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("Entry {} exceeds archive bounds", decode_entry_name(&name)),
                ));
            }

            self.entries.push(RGSSArchiveEntry {
                name: name.into(),
                offset,
                size,
                magic: entry_magic,
            });
        }
        Ok(())
    }

    pub fn write_header(&self, mut w: impl Write) -> io::Result<()> {
        let header_version = match self.version {
            1 | 2 => 1,
            3 => 3,
            _ => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    E_UNSUPPORTED_VERSION,
                ));
            }
        };
        w.write_all(&[b'R', b'G', b'S', b'S', b'A', b'D', b'\0', header_version])?;
        Ok(())
    }

    pub fn write_entries(&mut self, w: impl Write) -> io::Result<()> {
        match self.version {
            1 | 2 => self.write_entries_rgssad(w),
            3 => self.write_entries_rgss3a(w),
            _ => Err(io::Error::new(
                io::ErrorKind::InvalidData,
                E_UNSUPPORTED_VERSION,
            )),
        }
    }

    fn write_entries_rgssad(&mut self, mut w: impl Write) -> io::Result<()> {
        let mut offset = 8u32;
        let mut magic = RGSS_V1_INITIAL_KEY;
        for entry in &mut self.entries {
            let name_len: u32 = entry.name.len().try_into().map_err(|_| {
                io::Error::new(io::ErrorKind::InvalidInput, "Entry name exceeds 4GB")
            })?;
            write_u32_le(&mut w, name_len ^ advance_magic(&mut magic))?;

            let mut name = entry.name.clone();
            for b in &mut *name {
                *b ^= (advance_magic(&mut magic) & 0xFF) as u8;
            }
            w.write_all(&name)?;
            write_u32_le(&mut w, entry.size ^ advance_magic(&mut magic))?;

            offset = offset
                .checked_add(name_len)
                .and_then(|o| o.checked_add(8))
                .ok_or_else(|| {
                    io::Error::new(io::ErrorKind::InvalidInput, "Archive exceeds 4GB limit")
                })?;

            entry.offset = offset;
            entry.magic = magic;
            io::copy(&mut io::repeat(0).take(u64::from(entry.size)), &mut w)?;

            offset = offset.checked_add(entry.size).ok_or_else(|| {
                io::Error::new(io::ErrorKind::InvalidInput, "Archive exceeds 4GB limit")
            })?;
        }
        Ok(())
    }

    fn write_entries_rgss3a(&mut self, mut w: impl Write) -> io::Result<()> {
        let mut offset = 28u32;
        for entry in &self.entries {
            let name_len: u32 = entry.name.len().try_into().map_err(|_| {
                io::Error::new(io::ErrorKind::InvalidInput, "Entry name exceeds 4GB")
            })?;
            offset = offset
                .checked_add(name_len)
                .and_then(|o| o.checked_add(16))
                .ok_or_else(|| {
                    io::Error::new(io::ErrorKind::InvalidInput, "Archive exceeds 4GB limit")
                })?;
        }

        for (i, entry) in self.entries.iter_mut().enumerate() {
            entry.offset = offset;
            if entry.magic == 0 {
                let idx = u32::try_from(i).unwrap_or(0);
                entry.magic = idx
                    .wrapping_add(1)
                    .wrapping_mul(0x1337)
                    .wrapping_add(0x55AA_55AA);
            }
            offset = offset.checked_add(entry.size).ok_or_else(|| {
                io::Error::new(io::ErrorKind::InvalidInput, "Archive exceeds 4GB limit")
            })?;
        }

        let magic = if self.magic == 0 {
            RGSS_V3_DEFAULT_SEED
        } else {
            self.magic
        };
        write_u32_le(&mut w, magic)?;

        let xor = magic.wrapping_mul(9).wrapping_add(3);
        for entry in &self.entries {
            let name_len: u32 = entry.name.len().try_into().map_err(|_| {
                io::Error::new(io::ErrorKind::InvalidInput, "Entry name exceeds 4GB")
            })?;
            write_u32_le(&mut w, entry.offset ^ xor)?;
            write_u32_le(&mut w, entry.size ^ xor)?;
            write_u32_le(&mut w, entry.magic ^ xor)?;
            write_u32_le(&mut w, name_len ^ xor)?;
            let mut name = entry.name.clone();
            for (i, b) in name.iter_mut().enumerate() {
                *b ^= xor.to_le_bytes()[i % 4];
            }
            w.write_all(&name)?;
        }

        write_u32_le(&mut w, xor)?;
        write_u32_le(&mut w, 0)?;
        write_u32_le(&mut w, 0)?;
        write_u32_le(&mut w, 0)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn test_legacy_filename_decoding() {
        assert_eq!(
            decode_entry_name("Graphics/魔法.png".as_bytes()),
            "Graphics/魔法.png"
        );

        let sjis_bytes = b"Graphics/\x96\x82\x96\x40.png";
        assert_eq!(decode_entry_name(sjis_bytes), "Graphics/魔法.png");

        let win1252_bytes = b"Audio/SE/Caf\xE9.ogg";
        assert_eq!(decode_entry_name(win1252_bytes), "Audio/SE/Café.ogg");
    }

    #[test]
    fn test_path_traversal_validation() {
        assert!(is_safe_rel_path(b"Data/Actors.rxdata"));
        assert!(is_safe_rel_path(b"Graphics\\Titles\\Title.png"));
        assert!(is_safe_rel_path(b"Data/..hidden/file.txt"));
        assert!(is_safe_rel_path(b"Graphics/\x96\x82\x96\x40.png"));

        assert!(!is_safe_rel_path(b""));
        assert!(!is_safe_rel_path(b"Data/bad\nname.txt"));
        assert!(!is_safe_rel_path(b"Data/bad\0name.txt"));
        assert!(!is_safe_rel_path(b"/etc/passwd"));
        assert!(!is_safe_rel_path(b"\\Windows\\System32"));
        assert!(!is_safe_rel_path(b"C:\\evil.exe"));
        assert!(!is_safe_rel_path(b"../outside.txt"));
        assert!(!is_safe_rel_path(b"Data/../../outside.txt"));
        assert!(!is_safe_rel_path(b"Data\\..\\outside.txt"));
    }

    #[test]
    fn test_ignored_pack_files() {
        assert!(is_ignored_pack_file(".git"));
        assert!(is_ignored_pack_file(".DS_Store"));
        assert!(is_ignored_pack_file("Game.rxproj"));
        assert!(is_ignored_pack_file("Game.rvproj"));
        assert!(is_ignored_pack_file("Game.rvproj2"));
        assert!(is_ignored_pack_file("Game.rgssad"));
        assert!(is_ignored_pack_file("GAME.RGSS3A"));

        assert!(!is_ignored_pack_file("Game.exe"));
        assert!(!is_ignored_pack_file("Actors.rvdata2"));
    }

    #[test]
    fn test_rgss_v2_writes_v1_header() {
        let archive = RGSSArchive {
            version: 2,
            ..Default::default()
        };
        let mut buf = Vec::new();
        archive.write_header(&mut buf).unwrap();
        assert_eq!(&buf, b"RGSSAD\0\x01");
    }

    #[test]
    fn test_rgss_v1_roundtrip() {
        let payload_a = b"Hello RPG Maker XP!";
        let payload_b = b"1234567890123";

        let mut archive = RGSSArchive {
            version: 1,
            entries: vec![
                RGSSArchiveEntry {
                    name: "Data\\Scripts.rxdata".into(),
                    size: u32::try_from(payload_a.len()).unwrap(),
                    ..Default::default()
                },
                RGSSArchiveEntry {
                    name: "Audio\\BGM\\Theme.ogg".into(),
                    size: u32::try_from(payload_b.len()).unwrap(),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };

        let mut disk = Cursor::new(Vec::new());
        archive.write_header(&mut disk).unwrap();
        archive.write_entries(&mut disk).unwrap();

        let mut buf = vec![0u8; 64];
        archive.entries[0]
            .write(&mut buf, &mut disk, Cursor::new(payload_a))
            .unwrap();
        archive.entries[1]
            .write(&mut buf, &mut disk, Cursor::new(payload_b))
            .unwrap();

        disk.set_position(0);
        let mut parsed = RGSSArchive::default();
        parsed.read_header(&mut disk).unwrap();
        assert_eq!(parsed.version, 1);
        parsed.read_entries(&mut disk).unwrap();
        assert_eq!(parsed.entries.len(), 2);

        let mut out_a = Vec::new();
        parsed.entries[0]
            .read(&mut buf, &mut disk, &mut out_a)
            .unwrap();
        assert_eq!(out_a, payload_a);

        let mut out_b = Vec::new();
        parsed.entries[1]
            .read(&mut buf, &mut disk, &mut out_b)
            .unwrap();
        assert_eq!(out_b, payload_b);
    }

    #[test]
    fn test_rgss_v3_roundtrip() {
        let payload = b"RGSS3 VX Ace encrypted payload test with 47 bytes!";

        let mut archive = RGSSArchive {
            version: 3,
            entries: vec![RGSSArchiveEntry {
                name: "Data\\System.rvdata2".into(),
                size: u32::try_from(payload.len()).unwrap(),
                ..Default::default()
            }],
            ..Default::default()
        };

        let mut disk = Cursor::new(Vec::new());
        archive.write_header(&mut disk).unwrap();
        archive.write_entries(&mut disk).unwrap();

        let mut buf = vec![0u8; 64];
        archive.entries[0]
            .write(&mut buf, &mut disk, Cursor::new(payload))
            .unwrap();

        disk.set_position(0);
        let mut parsed = RGSSArchive::default();
        parsed.read_header(&mut disk).unwrap();
        assert_eq!(parsed.version, 3);
        parsed.read_entries(&mut disk).unwrap();
        assert_eq!(parsed.entries.len(), 1);

        let mut out = Vec::new();
        parsed.entries[0]
            .read(&mut buf, &mut disk, &mut out)
            .unwrap();
        assert_eq!(out, payload);
    }

    #[test]
    fn test_rejects_corrupt_header_and_out_of_bounds_entry() {
        let mut bad_magic = Cursor::new(b"NOTRGSS\x01");
        let mut archive = RGSSArchive::default();
        assert!(archive.read_header(&mut bad_magic).is_err());

        let mut crafted = RGSSArchive {
            version: 3,
            entries: vec![RGSSArchiveEntry {
                name: "Data\\Huge.rvdata2".into(),
                size: 10_000_000,
                ..Default::default()
            }],
            ..Default::default()
        };
        let mut disk = Cursor::new(Vec::new());
        crafted.write_header(&mut disk).unwrap();
        crafted.write_entries(&mut disk).unwrap();

        disk.set_position(0);
        let mut parsed = RGSSArchive::default();
        parsed.read_header(&mut disk).unwrap();
        assert!(parsed.read_entries(&mut disk).is_err());
    }
}
