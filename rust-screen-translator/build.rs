use std::env;
use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=assets/lnttran.ico");
    println!("cargo:rerun-if-changed=assets/lnttran.rc");

    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap());
    let rc_file = manifest_dir.join("assets").join("lnttran.rc");
    let res_file = out_dir.join("lnttran.res");

    if let Some(rc_exe) = find_rc_exe() {
        let status = Command::new(&rc_exe)
            .args(["/nologo", "/fo"])
            .arg(&res_file)
            .arg(&rc_file)
            .status();

        if matches!(status, Ok(s) if s.success()) && res_file.exists() {
            println!("cargo:rustc-link-arg-bins={}", res_file.display());
        }
    }
}

fn find_rc_exe() -> Option<PathBuf> {
    if Command::new("rc.exe").arg("/?").output().is_ok() {
        return Some(PathBuf::from("rc.exe"));
    }
    let kits = PathBuf::from(r"C:\Program Files (x86)\Windows Kits\10\bin");
    let entries = std::fs::read_dir(kits).ok()?;
    let mut versions: Vec<PathBuf> = entries
        .filter_map(|e| e.ok().map(|x| x.path()))
        .filter(|p| p.join("x64").join("rc.exe").is_file())
        .collect();
    versions.sort();
    versions.pop().map(|p| p.join("x64").join("rc.exe"))
}
