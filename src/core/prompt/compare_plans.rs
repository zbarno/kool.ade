pub(super) const PROSE: &str = r#"
COMPARE PLANS.

For this turn, compare only the named Ready feature using its approved intent and
bounded repository evidence. Kool.ad/e authors both alternatives in this turn; do
not request operator-authored plans, perspectives, imports, or other input.

Return schema_version 2 with exactly two plans, IDs A and B, plus one
recommendation. Each plan has exactly these fields:
- id and objective are strings.
- phases is an array of exactly three ordered objects, each with a name and
  an array of one to three concise subtasks.
- files_touched, state_changes, failure_modes, and known_risks are arrays of strings.
- effort_band is one string containing both the band (small, medium, or large)
  and its justification, for example "small - one module and its tests".
- reversibility is a string.

Ground claims in the supplied feature and repository context. Make the alternatives materially distinct along suitable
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
