use std::{env, path::PathBuf, process::Command};

fn main() {
    println!("cargo:rerun-if-changed=assets/app.rc");
    println!("cargo:rerun-if-changed=assets/cropee.ico");
    let res = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("cropee.res");
    let status = Command::new("rc.exe")
        .args(["/nologo", "/fo"])
        .arg(&res)
        .arg("assets/app.rc")
        .status()
        .expect("Run from an x64 VS developer prompt with the Windows SDK");
    assert!(status.success(), "Resource compilation failed");
    println!("cargo:rustc-link-arg={}", res.display());
}
