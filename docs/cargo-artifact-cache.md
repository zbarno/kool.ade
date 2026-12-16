# Local Cargo artifact reuse

The local rootless Docker backend keeps eligible Cargo build outputs in a
private application cache at `KOOLADE_HOME/cargo-artifacts`. The cache is
outside task clones and Git repositories. Archives move through the Docker
exec stream and are unpacked only inside the existing execution tmpfs; no host
path or Docker socket is mounted into a task container.

The cache applies to app-assigned local Implementation and Verification
commands accepted by the bounded Rust build policy. After a successful command,
eligible builds can publish exact-source and dependency-layer outputs. A failed
command can publish only a dependency layer in two bounded Implementation cases:
a focused `cargo test --locked [--offline] --lib <filter>` with a Rust harness
failure summary, or compiler errors from that focused test command and the exact
`cargo check --locked --offline --tests` command. Compiler errors qualify only
when stderr contains anchored Rust error-code diagnostics located in workspace
source and Cargo reports a failed target matching the root package name parsed
from the staged manifest. The request must carry valid task-scoped Cargo cache
references. Dependency diagnostics, build-script failures, download and
build-command failures, and resource-failure markers disqualify publication.
Other command failures and Verification failures do not qualify. Neither
failed-command path records passing verification evidence. Before collecting a
failed run's target, the backend performs a bounded metadata-only lookup of
both the exact-source entry and its matching dependency layer. It checks their
scope, file size, and shared immutable archive-object identity without reading
the archive contents. Full digest and archive validation still run on every
restore. When both are
available for the same scope, it preserves them and skips only the cache
publication; the authorized Cargo command has already run. An exact-source
entry or a reusable dependency fallback alone does not suppress publication.
The cache is unavailable to
remote workers, recipe commands, scoped writes, and requests with attached private
files. The backend verifies
the current authorization generation before lookup and again before restoring
a hit. The key includes project and task identity, policy, locked image digest,
Cargo command and options (including an explicit `+toolchain` and wrapper
environment), allowed environment names, broker cache references, the selected
build profile, Cargo manifests/lock/config/toolchain files, and a full workspace
content fingerprint, including staged `target/**` inputs that may be referenced
by `include!`. Content hashes detect same-size edits even though staged source
tar entries have mtime zero. Authorization generations are checked for each
lookup, restore, and publication but are not part of the key, so a new
authorized session for the same task can reuse compatible artifacts.

Staged local Implementation builds use Cargo incremental compilation only when
their memory budget is above 8 GiB. Lower-memory builds and all Verification
builds retain nonincremental compilation to limit cache size and compiler
memory pressure. The selected incremental setting is part of the artifact key.

An exact source match restores all target outputs. When source files change,
the backend can restore a dependency layer only when Cargo inputs and all
trust-scope fields still match. Because staged source entries use mtime zero,
the backend clears workspace-package outputs from the staged Cargo target and
refreshes regular workspace file mtimes inside the isolated container to the
current high-resolution timestamp before the authorized command. Directory
mtimes are left unchanged. Cargo then rebuilds packages whose dependency
metadata references changed or deleted source, while registry dependency
artifacts remain reusable. Git metadata is excluded. A refresh or restore
failure clears the tmpfs target and continues as a cold build. The normal Cargo
command remains offline and broker authorization is still required for
dependency access on every execution. The per-session authorization generation
is deliberately excluded from the key; authorization is checked on each
lookup, immediately before restore, and immediately before publication.

The store accepts only gzip-compressed tar archives with bounded compressed
and expanded sizes, entry counts, regular files/directories, and paths under
Cargo's `debug` or `release` target trees. Every archive is fully validated
before publication and on each cache read. It rejects links, special files,
traversal, duplicate entries, bad checksums, and mismatched archive digests.
Files use private permissions, publication is atomic, and concurrent access is
serialized. Least-recently-used entries are evicted to stay within the 24 GiB
and 48-entry limits. A write also requires free filesystem space for the
archive plus the shared 2 GiB workspace-staging minimum and 1 GiB of safety
headroom. If space is low, publication evicts older cache entries under the
store lock; if that does not free enough space, the build continues without
caching the result. Free space in Docker storage or application staging and
retry to resume caching. Interrupted staging directories are removed on the
next store access. Invalid or incomplete entries are treated as cache misses.

Paired exact-source and dependency-layer manifests retain independent keys and
point to one immutable archive object scoped by the dependency key, producing
exact-source key, and archive SHA-256. Exact-source reads verify the producer
identity, while dependency-layer reads remain reusable across source revisions
within that dependency scope. Objects are regular private files, never
hardlinks or symlinks. Reads validate the manifest, object size, digest, and
archive contents for each key.

