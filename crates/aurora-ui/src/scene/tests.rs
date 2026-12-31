use super::*;

#[test]
fn present_backend_parses_known_values() {
    assert_eq!(PresentBackend::parse("auto"), Some(PresentBackend::Auto));
    assert_eq!(PresentBackend::parse(""), Some(PresentBackend::Auto));
    assert_eq!(PresentBackend::parse("egl"), Some(PresentBackend::ForceEgl));
    assert_eq!(PresentBackend::parse("GPU"), Some(PresentBackend::ForceEgl));
    assert_eq!(PresentBackend::parse("shm"), Some(PresentBackend::ForceShm));
    assert_eq!(
        PresentBackend::parse("raster"),
        Some(PresentBackend::ForceShm)
    );
    assert_eq!(PresentBackend::parse("unknown"), None);
}
