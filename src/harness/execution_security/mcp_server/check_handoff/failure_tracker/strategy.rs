use sha2::Digest;

pub(in super::super::super) fn digest(strategy: &str) -> Option<[u8; 32]> {
    safe_strategy(strategy).then(|| sha2::Sha256::digest(strategy.as_bytes()).into())
}

pub(super) fn changes(previous: Option<[u8; 32]>, current: Option<[u8; 32]>) -> bool {
    current.is_some() && current != previous
}

fn safe_strategy(strategy: &str) -> bool {
    !strategy.is_empty()
        && strategy.len() <= 256
        && strategy.trim() == strategy
        && strategy.is_ascii()
        && strategy.bytes().all(|byte| (b' '..=b'~').contains(&byte))
        && crate::harness::safe_activity_text(strategy) == strategy
}