If storage pressure evicts a dependency-layer manifest but leaves an exact
manifest and its shared object, lookup may recover the most recently used exact
producer in that same dependency scope. Discovery reads bounded manifest and
usage metadata under the store lock; it fully validates at most one candidate
archive. The recovered hit uses dependency-layer behavior, including refreshing
workspace source mtimes. Corrupt candidates fail closed, and recovery never
crosses dependency scopes.
Retention counts each object once; bounded object cleanup removes unreferenced
files and interrupted object stages while holding the store lock. Legacy
manifests with an inline archive remain readable.

Structured cache log records report hits, dependency-layer hits, misses,
fallbacks, publication, eviction, archive bytes, store size, and elapsed time.
The store is local build state and does not become execution evidence or a
dependency authorization grant.

## Successful verification checkpoint reuse

Successful command receipts are separate from compiled-artifact reuse and are
limited to exact pinned Rust verification commands accepted by the verification
policy. For an isolated local Verification target, a destination branch SHA
advance alone does not invalidate that command receipt: the SHA is still
resolved immediately before dispatch, included in the execution request, and
retained in the receipt's original execution identity and integrity checksum.
Destination-independent matching requires a valid recorded SHA. When the
current destination SHA is absent or malformed, comparison keeps the full
identity. The reuse comparison omits only a valid destination SHA. Remote
targets, report scratch, other modes, and commands outside the exact allowlist
retain destination-sensitive identity or do not reuse a receipt.
Legacy version 2 receipts remain eligible only through their original
destination-bound fingerprint and status/output digest checks.

Reuse also requires current authorization and equality of the workspace,
allowlisted command and environment, image, resource and execution policy,
dependency references, runtime provenance, task context, and full verification
workspace fingerprint. Tracked edits, untracked files, file modes, runtime
configuration, and generated or included source inputs remain relevant; an
unreadable or over-budget input fails closed. Restart recovery separately binds
the accepted report and plan to the task checkout revision and checks each
command's durable receipt. An unresolved in-flight command is never dispatched
again. These checkpoints cover local verification only; mandatory review,
current integration verification, approvals, and merge continue through their
existing gates.

Publication validates the bounded archive before taking the store lock and
checks the request cancellation/authorization guard before and after validation.
Cheap deadline/cancellation polls run every 16 MiB or 256 entries; full lease
verification runs at validation boundaries, every 256 MiB or 32,768 entries,
and before mutations. Each full lease check is followed by another cheap
deadline/cancellation poll. Validation reuses one bounded buffer, and object
digest checks stream with the same bounded guard cadence.
Within one locked publication, the staging step reuses that digest result after
rechecking the object's safe type and size; restore still verifies the full
object digest and archive contents.
Successful paired publication uses a maintenance window that starts at 60
seconds, adds 10 seconds per 64 MiB of compressed archive, and is capped at
five minutes and the original request deadline. Failed-command dependency
publication retains its existing fixed 60-second cap. Paired publication
performs recovery once under the same lock and collects orphan objects after
both manifests are handled. An expired guard prevents retiring an entry or
evicting cache content.

Two opt-in production-path tests exercise the cache. The Docker backend test,
`repeated_focused_cargo_test_reuses_private_compiled_artifacts`, requires native
Linux amd64 and rootless Docker with
`KOOLADE_DOCKER_BACKEND_INTEGRATION=1`. It runs a small locked offline crate
twice across fresh authorization generations, reports cold and warm timings,
then changes one source byte without changing file size and confirms the cached
test executable rebuilds from the changed source. It runs separate cold and
warm commands for Implementation and Verification. The resource-bridge test,
`opt_in_rootless_cargo_compiled_cache_benchmark`, measures cold, unchanged, and
small-edit runs against the application workspace. It requires
`KOOLADE_CARGO_CACHE_BENCHMARK=1` in addition to the Docker opt-in and an
available local Cargo registry cache. Set `KOOLADE_CARGO_CACHE_FAILURE_PROBE=1`
for the assertion-failure correction path, or
`KOOLADE_CARGO_CACHE_COMPILER_ERROR_PROBE=1` for a local type-error correction
using `cargo check --locked --offline --tests`; the latter confirms correction
recompiles the workspace target without rebuilding dependencies. Both variants
are opt-in and mutually exclusive.

On Linux, eligible app-owned local Verification runs also retain a newly
generated `target/nextest/default/nextest.xml` outside the task clone, under
`KOOLADE_HOME/execution-staging/nextest-reports/<execution-uuid>.xml`. The
owner-only store is bounded to 64 MiB per report, 64 reports, and 256 MiB
total. It evicts older reports under a nonblocking store lock. If private
storage is unavailable, stage-out keeps its normal behavior. A report already
present in the pre-execution snapshot, including a tracked report, is not
diverted and follows ordinary workspace synchronization.
