use serde::{Deserialize, Serialize};

/// Substages keep the existing "downloading" phase busy for older clients.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "stage", rename_all = "snake_case")]
pub enum Download {
    Verifying,
    Preparing,
    Pulling { bytes: u64, total: u64 },
    Deploying,
}

impl Download {
    // bootc 1.17.6 progress-v0: bytesTotal already excludes cached layers.
    // Ignore human-readable output, individual subtasks and future events.
    pub(super) fn parse(line: &[u8]) -> Option<Self> {
        let event: serde_json::Value = serde_json::from_slice(line).ok()?;
        match (event["type"].as_str()?, event["task"].as_str()?) {
            ("ProgressBytes", "pulling") => Some(Self::Pulling {
                bytes: event["bytes"].as_u64()?,
                total: event["bytesTotal"].as_u64()?,
            }),
            ("ProgressSteps", "importing" | "staging") => Some(Self::Deploying),
            ("ProgressSteps", "pulling") => Some(Self::Preparing),
            _ => None,
        }
    }

    pub(super) fn fraction(self) -> f64 {
        match self {
            Self::Pulling { bytes, total } if total > 0 => bytes.min(total) as f64 / total as f64,
            _ => 0.0,
        }
    }

    pub(super) fn message(self) -> &'static str {
        match self {
            Self::Verifying => "Verifying image signature",
            Self::Preparing => "Preparing download",
            Self::Pulling { .. } => "Downloading image layers",
            Self::Deploying => "Deploying system",
        }
    }
}

#[cfg(test)]
mod tests {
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
}
