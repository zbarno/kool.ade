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

## Source mapping

Source file identity is restricted to planning.py and implementation.py. Hash the exact UTF-8 artifact bytes with SHA-256. Source spans use Python AST coordinates with one-based lines, zero-based UTF-8 byte columns and an exclusive end. The inspector must validate the file, digest and character boundaries before displaying a selection.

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

## Discovery pilot

On Linux, setting `KOOLADE_EXECUTABLE_WORKFLOW_PILOT=1` selects the discovery workflow for newly created top-level Feature requests. The selection and execution ID persist with each request. Existing requests retain their selected workflow after restart.

Man.ager authors the source against the assigned repository revision. The controller checks a three-node capability contract before activation. The discovery activity produces a synthetic report. Task Details shows the active graph, its event history, and the report approval. Approval binds the exact report digest to the execution in the private journal. The board can recover from a restart after that receipt is written. Completion places the request in review. Implementation still requires an actual implementation plan and the existing lifecycle approvals.

![Task Details showing the discovery graph with the selected activity and its Python source](../../ui-review/planning-workflow-source.png)

## Measurement baseline

ModelCallUsage merges partial observations for each call. Preserve input, output, cache, reasoning and reported total fields independently. Count each invocation once. Docker samples describe resource use and cannot supply missing model usage. Compare matching legacy and workflow TaskIntents through the same accepted outcome and quality gates, separating active time, approval waits and time without progress. Token savings, success rate and render budgets remain unmeasured.
