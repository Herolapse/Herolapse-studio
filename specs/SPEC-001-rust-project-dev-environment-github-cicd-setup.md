---
id: SPEC-001
title: "Rust Project, Dev Environment & GitHub CI/CD Setup"
status: completed
depends_on: []
supersedes: null
refs: []
created_at: 2026-12-10
completed_at: 2026-12-10
test_files:
  - tests/env_setup.rs
---



# SPEC-001: Rust Project, Dev Environment & GitHub CI/CD Setup

## 1. Context & Motivation (Why)

Herolapse Studio is being rewritten from Python (CustomTkinter/OpenCV/Pillow) to Rust under Spec-Driven Development (SDD). Before any domain engine (`SPEC-002` through `SPEC-006`) or desktop GUI (`SPEC-007`) can be implemented, the repository requires a clean, deterministic Rust project skeleton, a working integration test runner in `tests/`, shared error types, a NixOS-compatible local development shell, and automated GitHub Actions CI/CD pipelines targeting both Linux and Windows.

## 2. Requirements & Behavior (What)

### 2.1 Functional Requirements

- **REQ-1 (Cargo Package & Module Layout)**: Initialize a Cargo package at the repository root (`Cargo.toml`, Rust edition `2021`) containing:
  - Library crate `herolapse_studio` at `src/lib.rs` exposing `pub mod core;` and `pub mod error;`, plus `pub fn app_info() -> AppInfo`.
  - Binary crate `herolapse-studio` at `src/main.rs` supporting `--version` (prints `<name> <version>` to `stdout` and exits with status `0` without requiring a GUI display server).
  - Integration test directory `tests/`.
- **REQ-2 (Shared Error & Result Contract)**: Provide `src/error.rs` defining `AppError` (using `thiserror`) with variants `Io(std::io::Error)`, `InvalidInput(String)`, `Cancelled`, and `ExternalTool(String)`, along with `pub type Result<T> = std::result::Result<T, AppError>;`.
- **REQ-3 (Repository Hygiene & SDD Ignore Rules)**: Provide a root `.gitignore` that excludes `/target`, `.sdd_test_checkpoint.json`, `herolapse_studio_cache.db`, `.DS_Store`, and `Thumbs.db`.
- **REQ-4 (Local NixOS Dev Shell)**: Provide a root `shell.nix` defining a `mkShell` environment with `rustc`, `cargo`, `rustfmt`, `clippy`, `pkg-config`, `ffmpeg`, and Linux graphics/windowing libraries required by `eframe`/`egui` (`libGL`, `libxkbcommon`, `wayland`, `xorg.libX11`, `xorg.libXcursor`, `xorg.libXi`, `xorg.libXrandr`), exporting `LD_LIBRARY_PATH` so `cargo test` and GUI execution work on NixOS.
- **REQ-5 (GitHub Actions CI/CD for Linux & Windows)**: Provide `.github/workflows/ci.yml` triggered on `push` to `main`, `pull_request`, and `workflow_dispatch`, containing:
  - A matrix test job on `ubuntu-latest` and `windows-latest` running `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, and `cargo test`.
  - A release build job compiling `cargo build --release` on both `ubuntu-latest` and `windows-latest` and uploading the resulting binaries (`herolapse-studio` and `herolapse-studio.exe`) via `actions/upload-artifact@v4`.
- **REQ-6 (Asset & Metadata Preservation)**: Keep `assets/herolapse.ico` and `LICENSE` intact at the repository root and set `name`, `version`, `edition`, and `license` fields in `Cargo.toml`.

### 2.2 Data Models, Schemas & Contracts

```rust
// src/lib.rs
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppInfo {
    pub name: &'static str,
    pub version: &'static str,
}

pub fn app_info() -> AppInfo;
```

```rust
// src/error.rs
#[derive(Debug, thiserror::Error)]
pub enum AppError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("Invalid input: {0}")]
    InvalidInput(String),
    #[error("Operation cancelled")]
    Cancelled,
    #[error("External tool error: {0}")]
    ExternalTool(String),
}

