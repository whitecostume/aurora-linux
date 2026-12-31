// Flatpak runtimes have their own dynamic loader and libc. Embed a static
// supervisor so the sandbox needs no host libraries or writable helper path.
use std::{env, path::PathBuf, process::Command};

fn main() {
    for (source, output, flags) in [
        ("x11_capture.c", "x11-capture.so", &["-shared", "-ldl"][..]),
        ("capture_io.c", "capture-io.so", &["-shared"][..]),
        ("capture_io.c", "grim", &["-DCAPTURE_CLI"][..]),
    ] {
        println!("cargo:rerun-if-changed=src/{source}");
        let mut pkg = Command::new("pkg-config");
        pkg.args(["--cflags", "x11", "xext"]);
        if source == "capture_io.c" {
            pkg.args(["--libs", "gio-unix-2.0", "libpng"]);
        }
        let deps = pkg.output().expect("pkg-config");
        assert!(
            deps.status.success(),
            "{}",
            String::from_utf8_lossy(&deps.stderr)
        );
        let status = Command::new("cc")
            .args(["-O2", "-fPIC", "-Wall", "-Werror", "-Wl,-z,relro,-z,now"])
            .arg(format!("src/{source}"))
            .args(flags)
            .args(String::from_utf8_lossy(&deps.stdout).split_whitespace())
            .arg("-o")
            .arg(PathBuf::from(env::var_os("OUT_DIR").unwrap()).join(output))
            .status()
            .expect("compile capture compatibility helpers");
        assert!(status.success(), "building {output} failed");
    }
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
