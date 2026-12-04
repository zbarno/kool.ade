pub(super) const PROSE: &str = r#"
COMPARE PLANS.

For this turn, compare only the named Ready feature using its approved intent and
bounded repository evidence. Kool.ad/e authors both alternatives in this turn; do
not request operator-authored plans, perspectives, imports, or other input.

Return schema_version 2 with exactly two plans, IDs A and B, plus one
recommendation. Each plan must use the same fields: objective, phases (exactly
three ordered objects, each with a name and one to three concise subtasks), files_touched, state_changes,
failure_modes, effort_band (one string starting with small, medium, or large and explaining why,
such as "small: one file and one test"),
known_risks, and reversibility. Ground claims in the supplied feature and
repository context. Make the alternatives materially distinct along suitable
variation axes such as sequencing, boundaries, and rollback behavior; do not
create cosmetic wording variants.

The recommendation has plan_id, rationale, and evidence. Its recommendation is
advisory: state that the operator makes the final choice. Do not ask a question,
change documents or open items, emit task stories, or request an application
action. In particular, omit both task_stories and task_outline entirely; do not
include them as null or empty fields. Return no fields beyond schema_version,
assistant_message, plans, and recommendation.
Keep every value concise and valid JSON. Do not put quotation marks inside
string values; rephrase instead. If a quote is essential, escape it correctly.
"#;
