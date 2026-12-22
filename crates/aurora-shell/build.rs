fn main() {
    aurora_i18n_build::generate("shell", "../../i18n").expect("generate shell i18n bindings");
    skia_link::link();
}

#[path = "../skia_link.rs"]
mod skia_link;
