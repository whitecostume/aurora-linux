use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-env-changed=AURORA_SKIA_SHARED_DIR");
    println!("cargo:rerun-if-env-changed=AURORA_SKIA_RPATH");
    println!("cargo:rerun-if-env-changed=AURORA_SKIA_STATIC");

    if std::env::var_os("CARGO_FEATURE_SKIA").is_none() {
        return;
    }
    if std::env::var("AURORA_SKIA_STATIC").as_deref() == Ok("1") {
        return;
    }

    let dir = match std::env::var_os("AURORA_SKIA_SHARED_DIR") {
        Some(path) => PathBuf::from(path),
        None => PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../out/skia-shared"),
    };
    let so = dir.join("libaurora-skia.so");
    assert!(
        so.exists(),
        "missing {}: run `just skia-fetch && bash scripts/skia.sh ensure-shared` first",
        so.display()
    );
    let canonical = std::fs::canonicalize(&dir).unwrap_or(dir);
    let rpath = std::env::var("AURORA_SKIA_RPATH")
        .unwrap_or_else(|_| canonical.to_string_lossy().into_owned());

    println!("cargo:rustc-link-search=native={}", canonical.display());
    println!("cargo:rustc-link-lib=dylib=aurora-skia");
    println!("cargo:rustc-link-arg=-Wl,-rpath,{rpath}");
}
