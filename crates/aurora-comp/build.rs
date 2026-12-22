fn main() {
    aurora_i18n_build::generate("comp", "../../i18n").expect("generate comp i18n bindings");
    skia_link::link();
}

#[path = "../skia_link.rs"]
mod skia_link;
