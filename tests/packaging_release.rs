use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::AtomicBool;

use herolapse_studio::core::quick_timelapse::{
    download_ffmpeg_to, ffmpeg_release_download_url, is_ffmpeg_available, resolve_ffmpeg_binary,
};
use herolapse_studio::error::AppError;
use tempfile::TempDir;

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

// Covers: SPEC-014 AC-1
#[test]
fn ac1_windows_pe_icon_build_script_and_cargo_config() {
    let cargo_toml =
        fs::read_to_string(repo_root().join("Cargo.toml")).expect("Cargo.toml must exist");
    assert!(
        cargo_toml.contains("[target.'cfg(windows)'.build-dependencies]"),
        "Cargo.toml must declare [target.'cfg(windows)'.build-dependencies]"
    );
    assert!(
        cargo_toml.contains("winres"),
        "Cargo.toml must depend on winres for Windows PE icon embedding"
    );

    let build_rs = fs::read_to_string(repo_root().join("build.rs")).expect("build.rs must exist");
    assert!(
        build_rs.contains("assets/herolapse.ico"),
        "build.rs must reference assets/herolapse.ico"
    );
    assert!(
        build_rs.contains("WindowsResource"),
        "build.rs must configure winres::WindowsResource"
    );
}

// Covers: SPEC-014 AC-2
#[test]
fn ac2_ffmpeg_resolution_availability_and_release_url() {
    let dir_with_ffmpeg = TempDir::new().unwrap();
    let empty_dir = TempDir::new().unwrap();

    let exe_name = if cfg!(windows) {
        "ffmpeg.exe"
    } else {
        "ffmpeg"
    };
    let bundled_path = dir_with_ffmpeg.path().join(exe_name);
    fs::write(&bundled_path, b"fake-ffmpeg").unwrap();

    // Bundled discovery
    assert_eq!(
        resolve_ffmpeg_binary("ffmpeg", &[dir_with_ffmpeg.path().to_path_buf()]),
        bundled_path
    );

    // Explicit override takes precedence over search_dirs
    assert_eq!(
        resolve_ffmpeg_binary("/custom/ffmpeg", &[dir_with_ffmpeg.path().to_path_buf()]),
        PathBuf::from("/custom/ffmpeg")
    );

    // Empty search dir falls back to "ffmpeg"
    assert_eq!(
        resolve_ffmpeg_binary("ffmpeg", &[empty_dir.path().to_path_buf()]),
        PathBuf::from("ffmpeg")
    );

    // Release URL formatting (with or without leading 'v')
    let expected =
        "https://github.com/Herolapse/Herolapse-studio/releases/download/v2.0.0/ffmpeg-windows-x86_64.exe";
    assert_eq!(ffmpeg_release_download_url("2.0.0"), expected);
    assert_eq!(ffmpeg_release_download_url("v2.0.0"), expected);

    // Unavailable binary check
    assert!(!is_ffmpeg_available("nonexistent-ffmpeg-xyz", &[]));
}

// Covers: SPEC-014 AC-3
#[test]
fn ac3_download_ffmpeg_cancelled_cleans_up_files() {
    let dir = TempDir::new().unwrap();
    let dest = dir.path().join("ffmpeg.exe");
    let part = dir.path().join("ffmpeg.exe.part");
    let cancel = AtomicBool::new(true);

    let err = download_ffmpeg_to("http://127.0.0.1:1/ffmpeg.exe", &dest, &cancel).unwrap_err();
    assert!(
        matches!(err, AppError::Cancelled),
        "expected AppError::Cancelled, got {err:?}"
    );
    assert!(!dest.exists(), "destination file must not exist on cancel");
    assert!(!part.exists(), ".part file must not remain on disk");
}

// Covers: SPEC-014 AC-4
#[test]
fn ac4_linux_appimage_packaging_and_split_windows_ci_workflow() {
    let desktop_path = repo_root().join("packaging/linux/herolapse-studio.desktop");
    let desktop = fs::read_to_string(&desktop_path).expect("desktop entry must exist");
    assert!(desktop.contains("[Desktop Entry]"));
    assert!(desktop.contains("Name=Herolapse Studio"));
    assert!(desktop.contains("Exec=herolapse-studio"));
    assert!(desktop.contains("Type=Application"));

    let script_path = repo_root().join("packaging/linux/build-appimage.sh");
    assert!(script_path.is_file(), "build-appimage.sh must exist");

    if cfg!(unix) {
        let syntax = Command::new("bash")
            .arg("-n")
            .arg(&script_path)
            .output()
            .expect("bash must be available");
        assert!(
            syntax.status.success(),
            "build-appimage.sh failed bash -n: {}",
            String::from_utf8_lossy(&syntax.stderr)
        );

        let missing = Command::new("bash")
            .arg(&script_path)
            .arg("/nonexistent/herolapse-studio-bin")
            .arg("/tmp/out.AppImage")
            .output()
            .expect("bash must run script");
        assert!(
            !missing.status.success(),
            "build-appimage.sh must fail on missing binary"
        );
        assert!(
            !missing.stderr.is_empty(),
            "build-appimage.sh must write error to stderr"
        );
    }

    let ci = fs::read_to_string(repo_root().join(".github/workflows/ci.yml"))
        .expect("ci.yml must exist");
    assert!(
        ci.contains("packaging/linux/build-appimage.sh"),
        "CI must invoke packaging/linux/build-appimage.sh"
    );
    assert!(
        ci.contains("APPIMAGE_EXTRACT_AND_RUN"),
        "CI must set APPIMAGE_EXTRACT_AND_RUN"
    );
    assert!(
        ci.contains("herolapse-studio-x86_64.AppImage"),
        "CI must build and release herolapse-studio-x86_64.AppImage"
    );
    assert!(
        !ci.contains("herolapse-studio-linux-x86_64"),
        "CI must remove the raw Linux ELF release asset"
    );
    assert!(
        ci.contains("herolapse-studio-windows-x86_64.exe"),
        "CI must release herolapse-studio-windows-x86_64.exe"
    );
    assert!(
        ci.contains("ffmpeg-windows-x86_64.exe"),
        "CI must release ffmpeg-windows-x86_64.exe as a separate artifact"
    );
}
