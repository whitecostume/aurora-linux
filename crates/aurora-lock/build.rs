//! Feature-unification shim.
//!
//! `pam-sys` runs bindgen 0.69 at build time. The screen-cast helper's
//! `pipewire-sys` enables bindgen 0.72's `runtime` feature, which unifies
//! `clang-sys/runtime` for the 0.69 generation too. bindgen 0.69 then has to
//! load libclang dynamically, but only does so when its own `runtime` feature
//! is on. The `build-dependencies` entry in Cargo.toml turns it on; referencing
//! the crate here keeps Cargo from warning that the dependency is unused.
fn main() {
    let _ = bindgen::Builder::default;
    aurora_i18n_build::generate("lock", "../../i18n").expect("generate lock i18n bindings");
    skia_link::link();
}

#[path = "../skia_link.rs"]
mod skia_link;
