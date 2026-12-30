// Flatpak runtimes have their own dynamic loader and libc. Embed a static
// supervisor so the sandbox needs no host libraries or writable helper path.
use std::{env, path::PathBuf, process::Command};

fn main() {
    println!("cargo:rerun-if-changed=src/flatpak_init.rs");
    println!("cargo:rerun-if-changed=src/lifetime.rs");
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("aurora-init");
    let status = Command::new(env::var_os("RUSTC").unwrap())
        .args(["--edition=2024", "--target"])
        .arg(env::var_os("TARGET").unwrap())
        .args([
            "-Ctarget-feature=+crt-static",
            "-Copt-level=s",
            "-Cpanic=abort",
            "-Cstrip=symbols",
            "src/flatpak_init.rs",
            "-o",
        ])
        .arg(out)
        .status()
        .expect("compile Flatpak supervisor");
    assert!(
        status.success(),
        "failed to build static Flatpak supervisor"
    );
}
