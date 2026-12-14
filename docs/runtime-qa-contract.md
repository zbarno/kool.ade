# Runtime QA records and gate

## Desktop executable input and evidence output limits

This applies only to an isolated Linux desktop app with one approved startup
ELF and no fixtures or workflow subject. The controller can stage that
receipt-verified ELF offline as container input up to 384 MiB. An existing
higher request budget remains honored up to 512 MiB. Scenario synthesis sends
only receipt-verified size and SHA-256 metadata to the model, never executable
bytes. The input allowance is separate from the existing 64 MiB report and
screenshot output evidence limits.

Runtime QA records are versioned and bound to one task, approved specification,
source SHA, execution session, platform, and bounded driver profile. A request
names every approved requirement and acceptance criterion. Scenario sets must
cover every requirement and stay within the requested scenario/action limits.

The evidence manifest records the exact run and source identity, driver and
build hashes, platform/display metadata, action trace, screenshots, assertions,
logs, crashes, browser diagnostics, and retention policy. Screenshot paths are
run-scoped. Findings cite reproducible steps and available evidence. A result
cannot pass with skipped or blocked cases, unobserved requirements, blocking
findings, missing screenshots, or failed/untested assertions. The result must
also come from a reviewer run and session distinct from the implementation run
and session.

The current independent reviewer receives screenshot metadata and hashes, but
not image pixels. A scenario with visual expectations therefore remains
explicitly untested and cannot produce a passing gate receipt. Functional
observations can still be reviewed from the action trace and typed assertions;
pixel-level claims require a reviewer path that can inspect the persisted,
redacted images.

If an app or its private display fails before the first driver action, the run
is persisted as `InfrastructureBlocked` with blocked cases and the observed
startup reason. An empty action trace is valid only for this blocked outcome;
it cannot be promoted to a pass.

Approved screenshot redaction regions are part of the scenario and therefore
part of its approval identity. The shared report assembler validates screenshot
bytes and dimensions, applies opaque pixel masks before storage, and records the
mask geometry and hash of the transformed PNG. This covers browser and desktop
drivers because both reports pass through that boundary. A scenario without
approved regions remains unredacted and the scenario editor warns about that;
reviewers must not assume automatic detection of personal or secret data.

`RuntimeQaStore` persists request, scenario, evidence, result, screenshots, and
finding disposition records as collision-safe immutable files below the
current user's application data directory, scoped by workspace ID. It does not
write screenshots, logs, or reviewer output into a project checkout or planning
Git repository. Linux uses `$XDG_DATA_HOME` or `$HOME/.local/share`; macOS uses
`~/Library/Application Support`; Windows uses `%LOCALAPPDATA%`. If the local
data directory cannot be resolved, QA stops with an explicit storage error.
Historical Runtime QA records found in a project checkout are left intact and
are not automatically imported.

`approved_gate_receipt` converts a validated report into a lifecycle receipt
bound to the task, source SHA, exact current Runtime QA reviewer prompt,
reviewer/author identities, and evidence references. Non-pass outcomes request
changes; they do not approve the task.

`containers/runtime-qa/browser/driver.mjs` is the first concrete platform
driver. It launches an ephemeral Playwright/Chromium context, executes only
typed browser actions, binds navigations and subresources to one explicit local
preview relay origin, and emits action observations, screenshot bytes and hashes,
console errors, and failed requests. The Python fixture at
`tests/fixtures/runtime_qa/browser/server.py` supplies a non-Node target and
seeded functional/visual failures. A nonzero browser exit does not discard a
valid structured failure report; a nonzero exit without a reported failing or
incomplete assertion is recorded as infrastructure blocked instead of passed.

The verified MCR base digests and offline derived-image recipes are in the
rootless image workflow. CI builds and exercises candidate browser and desktop
drivers, including real interactions against synthetic apps. Their reviewed
and published digests are recorded in `containers/images.lock.json`. Runtime
selection requires the release-enabled profile and its exact local image.
The app checks the target recipes and evidence and runs the approved scenarios
in an isolated Docker session. The lifecycle retains the result and routes
blocking findings to Man.ager for disposition.

The versioned [Runtime QA release evidence table](runtime-qa-release-evidence.md)
tracks each #171 release criterion against exact CI runs and states the
remaining acceptance work. Candidate image and source-test evidence is marked
partial until it proves the corresponding production boundary.

