fn main() {
    aurora_i18n_build::generate("installer", "../../i18n")
        .expect("generate installer i18n bindings");
    skia_link::link();
}

#[path = "../skia_link.rs"]
mod skia_link;
