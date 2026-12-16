use super::{lower_hex, storage};
use sha2::{Digest, Sha256};
use std::path::Path;

#[derive(Clone, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Receipt {
    version: u32,
    status: String,
    fingerprint: String,
    execution_identity: String,
    output: String,
    output_sha256: String,
    integrity_sha256: String,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct ReceiptV2 {
    version: u32,
    status: String,
    fingerprint: String,
    output: String,
    output_sha256: String,
}

pub(in crate::core::implementation) struct LoadedReceipt {
    pub output: String,
    pub execution_identity: String,
}

pub(super) fn load_v4(
    dir: &Path,
    fingerprint: &str,
    expected_execution_identity: &str,
) -> Option<LoadedReceipt> {
    let receipt: Receipt = serde_json::from_slice(&read_receipt(dir, fingerprint)?).ok()?;
    (receipt.version == 4
        && receipt.status == "passed"
        && receipt.fingerprint == fingerprint
        && execution_identity_matches(&receipt.execution_identity, expected_execution_identity)
        && receipt.output_sha256 == lower_hex(&Sha256::digest(receipt.output.as_bytes()))
        && receipt.integrity_sha256 == integrity_sha256(&receipt).ok()?)
    .then_some(LoadedReceipt {
        output: receipt.output,
        execution_identity: receipt.execution_identity,
    })
}

pub(super) fn load_v2(dir: &Path, fingerprint: &str) -> Option<String> {
    let receipt: ReceiptV2 = serde_json::from_slice(&read_receipt(dir, fingerprint)?).ok()?;
    (receipt.version == 2
        && receipt.status == "passed"
        && receipt.fingerprint == fingerprint
        && receipt.output_sha256 == lower_hex(&Sha256::digest(receipt.output.as_bytes())))
    .then_some(receipt.output)
}

fn read_receipt(dir: &Path, fingerprint: &str) -> Option<Vec<u8>> {
    let key = Sha256::digest(fingerprint.as_bytes());
    let checkpoint_dir = dir.join("verification-checkpoints");
    let dir_metadata = std::fs::symlink_metadata(&checkpoint_dir).ok()?;
    if !dir_metadata.is_dir() || dir_metadata.file_type().is_symlink() {
        return None;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if dir_metadata.permissions().mode() & 0o077 != 0 {
            return None;
        }
    }
    let path = checkpoint_dir.join(format!("{}.json", lower_hex(&key)));
    let file_metadata = std::fs::symlink_metadata(&path).ok()?;
    if !file_metadata.is_file() || file_metadata.file_type().is_symlink() {
        return None;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if file_metadata.permissions().mode() & 0o077 != 0 {
            return None;
        }
    }
    std::fs::read(path).ok()
}

fn execution_identity_matches(recorded: &str, expected: &str) -> bool {
    let (Ok(mut recorded), Ok(expected)) = (
        serde_json::from_str::<serde_json::Value>(recorded),
        serde_json::from_str::<serde_json::Value>(expected),
    ) else {
        return false;
    };
    let destination_independent = expected
        .as_object()
        .is_some_and(|object| !object.contains_key("destination_sha"));
    if destination_independent {
        let Some(destination_sha) = recorded["destination_sha"].as_str() else {
            return false;
        };
        if !crate::execution::contract::is_valid_sha(destination_sha) {
            return false;
        }
        let Some(object) = recorded.as_object_mut() else {
            return false;
        };
        object.remove("destination_sha");
    }
    recorded == expected
}

#[derive(serde::Serialize)]
struct IntegrityInput<'a> {
    version: u32,
    status: &'a str,
    fingerprint: &'a str,
    execution_identity: &'a str,
    output: &'a str,
    output_sha256: &'a str,
}

fn integrity_sha256(receipt: &Receipt) -> anyhow::Result<String> {
    let input = IntegrityInput {
        version: receipt.version,
        status: &receipt.status,
        fingerprint: &receipt.fingerprint,
        execution_identity: &receipt.execution_identity,
        output: &receipt.output,
        output_sha256: &receipt.output_sha256,
    };
    Ok(lower_hex(&Sha256::digest(serde_json::to_vec(&input)?)))
}

pub(in crate::core::implementation) fn save(
    dir: &Path,
    fingerprint: String,
    execution_identity: String,
    output: String,
) -> anyhow::Result<()> {
    let key = Sha256::digest(fingerprint.as_bytes());
    let mut receipt = Receipt {
        version: 4,
        status: "passed".into(),
        fingerprint,
        execution_identity,
        output_sha256: lower_hex(&Sha256::digest(output.as_bytes())),
        output,
        integrity_sha256: String::new(),
    };
    receipt.integrity_sha256 = integrity_sha256(&receipt)?;
    storage::save(dir, &lower_hex(&key), &serde_json::to_vec(&receipt)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Receipt {
        let output = "passed".to_owned();
        let mut receipt = Receipt {
            version: 4,
            status: "passed".into(),
            fingerprint: "fingerprint".into(),
            execution_identity: serde_json::json!({
                "destination_sha": "a".repeat(40),
                "workspace": {"source_sha": "b".repeat(40)},
            })
            .to_string(),
            output_sha256: lower_hex(&Sha256::digest(output.as_bytes())),
            output,
            integrity_sha256: String::new(),
        };
        receipt.integrity_sha256 = integrity_sha256(&receipt).unwrap();
        receipt
    }

    #[test]
    fn receipt_integrity_covers_status_fingerprint_identity_and_output() {
        let original = sample();
        let checksum = integrity_sha256(&original).unwrap();
        let mut changed = original.clone();
        changed.status = "failed".into();
        assert_ne!(integrity_sha256(&changed).unwrap(), checksum);

        let mut changed = original.clone();
        changed.fingerprint.push('x');
        assert_ne!(integrity_sha256(&changed).unwrap(), checksum);

        let mut changed = original.clone();
        changed.execution_identity = changed.execution_identity.replace('a', "c");
        assert_ne!(integrity_sha256(&changed).unwrap(), checksum);

        let mut changed = original.clone();
        changed.output.push('!');
        assert_ne!(integrity_sha256(&changed).unwrap(), checksum);
    }

    #[test]
    fn destination_independent_match_requires_a_valid_recorded_destination() {
        let valid =
            serde_json::json!({"destination_sha":"a".repeat(40),"workspace":"same"}).to_string();
        assert!(execution_identity_matches(
            &valid,
            r#"{"workspace":"same"}"#
        ));

        for invalid in [
            serde_json::json!({"destination_sha":null,"workspace":"same"}).to_string(),
            serde_json::json!({"destination_sha":"bad","workspace":"same"}).to_string(),
        ] {
            assert!(!execution_identity_matches(
                &invalid,
                r#"{"workspace":"same"}"#
            ));
        }
    }
}
