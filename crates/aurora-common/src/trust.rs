//! Ed25519 trust data for system binaries.
//!
//! The compositor's capability gates identify a peer by its executable path
//! and its cgroup. Both are cheap but path-only trust means "anything at this
//! path is the shell". A trust file pins the *content* as well:
//!
//! ```text
//! <sha256 hex>
//! <ed25519 signature hex>
//! ```
//!
//! The signature is over a versioned, name-bound message
//! (`aurora-trust-v1\n<name>\n<sha256>\n`), so a signature cannot be moved
//! from one binary to another. Verification reads the candidate file, hashes
//! it and compares the digest. The signing key never ships in the image.

use std::fs;
use std::io::{self, Read};
use std::path::Path;

use anyhow::{Context, Result, bail};
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use sha2::{Digest, Sha256};

/// Domain separator for binary trust signatures.
pub const TRUST_CONTEXT: &str = "aurora-trust-v1";

/// SHA-256 of a byte slice, lowercase hex.
pub fn sha256_bytes(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

/// SHA-256 of a file's contents, streamed so a large binary never has to be
/// held in memory.
pub fn sha256_file(path: &Path) -> io::Result<String> {
    let mut file = fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(hex::encode(hasher.finalize()))
}

/// The exact bytes an Ed25519 signature covers.
pub fn trust_message(name: &str, sha256_hex: &str) -> Vec<u8> {
    format!("{TRUST_CONTEXT}\n{name}\n{sha256_hex}\n").into_bytes()
}

/// Sign `(name, sha256)` with a 32-byte Ed25519 seed.
///
/// Returns `(signature hex, public key hex)`. The seed must never be shipped
/// in the image; the build signs the binaries it installs.
pub fn sign_binary(seed_hex: &str, name: &str, sha256_hex: &str) -> Result<(String, String)> {
    let seed: [u8; 32] = hex::decode(seed_hex.trim())
        .context("trust signing key is not valid hex")?
        .try_into()
        .map_err(|_| anyhow::anyhow!("trust signing key must be a 32-byte seed"))?;
    let signing = SigningKey::from_bytes(&seed);
    let signature = signing.sign(&trust_message(name, sha256_hex));
    Ok((
        hex::encode(signature.to_bytes()),
        hex::encode(signing.verifying_key().to_bytes()),
    ))
}

pub fn valid_public_key(text: &str) -> bool {
    hex::decode(text.trim())
        .ok()
        .and_then(|bytes| <[u8; 32]>::try_from(bytes).ok())
        .and_then(|key| VerifyingKey::from_bytes(&key).ok())
        .is_some_and(|key| !key.is_weak())
}

/// Verify a trust manifest against a public key without touching the binary.
pub fn verify_signed(
    public_key_hex: &str,
    name: &str,
    sha256_hex: &str,
    signature_hex: &str,
) -> Result<()> {
    let key: [u8; 32] = hex::decode(public_key_hex.trim())
        .context("trust public key is not valid hex")?
        .try_into()
        .map_err(|_| anyhow::anyhow!("trust public key must be 32 bytes"))?;
    let verifying = VerifyingKey::from_bytes(&key).context("invalid trust public key")?;
    let signature: [u8; 64] = hex::decode(signature_hex.trim())
        .context("trust signature is not valid hex")?
        .try_into()
        .map_err(|_| anyhow::anyhow!("trust signature must be 64 bytes"))?;
    verifying
        .verify_strict(
            &trust_message(name, sha256_hex),
            &Signature::from_bytes(&signature),
        )
        .context("trust signature does not match this binary name and digest")
}

/// One `<name>.trust` file: a signed digest.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SignedBinary {
    pub sha256: String,
    pub signature: String,
}

impl SignedBinary {
    /// Parse the two-line manifest format (any whitespace separates the
    /// fields, so a trailing newline is fine).
    pub fn parse(text: &str) -> Result<Self> {
        let mut fields = text.split_whitespace();
        let sha256 = fields
            .next()
            .context("trust manifest is missing the sha256 field")?;
        let signature = fields
            .next()
            .context("trust manifest is missing the signature field")?;
        if fields.next().is_some() {
            bail!("trust manifest has more than two fields");
        }
        if sha256.len() != 64 || !sha256.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            bail!("trust manifest sha256 is not 64 hex characters");
        }
        if signature.len() != 128 || !signature.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            bail!("trust manifest signature is not 128 hex characters");
        }
        Ok(Self {
            sha256: sha256.to_ascii_lowercase(),
            signature: signature.to_ascii_lowercase(),
        })
    }

    pub fn read(path: &Path) -> Result<Self> {
        let text = fs::read_to_string(path)
            .with_context(|| format!("reading trust manifest {}", path.display()))?;
        Self::parse(&text)
    }

    pub fn render(&self) -> String {
        format!("{}\n{}\n", self.sha256, self.signature)
    }

    /// Check the signature and the digest of a candidate file.
    pub fn verify_binary(&self, public_key_hex: &str, name: &str, binary: &Path) -> Result<()> {
        verify_signed(public_key_hex, name, &self.sha256, &self.signature)?;
        let actual = sha256_file(binary)
            .with_context(|| format!("hashing trusted binary {}", binary.display()))?;
        if actual != self.sha256 {
            bail!(
                "trusted binary {} has digest {actual}, expected {}",
                binary.display(),
                self.sha256
            );
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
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
}
