fn main() {
    aurora_i18n_build::generate("term", "../../i18n").expect("generate term i18n bindings");
    skia_link::link();
}

#[path = "../skia_link.rs"]
mod skia_link;
