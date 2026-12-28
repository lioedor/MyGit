use std::env;
use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=assets/mygit.ico");
    println!("cargo:rerun-if-changed=assets/mygit.rc");

    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap());
    let rc_file = manifest_dir.join("assets").join("mygit.rc");
    let res_file = out_dir.join("mygit.res");

    if !rc_file.exists() {
        return;
    }

    let status = Command::new("rc.exe")
        .arg("/nologo")
        .arg(format!("/fo{}", res_file.display()))
        .arg(&rc_file)
        .status();

    match status {
        Ok(s) if s.success() => {
            println!("cargo:rustc-link-arg={}", res_file.display());
        }
        _ => {
            println!("cargo:warning=rc.exe unavailable; skipping Windows icon resource embedding");
        }
    }
}
