use sha2::Digest as _;

pub(super) fn validate_instructions(instructions: &[String]) -> anyhow::Result<()> {
    crate::core::lifecycle::CorrectivePlanItemV1::direction_text(instructions)?;
    Ok(())
}

pub(super) fn decision_text(instructions: &[String]) -> String {
    crate::core::lifecycle::CorrectivePlanItemV1::direction_text(instructions)
        .expect("validated corrective checklist")
}

pub(super) fn hash(bytes: &[u8]) -> String {
    format!("{:x}", sha2::Sha256::digest(bytes))
}
