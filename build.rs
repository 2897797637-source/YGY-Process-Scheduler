// Compiles assets/ygy.rc into a .res and hands it to the MSVC linker so the
// release exe carries the YGY icon and version information (Explorer, taskbar,
// Alt-Tab, file properties). No third-party crates required: uses the rc.exe
// that ships with the Windows SDK / Visual Studio Build Tools.
use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;

fn find_rc() -> Option<PathBuf> {
    if let Ok(p) = env::var("YGY_RC_EXE") {
        let p = PathBuf::from(p);
        if p.is_file() {
            return Some(p);
        }
    }
    if let Ok(paths) = env::var("PATH") {
        for dir in env::split_paths(&paths) {
            let cand = dir.join("rc.exe");
            if cand.is_file() {
                return Some(cand);
            }
        }
    }
    // Windows Kits: <root>\Windows Kits\10\bin\<version>\x64\rc.exe (pick newest)
    for root in ["ProgramFiles(x86)", "ProgramFiles"] {
        if let Ok(pf) = env::var(root) {
            let kits = PathBuf::from(pf).join("Windows Kits").join("10").join("bin");
            let mut best: Option<(Vec<u64>, PathBuf)> = None;
            if let Ok(rd) = std::fs::read_dir(&kits) {
                for ent in rd.flatten() {
                    let cand = ent.path().join("x64").join("rc.exe");
                    if cand.is_file() {
                        let ver: Vec<u64> = ent
                            .file_name()
                            .to_string_lossy()
                            .split('.')
                            .filter_map(|s| s.parse().ok())
                            .collect();
                        if best.as_ref().map_or(true, |(v, _)| ver > *v) {
                            best = Some((ver, cand));
                        }
                    }
                }
            }
            if let Some((_, p)) = best {
                return Some(p);
            }
        }
    }
    None
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets/ygy.rc");
    println!("cargo:rerun-if-changed=assets/ygy-icon.ico");

    let target_os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if target_os != "windows" {
        return;
    }
    let manifest = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let rc_file = manifest.join("assets").join("ygy.rc");
    if !rc_file.is_file() {
        println!("cargo:warning=assets/ygy.rc not found; exe built without icon");
        return;
    }
    let Some(rc) = find_rc() else {
        println!("cargo:warning=rc.exe not found (Windows SDK); exe built without icon. Set YGY_RC_EXE to override.");
        return;
    };
    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap());
    let res_file = out_dir.join("ygy.res");
    let status = Command::new(&rc)
        .arg("/nologo")
        .arg("/fo")
        .arg(&res_file)
        .arg(&rc_file)
        .current_dir(&manifest)
        .status();
    match status {
        Ok(s) if s.success() && res_file.is_file() => {
            println!("cargo:rustc-link-arg-bins={}", res_file.display());
        }
        other => {
            println!("cargo:warning=rc.exe failed ({:?}); exe built without icon", other);
        }
    }
    let _ = Path::new(".");
}
