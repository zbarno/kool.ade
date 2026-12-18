# Executable workflows

Man.ager authors a planning workflow for a TaskIntent. After the operator adopts the reviewed plan, Man.ager can author its implementation workflow. Rust validates and schedules the graph. The planned graph, live view and historical replay share one immutable definition. This document describes the integration design.

| Component | Existing owner and adapter boundary |
| --- | --- |
| TaskIntent and execution mode | The root planning Work identifies the request. TaskIntent::project aggregates lifecycle evidence. Persist the selected execution mode per root. Existing roots continue under their original scheduler. |
| Generation and review | The harness prompt catalog defines provider requests. Use separate generation and independent review invocations, saving every attempt and its source privately. The planning Workflow continues to own plans, outlines and task batches. |
| Compiler | Use a dedicated unprivileged compiler environment with no network, credentials, repository, or controller store. The compiler returns a candidate definition and spans. Controller-side validation resolves capabilities and checks required gates before activation. |
| Graph identity and revisions | Store immutable definitions under the private planning store. Bind a version to its source, template, task context, policy and capability catalog. Retain superseded versions for replay. |
| Scheduling and operations | The implementation controller selects the scheduler by root. Dispatch through existing execution contracts, scope-conflict checks and task claims. Reconcile interrupted external operations before retry. |
| Approvals and publication | LifecycleStore owns feature transitions, runtime QA applicability, task completion and PR evidence. Require its receipts for the specific plan, task and revision. Park conflicting workflow progress for reconciliation. |
| Visualization | Task Details displays the definition in planned mode. A pure reducer applies a selected prefix of validated events for live and replay views. Replay has no dispatch capability. |
| Metrics | The harness merges provider updates into ModelCallUsage. Correlate each call with its node attempt. Preserve missing fields. DockerResourceUsageV1 records independent container measurements. |

Plan snapshots preserve optional review-evidence selectors for historical receipt validation and recovery. A runtime that cannot collect a selected evidence type must stop before a new independent review or arbitration receipt and direct the operator to a compatible runtime. Existing authorized receipts remain readable and resumable.

## Running a generated workflow

