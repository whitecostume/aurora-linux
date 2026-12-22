fn main() {
    aurora_i18n_build::generate("calendar", "../../i18n").expect("generate calendar i18n bindings");
    skia_link::link();
}

#[path = "../skia_link.rs"]
mod skia_link;