The desktop image candidate smoke runs the packaged Chromium fixture inside the
candidate image under private Xvfb, executes pointer and keyboard actions on a
synthetic loopback page, resizes the window, and verifies distinct screenshot
hashes plus the expected state changes. This crosses the image-to-driver,
process-isolation, and screenshot-evidence boundary; a unit test cannot prove
that the pinned browser launches with its packaged display dependencies or
that real input changes rendered output inside the container. It requires a
rootless Linux Docker daemon and Buildx, uses no external network at runtime,
and has high setup cost because it builds the candidate image before the smoke.
It does not exercise the full task approval, recipe execution, QA repair, and
spec reconciliation lifecycle.
The same candidate smoke also opens an actual eframe/egui window under private
Xvfb, applies pointer and keyboard input through the desktop driver, checks the
updated native window state, and retains the resulting screenshots. This
crosses the egui window and input boundary that the direct X11 and Chromium
fixtures do not cover. It uses the same rootless Docker setup and adds one
bounded window launch to the image smoke.

Approved desktop scenarios may address `active` when an action needs a window
ID. The driver resolves it only when exactly one visible window belongs to the
launched target process; zero or multiple owned windows fail closed. This lets
scenarios synthesized before launch perform real pointer interaction without
guessing a transient X11 ID. Window-action post-state records the resolved
numeric ID; the redacted arguments retain the submitted `active` selector.

Task Details projects the persisted run outcome, requirement coverage, findings,
action trace, and validated screenshots from the user's local Runtime QA store.
The projection checks the run request and result hash against the lifecycle
task receipt before displaying it. Missing or corrupt evidence is reported as
unavailable; it is never presented as a pass. This UI is an evidence browser,
not proof that the app interaction happened on the current machine.

The `qa_finding_repairs_new_code_repasses_and_reconciles_once_to_pr_work_item`
acceptance test exercises the production Runtime QA orchestrator and lifecycle
stores through failure, repair, fresh review, pass, and spec reconciliation
using deterministic in-process driver and reviewer adapters. It covers the
orchestrator-to-lifecycle persistence boundary and stale-evidence invariant;
a unit test cannot establish that the durable records compose through the full
transition sequence. It has no Docker, browser, model, or network dependency
and negligible setup cost. The screenshot assertion in
`immutable_approved_run_persists_report_and_returns_gate_receipt` also exercises
the orchestrator-to-storage redaction boundary: it proves masked pixels are
persisted and the stored hash is computed from those bytes. A helper unit test
alone cannot prove that the real report assembly persists the transformed
image. It has no external dependencies and negligible additional setup cost.
The lifecycle acceptance test does not satisfy the pinned-image application
E2E requirement: real desktop/browser interaction, private screenshot
collection, release security negatives, and setup UX remain separately
required.

## Computer-controlled QA boundary

Runtime QA has a typed `QaComputerTargetV1` for binding a disposable guest
session to the QA run, approved task UID, source revision, approved
specification, guest image, session attestation, application ID, and P15
staged artifact receipt. The evidence
manifest retains this target so the independent reviewer receives the same
identity that governed interaction. The contract validates that the staged
artifact digest is the exact approved build digest; a launch or screenshot
alone still cannot pass the normal assertion and review gates.

The scenario approval view offers a separate, opt-in Computer QA approval for
Linux desktop targets. That approval records `ComputerUseGuest` alongside the
user receipt, exact scenario proposal hash, and immutable request SHA (which
binds the task revision, spec, build, AppTarget, and Start recipe). A
`QaComputerBuildApprovalV1` is emitted only from the persisted approval and
exposes a canonical digest for P15 grants; it is not a caller-supplied boolean.
Production dispatch remains unavailable until an app-owned adapter can verify
the live Human Computer Use consent and consume the exact staging receipt
before launching the approved application in the guest. Preview-only Docker drivers
do not receive guest authority, and no preview relay/network policy is changed.
The current app still has no verified staged-build-to-guest-launch adapter;
this limitation is tracked by #389. The adapter depends on verified guest
image provenance from #379, app-ID launch support from #394, and the existing
P15 transfer bridge in #385 being connected to task-build dispatch. Real guest
interaction belongs to the #392 integration acceptance matrix. The typed
contract and fail-closed routing are not evidence that task applications have
run in a VM.

The in-process Computer QA scenario adapter accepts only generic Linux desktop
actions and returns the ordinary hashed screenshot/assertion evidence consumed
by the independent reviewer and QA-finding repair loop. Browser locator, API,
and URL-navigation actions remain unsupported in a guest session; the offline
Computer Use VM path does not inherit preview-relay network access. A
specialized in-guest browser adapter must be separately authorized and bound
to the same staged build before web targets can use it.
