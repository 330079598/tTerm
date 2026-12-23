//! Stages the pinned Windows ConPTY runtime beside Cargo's binaries.
//!
//! The bundled runtime fixes theme queries and terminal reflow on older
//! Windows versions. Binaries from `cargo run` load `conpty.dll` from the
//! profile directory, while `cargo test` executables load it from `deps`.

use std::env;
use std::path::Path;
use std::process::{Command, exit};

const PREPARE_SCRIPT: &str = "../../scripts/prepare-conpty.ps1";

fn main() {
    println!("cargo:rerun-if-changed={PREPARE_SCRIPT}");
    println!("cargo:rerun-if-env-changed=CARGO_CFG_TARGET_ARCH");

    // Only stage when building on Windows for Windows, so cross-compilation
    // and non-Windows builds never try to run PowerShell.
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") || !cfg!(windows) {
        return;
    }
    if let Err(error) = stage_conpty() {
        eprintln!("error: {error}");
        exit(1);
    }
}

/// Copies `conpty.dll` and `OpenConsole.exe` next to the profile and test
/// executables.
fn stage_conpty() -> Result<(), String> {
    let out_dir = env::var("OUT_DIR").map_err(|_| "OUT_DIR is not set".to_string())?;
    let profile_dir = Path::new(&out_dir)
        .ancestors()
        .nth(3)
        .ok_or_else(|| format!("cannot locate Cargo's profile directory above {out_dir}"))?;
    let target_arch = env::var("CARGO_CFG_TARGET_ARCH")
        .map_err(|_| "CARGO_CFG_TARGET_ARCH is not set".to_string())?;
    let architecture = conpty_architecture(&target_arch)?;

    // Run the script twice because its `-TestDirectory` argument takes one
    // directory. The second run reuses the cached archive and skips unchanged
    // files, and this build script is its only Cargo caller, so there is no
    // concurrent writer.
    for directory in [profile_dir.to_path_buf(), profile_dir.join("deps")] {
        run_prepare_script(architecture, &directory)?;
    }
    Ok(())
}

/// Maps a Rust target architecture name to the package architecture the
/// ConPTY script accepts.
fn conpty_architecture(target_arch: &str) -> Result<&'static str, String> {
    match target_arch {
        "x86_64" => Ok("x86_64"),
        "aarch64" => Ok("aarch64"),
        "x86" => Ok("x86"),
        other => Err(format!(
            "ConPTY is not available for the Windows architecture '{other}'"
        )),
    }
}

/// Runs the ConPTY staging script for one destination directory.
fn run_prepare_script(architecture: &str, test_directory: &Path) -> Result<(), String> {
    let status = Command::new("powershell.exe")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-File",
            PREPARE_SCRIPT,
            "-Architecture",
            architecture,
            "-TestDirectory",
        ])
        .arg(test_directory)
        .status()
        .map_err(|error| format!("failed to run {PREPARE_SCRIPT}: {error}"))?;
    if !status.success() {
        return Err(format!(
            "{PREPARE_SCRIPT} failed for {}; check the ConPTY download or cache error above",
            test_directory.display()
        ));
    }
    Ok(())
}
