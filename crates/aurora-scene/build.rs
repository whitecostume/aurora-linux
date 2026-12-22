fn main() {
    if std::env::var_os("CARGO_FEATURE_SKIA").is_none() {
        return;
    }
    skia_link::link();
}

#[path = "../skia_link.rs"]
mod skia_link;
