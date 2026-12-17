use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum AppOwnedFullSuiteGate {
    NextestLockedAllTargets,
    NextestLockedOfflineAllTargets,
    RustDocLocked,
    RustDocLockedOffline,
    ClippyLockedAllTargets,
    ClippyLockedOfflineAllTargets,
    ClippyLockedAllTargetsOffline,
}

impl AppOwnedFullSuiteGate {
    pub(crate) fn from_command(command: &str) -> Option<Self> {
        Some(match command {
            "cargo +1.98.1 nextest run --locked --all-targets --no-fail-fast" => {
                Self::NextestLockedAllTargets
            }
            "cargo +1.98.1 nextest run --locked --offline --all-targets --no-fail-fast" => {
                Self::NextestLockedOfflineAllTargets
            }
            "cargo +1.98.1 test --locked --doc" => Self::RustDocLocked,
            "cargo +1.98.1 test --locked --offline --doc" => Self::RustDocLockedOffline,
            "cargo +1.98.1 clippy --locked --all-targets -- -D warnings" => {
                Self::ClippyLockedAllTargets
            }
            "cargo +1.98.1 clippy --locked --offline --all-targets -- -D warnings" => {
                Self::ClippyLockedOfflineAllTargets
            }
            "cargo +1.98.1 clippy --locked --all-targets --offline -- -D warnings" => {
                Self::ClippyLockedAllTargetsOffline
            }
            _ => return None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::AppOwnedFullSuiteGate;

    #[test]
    fn recognizes_only_exact_canonical_full_suite_commands() {
        for (command, expected) in [
            (
                "cargo +1.98.1 nextest run --locked --all-targets --no-fail-fast",
                AppOwnedFullSuiteGate::NextestLockedAllTargets,
            ),
            (
                "cargo +1.98.1 nextest run --locked --offline --all-targets --no-fail-fast",
                AppOwnedFullSuiteGate::NextestLockedOfflineAllTargets,
            ),
            (
                "cargo +1.98.1 test --locked --doc",
                AppOwnedFullSuiteGate::RustDocLocked,
            ),
            (
                "cargo +1.98.1 test --locked --offline --doc",
                AppOwnedFullSuiteGate::RustDocLockedOffline,
            ),
            (
                "cargo +1.98.1 clippy --locked --all-targets -- -D warnings",
                AppOwnedFullSuiteGate::ClippyLockedAllTargets,
            ),
            (
                "cargo +1.98.1 clippy --locked --offline --all-targets -- -D warnings",
                AppOwnedFullSuiteGate::ClippyLockedOfflineAllTargets,
            ),
            (
                "cargo +1.98.1 clippy --locked --all-targets --offline -- -D warnings",
                AppOwnedFullSuiteGate::ClippyLockedAllTargetsOffline,
            ),
        ] {
            assert_eq!(AppOwnedFullSuiteGate::from_command(command), Some(expected));
        }
        assert!(AppOwnedFullSuiteGate::from_command("cargo test --all-targets").is_none());
        assert!(
            AppOwnedFullSuiteGate::from_command(
                "echo cargo +1.98.1 nextest run --locked --all-targets --no-fail-fast"
            )
            .is_none()
        );
    }
}
