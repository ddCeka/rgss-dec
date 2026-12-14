use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

static TEST_COUNTER: AtomicUsize = AtomicUsize::new(0);

/// Zero-dependency RAII temporary directory for isolated integration tests.
struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(prefix: &str) -> Self {
        let id = TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = env::temp_dir().join(format!(
            "rgssd_cli_test_{}_{}_{}",
            prefix,
            std::process::id(),
            id
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("failed to create temp test dir");
        Self { path: dir }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn rgssd_cmd() -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_rgssd"));
    // Force plain ASCII output so ANSI color codes don't interfere with assertions
    cmd.env("NO_COLOR", "1");
    cmd
}

fn create_sample_project(root: &Path) {
    fs::create_dir_all(root.join("Data")).unwrap();
    fs::create_dir_all(root.join("Graphics/Titles")).unwrap();

    fs::write(
        root.join("Data/Actors.rvdata2"),
        b"\x04\x08[\x06o:\x0eRPG::Actor",
    )
    .unwrap();
    fs::write(
        root.join("Graphics/Titles/Title.png"),
        b"\x89PNG\r\n\x1a\nFAKEPNGDATA123456789",
    )
    .unwrap();

    // Ignored files that pack/repack must skip
    fs::write(root.join(".gitignore"), b"*.rgss3a\n").unwrap();
    fs::write(root.join("Game.rvproj2"), b"RPGVXAce 1.00").unwrap();
    fs::write(root.join("Old.rgss3a"), b"RGSSAD\0\x03").unwrap();
}

#[test]
fn test_pack_list_and_direct_drag_and_drop_unpack_v3() {
    let tmp = TempDir::new("v3_flow");
    let src_dir = tmp.path().join("src");
    let archive_dir = tmp.path().join("dist");
    fs::create_dir_all(&archive_dir).unwrap();
    create_sample_project(&src_dir);

    let archive_path = archive_dir.join("Game.rgss3a");

    // 1. Pack directory into RGSS3 archive
    let pack_out = rgssd_cmd()
        .args(["pack"])
        .arg(&src_dir)
        .arg(&archive_path)
        .output()
        .unwrap();
    assert!(
        pack_out.status.success(),
        "pack failed: {}",
        String::from_utf8_lossy(&pack_out.stderr)
    );
    let pack_stdout = String::from_utf8_lossy(&pack_out.stdout);
    assert!(pack_stdout.contains("Packing  2 files (RGSS v3)"));
    assert!(pack_stdout.contains("Data\\Actors.rvdata2"));
    assert!(pack_stdout.contains("Graphics\\Titles\\Title.png"));
    assert!(!pack_stdout.contains("Game.rvproj2"));
    assert!(!pack_stdout.contains(".gitignore"));

    // 2. Verify `list` formatted 5-column table output & summary footer
    let list_out = rgssd_cmd()
        .args(["list"])
        .arg(&archive_path)
        .output()
        .unwrap();
    assert!(
        list_out.status.success(),
        "list failed: {}",
        String::from_utf8_lossy(&list_out.stderr)
    );
    let list_stdout = String::from_utf8_lossy(&list_out.stdout);
    assert!(
        list_stdout
            .contains("Num|Offset  |Name                                      |      Size|Key")
    );
    assert!(list_stdout.contains("Data\\Actors.rvdata2"));
    assert!(list_stdout.contains("Graphics\\Titles\\Title.png"));
    assert!(list_stdout.contains("Total: 2 files |"));

    // 3. Direct drag-and-drop invocation (`rgssd <archive> -p`) extracts into archive's directory
    let dnd_out = rgssd_cmd().arg(&archive_path).arg("-p").output().unwrap();
    assert!(
        dnd_out.status.success(),
        "drag-and-drop unpack failed: {}",
        String::from_utf8_lossy(&dnd_out.stderr)
    );
    let dnd_stdout = String::from_utf8_lossy(&dnd_out.stdout);
    assert!(dnd_stdout.contains("Extract 2 files (RGSS v3)"));
    assert!(dnd_stdout.contains("[1/2] Create   :"));

    // Verify extracted files and generated RPG Maker VX Ace project file
    assert_eq!(
        fs::read(archive_dir.join("Data/Actors.rvdata2")).unwrap(),
        b"\x04\x08[\x06o:\x0eRPG::Actor"
    );
    assert_eq!(
        fs::read(archive_dir.join("Graphics/Titles/Title.png")).unwrap(),
        b"\x89PNG\r\n\x1a\nFAKEPNGDATA123456789"
    );
    assert_eq!(
        fs::read_to_string(archive_dir.join("Game.rvproj2")).unwrap(),
        "RPGVXAce 1.00"
    );

    // 4. Running drag-and-drop again reports Overwrite
    let overwrite_out = rgssd_cmd().arg(&archive_path).output().unwrap();
    assert!(overwrite_out.status.success());
    let overwrite_stdout = String::from_utf8_lossy(&overwrite_out.stdout);
    assert!(overwrite_stdout.contains("[1/2] Overwrite:"));
}

#[test]
fn test_unpack_subcommand_relative_and_regex_filter() {
    let tmp = TempDir::new("unpack_opts");
    let src_dir = tmp.path().join("src");
    let work_dir = tmp.path().join("work");
    fs::create_dir_all(&work_dir).unwrap();
    create_sample_project(&src_dir);

    let archive_path = work_dir.join("Game.rgssad");

    // Pack RGSS1 archive silently with `-s`
    let pack_out = rgssd_cmd()
        .args(["pack", "-s"])
        .arg(&src_dir)
        .arg(&archive_path)
        .output()
        .unwrap();
    assert!(pack_out.status.success());
    // Quiet mode suppresses both banner and per-file lines
    assert!(pack_out.stdout.is_empty());

    // Unpack with relative output folder (`extracted` -> resolved relative to `work_dir`)
    // and regex filter matching only `.png` via `-f`
    let unpack_out = rgssd_cmd()
        .args(["unpack"])
        .arg(&archive_path)
        .args(["extracted", "-f", "\\.png$", "-p"])
        .output()
        .unwrap();
    assert!(
        unpack_out.status.success(),
        "unpack failed: {}",
        String::from_utf8_lossy(&unpack_out.stderr)
    );

    let out_dir = work_dir.join("extracted");
    assert!(out_dir.join("Graphics/Titles/Title.png").exists());
    assert!(!out_dir.join("Data/Actors.rvdata2").exists());
    assert_eq!(
        fs::read_to_string(out_dir.join("Game.rxproj")).unwrap(),
        "RPGXP 1.02"
    );
}

#[test]
fn test_repack_direct_and_template_modes() {
    let tmp = TempDir::new("repack_modes");
    let src_dir = tmp.path().join("src");
    create_sample_project(&src_dir);

    let template_archive = tmp.path().join("Original.rgss3a");
    let direct_repacked = tmp.path().join("DirectRepack.rgss3a");
    let template_repacked = tmp.path().join("TemplateRepack.rgss3a");

    // Create initial archive
    assert!(
        rgssd_cmd()
            .args(["pack", "-s"])
            .arg(&src_dir)
            .arg(&template_archive)
            .status()
            .unwrap()
            .success()
    );

    // Modify source file before repacking
    fs::write(
        src_dir.join("Data/Actors.rvdata2"),
        b"MODIFIED_ACTOR_DATA_LONGER_PAYLOAD",
    )
    .unwrap();

    // 1. Direct repack mode (2 positional args: alias of pack)
    let direct_status = rgssd_cmd()
        .args(["repack", "-s"])
        .arg(&src_dir)
        .arg(&direct_repacked)
        .status()
        .unwrap();
    assert!(direct_status.success());

    // 2. Template repack mode (3 positional args: preserves original archive entry order & keys)
    let tmpl_status = rgssd_cmd()
        .args(["repack", "-s"])
        .arg(&src_dir)
        .arg(&template_repacked)
        .arg(&template_archive)
        .status()
        .unwrap();
    assert!(tmpl_status.success());

    // Unpack template-repacked archive and verify updated payload
    let verify_dir = tmp.path().join("verified");
    assert!(
        rgssd_cmd()
            .args(["unpack", "-s"])
            .arg(&template_repacked)
            .arg(&verify_dir)
            .status()
            .unwrap()
            .success()
    );

    assert_eq!(
        fs::read(verify_dir.join("Data/Actors.rvdata2")).unwrap(),
        b"MODIFIED_ACTOR_DATA_LONGER_PAYLOAD"
    );
}

#[test]
fn test_rejects_path_traversal_archive() {
    let tmp = TempDir::new("traversal");
    let malicious_archive = tmp.path().join("Evil.rgss3a");

    // Build a raw RGSS3 archive containing a `../escape.txt` entry
    let seed: u32 = 0x0397_5A21;
    let xor = seed.wrapping_mul(9).wrapping_add(3);
    let evil_name = b"..\\escape.txt";
    let payload = b"owned";

    let data_offset: u32 = 8 + 4 + (16 + evil_name.len() as u32) + 16;
    let entry_key: u32 = 0x1234_5678;

    let mut bytes = Vec::new();
    bytes.extend_from_slice(b"RGSSAD\0\x03");
    bytes.extend_from_slice(&seed.to_le_bytes());

    // Entry header
    bytes.extend_from_slice(&(data_offset ^ xor).to_le_bytes());
    bytes.extend_from_slice(&((payload.len() as u32) ^ xor).to_le_bytes());
    bytes.extend_from_slice(&(entry_key ^ xor).to_le_bytes());
    bytes.extend_from_slice(&((evil_name.len() as u32) ^ xor).to_le_bytes());
    for (i, &b) in evil_name.iter().enumerate() {
        bytes.push(b ^ xor.to_le_bytes()[i & 3]);
    }

    // 16-byte terminator
    bytes.extend_from_slice(&xor.to_le_bytes());
    bytes.extend_from_slice(&0u32.to_le_bytes());
    bytes.extend_from_slice(&0u32.to_le_bytes());
    bytes.extend_from_slice(&0u32.to_le_bytes());

    // Dummy payload bytes
    bytes.extend_from_slice(payload);

    fs::write(&malicious_archive, &bytes).unwrap();

    let out_dir = tmp.path().join("safe_out");
    let res = rgssd_cmd()
        .args(["unpack"])
        .arg(&malicious_archive)
        .arg(&out_dir)
        .output()
        .unwrap();

    assert!(!res.status.success(), "expected path traversal to fail");
    let stderr = String::from_utf8_lossy(&res.stderr);
    assert!(stderr.contains("Unsafe path traversal detected"));
    assert!(!tmp.path().join("escape.txt").exists());
}
