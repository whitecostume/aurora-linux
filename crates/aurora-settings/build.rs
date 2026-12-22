fn main() {
    aurora_i18n_build::generate("settings", "../../i18n").expect("generate settings i18n bindings");
    skia_link::link();
}

#[path = "../skia_link.rs"]
mod skia_link;