On Linux, use a ready coding-tool route and the approved rootless Docker runtime. Start the app with the [Feature or Bug pilot](#feature-planning-pilot) selected, then choose the source and destination branches in **New Task**. To start from a tracked GitHub issue, expand **GitHub issue (optional)**, enter the issue number or URL, and select **Fetch issue**. Verify the issue and Git assignment before submitting. Issue content supplies task evidence. The approved Git intent controls the source commit and destination.

1. Open the TaskIntent in **Task details**. The planning graph shows which step is running or waiting. Select a node to inspect its evidence and exact source.
2. On **Review and approve plan**, review the current draft, compare and adopt an approach when prompted, then choose **Approve plan & continue**. This confirms the displayed snapshot for independent plan review.
3. After the review passes, open **Reviewed implementation plan** in the planning graph and choose **Approve implementation plan**. This records the implementation decision against that reviewed snapshot.
4. If decomposition is waiting for documentation publication, open the **Generate tasks** card for the recorded pull request and next action. The documentation PR must pass the repository's applicable review and CI gates, merge into the intended branch, and appear in the refreshed published-spec pin. The workflow keeps its task identity and prepared workspace while it waits.
5. Follow the implementation graph through execution, validation, code review, Runtime QA where applicable, reconciliation, and PR preparation. **Hold for review** keeps the implementation result at the publication decision. Hosted checks and merge follow the repository's rules.

If plan confirmation reports that the product specification is unavailable, use **Propose change** in the Specification conversation to establish the current product baseline. Review the draft there before confirming the feature plan. Publication still uses the applicable repository workflow.

After reconnecting, use the existing task and PR. **Live** shows the latest workflow state. **Replay** reconstructs the recorded sequence, including approval waits, failures, retries and later observations.

Generated workflow routes are Linux pilots. Provider and runtime readiness depend on the selected role, tool and approved target. An app-reported plan review or opened documentation PR establishes the corresponding event. End-to-end acceptance also requires verified implementation, review and QA evidence, authorized implementation publication, and hosted checks.

## Source mapping

Source file identity is restricted to planning.py and implementation.py. Hash the exact UTF-8 artifact bytes with SHA-256. Source spans use Python AST coordinates with one-based lines, zero-based UTF-8 byte columns and an exclusive end. The inspector must validate the file, digest and character boundaries before displaying a selection.

Open **Version history** in Task Details to compare stored definitions from the same task and phase. The comparison groups node and connection changes by stable ID. Moving a node in the Python source or to another graph level is visible separately from editing its contents. Expand **Python source** or **Compiled workflow (JSON)** to inspect the selected definition. Select a recorded execution and event to inspect the graph for that version. Inspecting a revision grants no approval and reuses no results.

Expand **Prior evidence to recheck** to inspect results from an earlier run when a step, its execution arguments or its dependencies changed. The list includes affected downstream steps and records the earlier output digest, reviewed child commit or approval subject. An edit to a display name alone leaves the list unchanged.

### Revising an active implementation

Pause the implementation workflow and wait for the active operation to settle. In **Review workflow revision**, describe the change and select **Ask Man.ager for a revision**. Inspect the changes and prior evidence before approving the proposed version. Approval binds the proposed graph and the Man.ager generation record, including the requested change shown in Version history. The replacement opens paused and the previous execution remains available in Version history.

For a material plan change, select **Request a replacement plan**. To use different branches in the assigned repository, expand **Change branches for the replacement plan**, then choose the source and destination. The proposed source is pinned for planning. The preceding implementation keeps its assignment until the replacement workflow is approved and activated.

An existing task batch can carry forward when the recorded result, approved input, Git assignment, published specification and task-decomposition policy match. The replacement verifies the batch again after Resume. Its execution must satisfy the applicable QA and publication gates. Keep an existing pull request with its original workflow until the app can reconcile that publication across versions.

If a remote child disconnects with an unconfirmed outcome, its recorded worker and operation retain the claim. Recovery accepts only a validated event stream from that exact worker and execution, with the same enrolled SSH host-key fingerprint recorded at dispatch. A terminal `failed` event is journaled against the exact child attempt before the durable claim marker is settled; restart repeats that sequence safely. This closes the attempt without a verified head. Success still needs result reconciliation, while cancellation, interruption, unknown state, changed identity, a paused workflow, or stale evidence stay fenced. A later attempt must enter through the ordinary reviewed workflow and a fresh task lease. A terminal worker event never supplies a reviewed head or publication authority.

New workflows can include **Observe hosted checks** after publication. The step reads the recorded pull request’s check summary for the exact head and destination commits, then saves that observation for replay. Pending or unavailable results remain visible. The snapshot carries no publication or merge authority.

## Pausing and cancelling a run

Open the current workflow in Task Details and select **Live**. **Pause workflow** stops new dispatch. An operation already in flight can still report its result. The graph retains that evidence. **Resume workflow** checks that the displayed execution and event are still current. For implementation it also checks the approved plan and repository assignment. If progress changes while the controls are open, inspect the latest event before trying again.

To end the work, use the board cancellation action. The board saves the cancellation first. The controller signals the worker and records cancellation in the active phase history. If the app closes between those writes, the scheduler reconciles them after restart. Completed effects, including an observed pull request, remain in history. Cancellation ends this execution permanently. Select **Replay** to inspect events before or after it.

## Lifecycle gates by request

| Root request in WorkKind | Projection and scheduling rule |
| --- | --- |
| Feature, Bug | Read the feature phase, task phases and the current plan's review and confirmation records. An approved implementation plan unlocks decomposition. For code changes, claims, quality checks, independent review, runtime QA applicability, reconciliation and publication remain with their existing owners. Task verification, PR opening, merge and verified deployment have distinct outcomes. |
| Question | A recorded answer can complete a planning-only request. The workflow may not start implementation from an answer. |
| New Project, Documentation Refresh | Preserve the existing root and child-work projection. For a request that produces implementation work, require the corresponding task lifecycle gates. Never infer publication from a completed planning item. |
| Internal work kinds | Project planning, task generation and disposition items can support another root. They are not additional TaskIntent entry points. |

## Compiler and display boundary

The compiler image reads UTF-8 Python from standard input and lowers a restricted AST. It accepts the builder declarations, typed input and output references, and dependency nodes used by the planning and implementation examples. The Rust reader checks source mappings, graph size, dependencies, cycles and terminal paths. Its output is a **planned view**. Capability resolution, semantic gate validation and simulation must succeed before any future activation.

The planning store atomically creates one immutable definition per root, phase and version. Repeating a write with the same graph digest succeeds. A conflicting write to that version fails. Task Details can open the first planning definition and show the source span for a selected node.

Run `python3 scripts/test-workflow-compiler.py` on Linux with rootless Docker to reproduce the compiler boundary test. It builds the dedicated image from the architecture's locked base, passes synthetic source on standard input, compares repeated output with the Rust fixture and verifies that unsupported source receives a diagnostic.

## Compile a saved workflow

On Linux, send saved planning or implementation workflow source to the native app's compiler for isolated validation.

```bash
koolade workflow shadow-compile planning < planning.py > planning-shadow.json
koolade workflow shadow-compile implementation < implementation.py > implementation-shadow.json
```

The command uses the locked rootless compiler and the production phase validator. Its JSON records the input and graph digests, elapsed compile time, and the validated graph for checking steps and approval requirements. The command opens no workspace, registers no TaskIntent, and dispatches no workflow node. Keep the output private when the input contains project details.

## Discovery pilot

On Linux, setting `KOOLADE_EXECUTABLE_WORKFLOW_PILOT=1` selects the discovery workflow for newly created top-level Feature requests. The selection and execution ID persist with each request. Existing requests retain their selected workflow after restart.

Man.ager authors the source against the assigned repository revision. The controller checks a three-node capability contract before activation. The discovery activity produces a synthetic report. Task Details shows the active graph, its event history, and the report approval. Approval binds the exact report digest to the execution in the private journal. The board can recover from a restart after that receipt is written. Completion places the request in review. Implementation still requires an actual implementation plan and the existing lifecycle approvals.

![Task Details showing the discovery graph with the selected activity and its Python source](../../ui-review/planning-workflow-source.png)

## Measurement baseline

ModelCallUsage merges partial observations for each call. Preserve input, output, cache, reasoning and reported total fields independently. Count each invocation once. Docker samples describe resource use separately from model usage.

Use generated Feature, Bug and GitHub issue runs as the acceptance baseline. Observe QA retry and stalled-worker recovery through a subsequent verified outcome. Record generation, compiler repairs, agent work, workflow revisions and retries. Measure time to a usable implementation PR, human wait, failures and stalls separately. Attribute cost only where measured usage and an applicable price are available. Preserve previous legacy observations as historical context. The generated runs supply the acceptance evidence.

## Feature phase contracts

New definitions for `feature-planning-v1` and `feature-implementation-v1` undergo controller-side checks after structural decoding. The controller resolves typed references in dependency order. A node can consume named workflow inputs for its phase and outputs of its ancestors. The v1 templates bound review and repair loops to three attempts and task groups to three parallel children.

Rejected author output can receive up to two repairs. Man.ager receives the attempt number, diagnostic code and message. For example, omitting required Runtime QA produces `missing_required_qa` and identifies the missing activity and its evidence consumers. Private attempt records preserve the diagnostic used for each retry so a restart can recover the original provider call.

Planning links repository context, specification, plan, independent review and approval. The completion node must identify the approved plan and receipt from the same decision. Implementation links the approved plan and prepared workspace to decomposition, implementation, validation, independent review, QA, reconciliation and PR preparation/publication. For `feature-implementation-v1`, the controller requires one of each operation selected by production dispatch, one terminal completion node, and at most one hosted-check observer. Typed-reference checks preserve the evidence chain through publication and completion. Hosted-check observation may gate completion without appearing in the completion outputs, which can remain limited to the pull request reference. These checks reject ambiguous dispatch assignments before activation; they do not limit child task counts or prohibit other valid dependency branches. The publication input must cite the review used by QA and the QA result used by reconciliation. Actual launch, review, user approval and Git publication still require runtime authorization from the existing lifecycle owners.

The isolated compiler and private definition creation both validate new definitions. Historical inspection verifies the stored graph identity and source mapping. When resuming work, the controller also checks the phase contract and capability assignments supported by the installed version. An incompatible definition parks the task in Needs Attention. Earlier observations and structurally readable definitions remain available for inspection.

## Feature planning pilot

On Linux, `KOOLADE_EXECUTABLE_WORKFLOW_PILOT=feature` selects the full Feature planning template for new Feature roots. The controller pins the execution to the root repository's approved Git intent. The repository inspection node resolves that branch and checks its approved SHA before reading committed blobs. Its private report includes the immutable source provenance. Opening an unrelated branch in the checkout does not change which tree the scanner reads.

Use `KOOLADE_EXECUTABLE_WORKFLOW_PILOT=bug` to select the generated planning workflow for new top-level Bug requests. The request retains its Bug identity, Git assignment, and native review and approval gates.

The configured Man.ager generates the private specification from the goal and bounded repository evidence, then generates an implementation plan from that specification. Each call records its manifest, input digest, provider usage and raw response. The graph journal identifies each output by digest. Reopening the project reuses recorded outputs. An interrupted call without a recorded response requires reconciliation. Task Details exposes the recorded output for a selected node in Live and Replay modes.

In Task Details, select **Replay** to inspect a recorded execution. Drag the Event slider or step one event at a time. **Play** advances at the selected number of events per second. Playback compresses idle time, while the recorded timestamp and elapsed seconds show when each event actually occurred. Seeking pauses playback. At the last event, **Play** starts again from the beginning. Select **Live** to follow new observations.

The review node creates a private native Feature draft linked to the original TaskIntent and author invocation. Readiness, plan adoption, operator confirmation and independent review run through the native plan workflow. The graph records the snapshot identifier, hash and effective confirmation and reviewer receipt identifiers. Task Details then presents the reviewed plan for a separate decision to begin implementation. This action records a user gate receipt against the same snapshot and completes the planning phase. A superseded snapshot or cancelled request requires fresh authorization.

![Task Details showing the planning nodes, selected plan source and recorded plan text](../../ui-review/feature-planning-output.png)

## Feature implementation handoff

Man.ager receives the approved plan text, snapshot, review and operator receipts, and root Git intent when generating `implementation.py`. The private generation record binds a provider attempt to its prompt, phase and execution. Recovery uses its recorded response if present. An interrupted invocation with an unknown result requires reconciliation.

The workspace activity prepares an independent Git clone at the approved commit on a task-owned local branch. It records the workspace allocation and checks ownership, branch, commit and clean state before reusing the clone. The clone has no Git remotes.

The decomposition activity delegates to the native Generate tasks card. The card requires the approved Feature document in the published specification tree. The controller checks the resulting task documents against the native lifecycle records, plan snapshot and Git assignment before recording `task_graph_ref`. Task Details can display the recorded batch identity and task count from the event history.

Task group expansion references the immutable task graph by its digest. Selecting the group in Task Details shows the recorded children, dependencies and subtask joins at that point in replay. Each native child requires a matching task identity, content hash and Git intent. A local slot enforces the group's parallel limit while the native execution owns the child. Child runs retain their changes locally for the subsequent integration and publication gates.

The journal records each native child start with its task and attempt IDs. After a successful native review, it records the exact reviewed Git head. A stopped attempt remains visible in replay. The child graph shows these states at the selected event, and selecting a verified child displays its commit.

The child diagram computes placement once for each recorded group expansion. The same placement is used for live status and replay. The canvas draws visible tasks and dependency arrows in the scroll viewport.

Run the in-memory renderer benchmark with `cargo +1.98.1 test --locked --lib workflow_group_frame_benchmark -- --ignored --nocapture`. It uses groups of 50, 200 and 1,000 children, measures layout and collapsed and expanded CPU frames including tessellation, and reports event projection and midpoint seek time. Linux also reports resident process memory. The projection measurements use an already loaded event sequence. Disk reads, GPU presentation and provider execution are outside this benchmark.

Reference measurements used Linux x86-64, an Intel Core i7-1195G7, 15.4 GiB of system memory reported by Linux and the unoptimized Rust test profile. Other local validation jobs ran concurrently. Each of three fresh processes rendered five warm-up frames and 100 measured frames per condition in a 900 × 500 viewport. The table shows the largest measurement across runs. Frame columns show the largest per-run 95th percentile. Memory is resident size of the whole benchmark process after rendering.

| Child tasks | Layout (ms) | Collapsed frame (ms) | Expanded frame (ms) | Event update (ms) | Midpoint seek (ms) | RSS (MiB) |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 50 | 0.60 | 0.63 | 11.51 | 0.31 | 0.16 | 57.3 |
| 200 | 0.35 | 0.42 | 8.74 | 0.94 | 0.88 | 57.6 |
| 1,000 | 3.54 | 0.63 | 11.58 | 12.24 | 4.61 | 58.0 |

For regression investigation on comparable hardware and this profile, use budgets of 5 ms for placement, 1 ms for a collapsed p95 frame, 16 ms for an expanded p95 frame, 16 ms for projecting the updated sequence, 6 ms for seeking to its midpoint, and 64 MiB RSS. These thresholds round up from the observed maxima. Measure new baselines for other profiles or hardware.

[View the implementation task group in Task Details](../../ui-review/implementation-workflow-group.png).

Once every child has a reviewed head, the controller checks each task clone against its allocation, approved source and independent review receipt. It combines the commits in the workflow repository using local Git objects. A conflict preserves both child histories and the checked-out files. The group records the resulting commit, input graph and child heads as `merged_work_ref`. Aggregate validation and publication consume their own evidence.

The project quality gate recipe uses the instruction files at the approved source commit and the paths changed by integration. It checks out the exact integrated commit into a disposable clone and runs the selected commands through the local Docker verification session. Each attempt records its dispatch identity before execution. A successful result binds the integrated revision and check outputs. A failed check or missing environment produces a visible failed result. An interrupted dispatch without a result requires reconciliation before another attempt.

The aggregate CodeReviewer receives the complete integrated diff, affected paths, approved requirements, child authors and validation report. The controller assigns a distinct review run and session and uses the existing CodeReviewer response validator. A recorded verdict can be restored by reconstructing its request and checking coverage against the same immutable subject. Review findings and a passing review appear as separate outcomes in Task Details.

After aggregate review, Runtime QA receives the integrated commit, full diff digest, validated report, original authors and reviewer, and the approved requirements and acceptance criteria. Its operation identity survives restart. The controller discovers application targets in a temporary checkout of that commit and keeps the runtime manifest scoped to the assignment. Select the active Runtime QA node in the live workflow to inspect targets and configure recipes through Project runtime. The assignment and discovered targets alone leave QA pending.

A settled Runtime QA run with incomplete evidence or an infrastructure blocker can be retried once from the same workflow node. **Retry Runtime QA** opens a fresh run and execution session for the same reviewed commit and workflow subject. Approve the scenario and applicability again for that run. The prior result stays in workflow history.

The recipe worker runs the locally approved Build, Test and Start recipes in an isolated checkout of the reviewed commit. Each operation records its claim before launch. An unfinished claim requires reconciliation. Task Details shows dependency requests through the existing broker. The worker checks the retained artifact bytes against the Build and Start receipts before it records a QA request.

The private QA request carries the approved acceptance criteria, review subject, combined diff, artifact digest and contributing author identities. The graph keeps the QA node running while it awaits scenario execution and independent review. Replay can show the verified runtime artifacts without launching a recipe.

Task Details lets the operator approve the exact proposed scenarios for isolated execution. For a headless service, an independent applicability review and a separate Man.ager decision record the visual exemption. The service still runs its approved API scenarios. The controller acquires the native per-run lock and saves a private claim bound to the reviewed request, scenario approval and applicability decision before dispatch.

The workflow accepts a passing report only after the native QA store validates the observed evidence and independent reviewer receipt against that request. A failed, incomplete or infrastructure-blocked result leaves the QA node waiting. Recovery reuses the saved result and its matching claim. An interrupted attempt with missing evidence needs investigation before another launch.

A passed workflow QA result can become a Feature lifecycle observation after the controller rechecks the aggregate review, dispatch claim, native scenario evidence and reviewer receipt. The SpecReconciler compares that evidence with the approved plan and the current product specification, including pending product drafts. The native Feature history records the resulting requirement deltas and the integrated commit. Task Details exposes the observed history revision. A response or approval for a different subject requires reconciliation before publication can proceed.

### Feature publication

Child completion can advance the native specification history. The scheduler waits for every generated task's completion before it starts aggregate reconciliation and freezes the revision for publication. The PR Preparer receives the commit list and diff against the destination. The operator reviews the public text and authorizes that exact scope in Task Details.

The controller rechecks native authority, the assigned Git endpoints and the expected destination before pushing the reviewed commit to its dedicated branch and requesting a PR. It persists the creation attempt before calling GitHub. On recovery it looks up that branch and checks the open PR's repository, number, source and destination revisions, title and body. The private journal records the observed PR before workflow completion. Terminal replay uses the saved observation.

### Provider usage in Task Details

Expand **Workflow provider usage** in the live phase view to inspect workflow generation attempts, plan drafts, aggregate specification reconciliation and PR preparation. Generation attempts can be inspected while the graph is still being compiled. Each new record identifies its TaskIntent, phase, definition version and execution. Node invocations also identify the node. The record keeps the selected route, provider-reported call fields, measured duration and provider outcome in private application storage.

A total uses the provider's reported total token count. Reasoning and cache counters remain available as separate measurements. A partial sum includes the known amounts and identifies the missing coverage. A claim without a finished usage record displays an unknown outcome. Older saved call lists remain readable with unknown invocation timing. These figures cover the indicated workflow operations. Child implementation and QA have their own activity records.

In **Models & routing → Model API prices**, add the coding tool, provider and model identifiers and select the billing mode. Rates use millionths of a US dollar per million tokens. For example, 250,000 represents USD 0.25 per million tokens. Select the cache accounting that matches the provider's reported input. A single inclusive rate uses the whole input count. Split rates distinguish cache tokens included in input from cache tokens reported separately.

Each new metered call uses the price schedule captured when its invocation started. The saved estimate includes the schedule digest and applied tariff. Editing prices affects future invocations. A reported model takes precedence over a model pinned by the tool route. A requested model alone cannot establish the billed model. Missing quantities and unmatched models remain unpriced. Subscription and local entries estimate zero marginal model API charge. Subscription fees and machine costs are separate. The provider's own estimate remains available alongside the configured one. Task and Feature implementation reports show the known subtotal and how many model usage records have no price. Active time spans do not count as model calls.

For an implementation workflow with started children, expand **Child task usage** in the live phase view. Each entry is tied to the recorded task-group node, child UUID and attempt UUID. Its phase durations and model totals come from the existing implementation telemetry store. Retries retain separate entries. A started attempt without attributable model records remains visible with unknown usage. Older records that lack a workflow attempt identity remain available in their original task history.
