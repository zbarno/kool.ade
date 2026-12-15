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
