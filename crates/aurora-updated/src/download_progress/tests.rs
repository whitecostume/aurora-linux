use super::*;

#[test]
fn pull_counts_only_missing_bytes_even_with_one_large_layer() {
    let event = Download::parse(br#"{"type":"ProgressBytes","task":"pulling","stepsCached":65,"bytesCached":9000000000,"bytes":1565245334,"bytesTotal":3130490669}"#).unwrap();
    assert!((event.fraction() - 0.5).abs() < 1e-9);
    assert_eq!(
        Download::Pulling {
            bytes: 12,
            total: 0
        }
        .fraction(),
        0.0
    );
    assert_eq!(
        Download::Pulling {
            bytes: 12,
            total: 10
        }
        .fraction(),
        1.0
    );
    assert_eq!(Download::parse(b"Layers needed: 1 (3.1 GB)"), None);
    assert_eq!(
        Download::parse(br#"{"type":"ProgressSteps","task":"importing"}"#),
        Some(Download::Deploying)
    );
    assert_eq!(
        Download::parse(br#"{"type":"ProgressSteps","task":"staging"}"#),
        Some(Download::Deploying)
    );
}
