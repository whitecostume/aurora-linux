use super::*;

const SEED: &str = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";

fn signed(payload: &[u8], name: &str) -> (String, String, String) {
    let digest = sha256_bytes(payload);
    let (signature, public_key) = sign_binary(SEED, name, &digest).unwrap();
    (digest, signature, public_key)
}

#[test]
fn a_signed_digest_verifies_and_a_tampered_binary_does_not() {
    let payload = b"the shell binary";
    let (digest, signature, public_key) = signed(payload, "aurora-shell");
    assert_eq!(
        SignedBinary::parse(&format!("{digest} {signature}")).unwrap(),
        SignedBinary {
            sha256: digest.clone(),
            signature: signature.clone()
        }
    );
    verify_signed(&public_key, "aurora-shell", &digest, &signature).unwrap();

    // The digest of different content no longer matches what was signed.
    let other = sha256_bytes(b"a replaced shell binary");
    assert!(verify_signed(&public_key, "aurora-shell", &other, &signature).is_err());
}

#[test]
fn a_signature_is_bound_to_the_binary_name() {
    let (digest, signature, public_key) = signed(b"payload", "aurora-shell");
    assert!(verify_signed(&public_key, "aurora-shell", &digest, &signature).is_ok());
    assert!(
        verify_signed(&public_key, "aurora-lock", &digest, &signature).is_err(),
        "a signature must not be reusable for another trusted component"
    );
}

#[test]
fn malformed_manifests_are_rejected() {
    assert!(SignedBinary::parse("").is_err());
    assert!(SignedBinary::parse("only-one-field").is_err());
    assert!(SignedBinary::parse("aa bb cc").is_err());
    assert!(SignedBinary::parse(&format!("{} {}", "0".repeat(63), "1".repeat(128))).is_err());
    assert!(SignedBinary::parse(&format!("{} {}", "0".repeat(64), "1".repeat(127))).is_err());
    assert!(SignedBinary::parse(&format!("{} {}", "z".repeat(64), "1".repeat(128))).is_err());
}

#[test]
fn the_manifest_round_trips() {
    let manifest = SignedBinary {
        sha256: "a".repeat(64),
        signature: "b".repeat(128),
    };
    assert_eq!(SignedBinary::parse(&manifest.render()).unwrap(), manifest);
}
