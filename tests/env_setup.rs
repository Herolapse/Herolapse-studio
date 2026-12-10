use std::fs;
use std::path::PathBuf;
use std::process::Command;

use herolapse_studio::app_info;
use herolapse_studio::error::AppError;

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

// Covers: SPEC-001 AC-1
#[test]
fn ac1_app_info_and_preserved_assets() {
    let info = app_info();
    assert_eq!(info.name, "herolapse-studio");
    assert!(!info.version.is_empty());
    assert_eq!(info.version, env!("CARGO_PKG_VERSION"));

    let root = repo_root();
    assert!(
        root.join("assets/herolapse.ico").is_file(),
        "assets/herolapse.ico must be preserved"
    );
    assert!(root.join("LICENSE").is_file(), "LICENSE must be preserved");
}

// Covers: SPEC-001 AC-2
#[test]
fn ac2_binary_version_flag_succeeds() {
    let bin = env!("CARGO_BIN_EXE_herolapse-studio");
    let output = Command::new(bin)
        .arg("--version")
        .output()
        .expect("failed to execute herolapse-studio binary");

    assert!(
        output.status.success(),
        "expected exit 0, got {:?}, stderr: {}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains("herolapse-studio"),
        "stdout missing app name: {stdout}"
    );
    assert!(
        stdout.contains(env!("CARGO_PKG_VERSION")),
        "stdout missing version: {stdout}"
    );
}

// Covers: SPEC-001 AC-3
#[test]
fn ac3_binary_unknown_flag_exits_nonzero() {
    let bin = env!("CARGO_BIN_EXE_herolapse-studio");
    let output = Command::new(bin)
        .arg("--unknown-flag")
        .output()
        .expect("failed to execute herolapse-studio binary");

    assert!(
        !output.status.success(),
        "expected non-zero exit for unknown flag"
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        !stderr.trim().is_empty(),
        "expected non-empty stderr message for unknown flag"
    );
}

// Covers: SPEC-001 AC-4
#[test]
fn ac4_app_error_display_and_io_conversion() {
    let invalid = AppError::InvalidInput("bad range".into());
    assert!(invalid.to_string().contains("bad range"));

    let cancelled = AppError::Cancelled;
    assert!(!cancelled.to_string().trim().is_empty());

    let ext = AppError::ExternalTool("ffmpeg missing".into());
    assert!(ext.to_string().contains("ffmpeg missing"));

    let io_err: AppError = std::io::Error::new(std::io::ErrorKind::NotFound, "no such file").into();
    assert!(io_err.to_string().contains("no such file"));
}

// Covers: SPEC-001 AC-5
#[test]
fn ac5_gitignore_contains_required_entries() {
    let gitignore_path = repo_root().join(".gitignore");
    let contents = fs::read_to_string(&gitignore_path).expect(".gitignore must exist");
    let lines: Vec<&str> = contents.lines().map(str::trim).collect();

    assert!(
        lines.contains(&"/target"),
        ".gitignore must contain /target"
    );
    assert!(
        lines.contains(&".sdd_test_checkpoint.json"),
        ".gitignore must contain .sdd_test_checkpoint.json"
    );
    assert!(
        lines.contains(&"herolapse_studio_cache.db"),
        ".gitignore must contain herolapse_studio_cache.db"
    );
}

// Covers: SPEC-001 AC-6
#[test]
fn ac6_shell_nix_declares_toolchain_and_graphics_env() {
    let shell_nix = repo_root().join("shell.nix");
    let contents = fs::read_to_string(&shell_nix).expect("shell.nix must exist");

    assert!(contents.contains("rustc"), "shell.nix must declare rustc");
    assert!(contents.contains("cargo"), "shell.nix must declare cargo");
    assert!(contents.contains("ffmpeg"), "shell.nix must declare ffmpeg");
    assert!(
        contents.contains("LD_LIBRARY_PATH"),
        "shell.nix must configure LD_LIBRARY_PATH"
    );
}

// Covers: SPEC-001 AC-7
#[test]
fn ac7_github_ci_workflow_targets_linux_and_windows() {
    let ci_path = repo_root().join(".github/workflows/ci.yml");
    let contents = fs::read_to_string(&ci_path).expect(".github/workflows/ci.yml must exist");

    assert!(
        contents.contains("ubuntu-latest"),
        "CI must target ubuntu-latest"
    );
    assert!(
        contents.contains("windows-latest"),
        "CI must target windows-latest"
    );
    assert!(contents.contains("cargo test"), "CI must run cargo test");
    assert!(
        contents.contains("cargo clippy"),
        "CI must run cargo clippy"
    );
    assert!(
        contents.contains("cargo fmt --check"),
        "CI must run cargo fmt --check"
    );
    assert!(
        contents.contains("cargo build --release"),
        "CI must build release binaries"
    );
    assert!(
        contents.contains("actions/upload-artifact@v4"),
        "CI must upload release artifacts"
    );
}
