use std::path::PathBuf;

fn main() {
    aurora_i18n_build::generate("shell", "../../i18n").expect("generate shell i18n bindings");

    println!("cargo:rerun-if-env-changed=AURORA_SKIA_SHARED_DIR");
    println!("cargo:rerun-if-env-changed=AURORA_SKIA_RPATH");
    println!("cargo:rerun-if-env-changed=AURORA_SKIA_STATIC");

    if std::env::var("AURORA_SKIA_STATIC").as_deref() == Ok("1") {
        return;
    }

    let dir = match std::env::var_os("AURORA_SKIA_SHARED_DIR") {
        Some(path) => PathBuf::from(path),
        None => PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../out/skia-shared"),
    };
    let canonical = std::fs::canonicalize(&dir).unwrap_or(dir);
    let rpath = std::env::var("AURORA_SKIA_RPATH")
        .unwrap_or_else(|_| canonical.to_string_lossy().into_owned());

    println!("cargo:rustc-link-arg=-Wl,-rpath,{rpath}");
}