pub type Result<T> = std::result::Result<T, AppError>;
```

- **CLI Contract (`herolapse-studio`)**:
  - `herolapse-studio --version`: prints `herolapse-studio <CARGO_PKG_VERSION>` to `stdout`, exits `0`.
  - Any unrecognized CLI flag (e.g., `--invalid`): prints an error message to `stderr`, exits with non-zero status (`2`).

### 2.3 Edge Cases & Error Handling

- Invoking `herolapse-studio` with an unrecognized CLI flag MUST NOT panic or hang; it MUST print a descriptive error to `stderr` and exit with a non-zero exit code.
- `AppError` variants MUST format into non-empty human-readable messages via `Display`, and `std::io::Error` MUST convert automatically into `AppError::Io` via `From`.
- `.github/workflows/ci.yml` MUST be syntactically valid YAML containing both `ubuntu-latest` and `windows-latest` runners.
- `.gitignore` MUST contain `.sdd_test_checkpoint.json` and `/target` as explicit entries so SDD test locking never pollutes `git status`.

## 3. Non-Goals & Boundaries (What NOT to do)

- Do NOT implement any image scanning, EXIF parsing, SQLite cache, watermarking, renaming, video rendering, or `egui` GUI windows in this spec (those belong to `SPEC-002` through `SPEC-007`).
- Do NOT add heavy native C/C++ dependencies (e.g., `opencv` or `ffmpeg-next`).
- Do NOT delete `assets/herolapse.ico`, `LICENSE`, or any files in `specs/`.

## 4. Acceptance Criteria

- **AC-1** (covers REQ-1, REQ-6): Given the initialized Cargo project, when `app_info()` is called from an integration test, then it returns `name == "herolapse-studio"` and a non-empty semver `version` matching `CARGO_PKG_VERSION`, and `assets/herolapse.ico` and `LICENSE` exist on disk.
- **AC-2** (covers REQ-1): Given the compiled `herolapse-studio` binary, when executed with `--version`, then it exits with status code `0` and `stdout` contains `herolapse-studio` and the package version.
- **AC-3** (covers REQ-1, negative/edge case): Given the compiled `herolapse-studio` binary, when executed with an unknown argument `--unknown-flag`, then it exits with a non-zero status code and `stderr` is non-empty.
- **AC-4** (covers REQ-2): Given `AppError::InvalidInput("bad range".into())`, `AppError::Cancelled`, `AppError::ExternalTool("ffmpeg missing".into())`, and a converted `std::io::Error`, when formatted with `Display`, then each produces a non-empty descriptive message containing its payload/reason.
- **AC-5** (covers REQ-3): Given the root `.gitignore` file, when parsed line by line, then it contains entries for `/target`, `.sdd_test_checkpoint.json`, and `herolapse_studio_cache.db`.
- **AC-6** (covers REQ-4): Given the root `shell.nix` file, when inspected, then it exists and declares `rustc`, `cargo`, `ffmpeg`, and `LD_LIBRARY_PATH`.
- **AC-7** (covers REQ-5): Given `.github/workflows/ci.yml`, when inspected, then it exists, targets both `ubuntu-latest` and `windows-latest`, runs `cargo test`, `cargo clippy`, and `cargo fmt --check`, and builds/uploads release artifacts.

## 5. Verification & Test Strategy

- **Test Levels**: Integration tests in `tests/` verifying library API contracts, compiled binary CLI behavior, repository configuration files (`.gitignore`, `shell.nix`, `.github/workflows/ci.yml`), and preserved assets.
- **Target Test Files**: `tests/env_setup.rs`
- **Mocks / Fixtures Needed**: None (uses `env!("CARGO_BIN_EXE_herolapse-studio")` and repository root via `env!("CARGO_MANIFEST_DIR")`).
- **Test Runner Command**: `cargo test`
