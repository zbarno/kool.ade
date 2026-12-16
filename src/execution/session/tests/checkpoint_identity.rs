use super::*;

#[derive(Debug)]
struct CheckpointClaim(&'static str);

impl AuthorizationGenerationVerifier for CheckpointClaim {
    fn generation(&self) -> String {
        self.0.into()
    }

    fn verify(&self, generation: &str) -> Result<(), ExecutionError> {
        if generation == self.0 {
            Ok(())
        } else {
            Err(ExecutionError::new(
                ExecutionErrorKind::PolicyDenied,
                "stale claim generation",
                false,
            ))
        }
    }
}

#[test]
fn resumed_claim_generation_does_not_change_stable_checkpoint_identity() {
    let mut session = session(backend());
    let first = Arc::new(CheckpointClaim("claim-generation-one"));
    session.authorization_generation = first.generation();
    session.authorization_verifier = Some(first);
    let first_identity = session
        .verification_checkpoint_identity("cargo +1.98.1 fmt --all --check")
        .unwrap();

    let resumed = Arc::new(CheckpointClaim("claim-generation-two"));
    session.authorization_generation = resumed.generation();
    session.authorization_verifier = Some(resumed);
    let resumed_identity = session
        .verification_checkpoint_identity("cargo +1.98.1 fmt --all --check")
        .unwrap();

    assert_eq!(first_identity, resumed_identity);
    session.verify_current_authorization().unwrap();

    session.authorization_generation = "claim-generation-one".into();
    assert!(session.verify_current_authorization().is_err());
}

#[test]
fn local_pinned_rust_gate_reuse_ignores_only_destination_advance() {
    let mut session = session(backend());
    session.mode = ExecutionModeV1::Verification;
    session.destination_sha = Some("a".repeat(40));
    let command = "cargo +1.98.1 fmt --all --check";
    let original = session.verification_checkpoint_identity(command).unwrap();
    let original_reuse = session
        .verification_checkpoint_reuse_identity(command, true)
        .unwrap();

    session.destination_sha = Some("b".repeat(40));
    let advanced = session.verification_checkpoint_identity(command).unwrap();
    let advanced_reuse = session
        .verification_checkpoint_reuse_identity(command, true)
        .unwrap();

    assert_ne!(original, advanced);
    assert_eq!(original_reuse, advanced_reuse);
    assert_ne!(
        advanced_reuse,
        session
            .verification_checkpoint_reuse_identity(command, false)
            .unwrap()
    );
}

#[test]
fn destination_sensitive_scope_preserves_destination() {
    let mut session = session(backend());
    session.mode = ExecutionModeV1::Verification;
    session.destination_sha = Some("a".repeat(40));
    let command = "cargo +1.98.1 fmt --all --check";
    let original = session
        .verification_checkpoint_reuse_identity(command, false)
        .unwrap();
    session.destination_sha = Some("b".repeat(40));
    let advanced = session
        .verification_checkpoint_reuse_identity(command, false)
        .unwrap();
    assert_ne!(original, advanced);
}

#[test]
fn absent_or_malformed_destination_keeps_full_identity() {
    let mut session = session(backend());
    session.mode = ExecutionModeV1::Verification;
    let command = "cargo +1.98.1 fmt --all --check";

    session.destination_sha = None;
    let absent = session.verification_checkpoint_identity(command).unwrap();
    assert_eq!(
        session
            .verification_checkpoint_reuse_identity(command, true)
            .unwrap(),
        absent
    );

    session.destination_sha = Some("malformed-sha".into());
    let malformed = session.verification_checkpoint_identity(command).unwrap();
    assert_eq!(
        session
            .verification_checkpoint_reuse_identity(command, true)
            .unwrap(),
        malformed
    );
}
