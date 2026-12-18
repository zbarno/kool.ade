use super::*;

#[path = "qa_correction/bounded.rs"]
pub(crate) mod bounded;
#[path = "qa_correction/one_shot.rs"]
mod one_shot;
#[path = "qa_correction/support.rs"]
mod support;

use support::{authorization, claim_and_begin_repair, exhausted_incomplete_desktop_task};
