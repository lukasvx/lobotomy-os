//! Build script to embed the Windows application icon into `lobotomy-os.exe`.
//!
//! Supports both GNU (`windres`) and MSVC (`rc.exe` from the Windows 10/11 SDK)
//! toolchains without requiring external build-dependency crates.

use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=assets/lobotomy-os.rc");
    println!("cargo:rerun-if-changed=assets/icon.ico");

    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap());
    let rc_path = manifest_dir.join("assets").join("lobotomy-os.rc");
    let target_env = env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();

    if target_env == "gnu" {
        let out_obj = out_dir.join("lobotomy-os-res.o");
        let status = Command::new("windres")
            .arg(&rc_path)
            .arg("-O")
            .arg("coff")
            .arg("-o")
            .arg(&out_obj)
            .status();

        match status {
            Ok(s) if s.success() => {
                println!("cargo:rustc-link-arg-bin=lobotomy-os={}", out_obj.display());
            }
            Ok(s) => {
                println!(
                    "cargo:warning=windres exited with status {s}; skipping .exe icon embedding."
                );
            }
            Err(err) => {
                println!(
                    "cargo:warning=windres not available ({err}); skipping .exe icon embedding."
                );
            }
        }
    } else if target_env == "msvc" {
        let Some(rc_exe) = find_msvc_rc_exe() else {
            println!("cargo:warning=rc.exe not found; skipping .exe icon embedding.");
            return;
        };

        let out_res = out_dir.join("lobotomy-os.res");
        let status = Command::new(rc_exe)
            .arg("/nologo")
            .arg("/fo")
            .arg(&out_res)
            .arg(&rc_path)
            .status();

        match status {
            Ok(s) if s.success() => {
                println!("cargo:rustc-link-arg-bin=lobotomy-os={}", out_res.display());
            }
            Ok(s) => {
                println!(
                    "cargo:warning=rc.exe exited with status {s}; skipping .exe icon embedding."
                );
            }
            Err(err) => {
                println!("cargo:warning=Failed to invoke rc.exe ({err}); skipping icon.");
            }
        }
    }
}

fn find_msvc_rc_exe() -> Option<PathBuf> {
    if Command::new("rc.exe").arg("/?").output().is_ok() {
        return Some(PathBuf::from("rc.exe"));
    }

    let arch = match env::var("CARGO_CFG_TARGET_ARCH").as_deref() {
        Ok("x86") => "x86",
        Ok("aarch64") => "arm64",
        _ => "x64",
    };

    let kits_bin = Path::new(r"C:\Program Files (x86)\Windows Kits\10\bin");
    let entries = std::fs::read_dir(kits_bin).ok()?;
    let mut candidates: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path().join(arch).join("rc.exe"))
        .filter(|p| p.is_file())
        .collect();
    candidates.sort();
    candidates.pop()
}
