# Docker execution filesystem boundary

Repository commands run in an application-owned Docker execution session. The
controller resolves the selected workspace and constructs a bounded staging
manifest; task text cannot supply host paths, mounts, image names, or Docker
settings. Planning and readiness assessment bound to an app-owned task clone
receive the same bounded repository tools used for implementation. The agent
may inspect source, run suitable commands and tests, and edit files only when
the assigned task calls for it. Ordinary user checkouts are read-only evidence,
and context-only analysis has no repository tools. The app-owned clone is the
only writable workspace, while its Git metadata is protected from container
writes. Returned files are checked against the staged baseline before the
controller applies them.

For bounded application-assigned Rust builds, the controller snapshots only
the task clone's Git index and resolved HEAD commit ID into private app staging,
with empty refs/objects directory scaffolding, and bind-mounts that minimal
directory read-only at `/workspace/.git`. HEAD is represented as a detached
commit ID, so Cargo build scripts can still resolve
`git rev-parse HEAD` without exposing branch refs or objects. This supports task
clones whose `.git` directory or replaced index is owner-only, without changing
host permissions or exposing Git config, refs, or objects. The source is
opened through pinned, no-follow directory handles and limited to 64 MiB; the
snapshot is retained under private app execution staging until Docker confirms
container removal. Recovery and release remove the exact execution-bound stage;
an untracked leftover at that execution ID fails closed on reuse. This metadata
stage is populated only after the execution record is durable. It supports
tracked-file discovery and HEAD identity only. When the original
Git directory, index, HEAD, and the ref used by HEAD are readable to the mapped
nonroot user, Kool.ad/e retains the original read-only Git mount, including
refs, config, and objects.
The synthetic view has no object database, config, or refs; build scripts that
ask Git whether the checkout is clean therefore receive a failed/dirty result
and the build identity remains `unknown`. The controller resolves HEAD only
from bounded, no-follow pinned metadata files and does not run Git on the host.
Commands that need Git configuration, refs, or object access need a repository
whose metadata is readable to the container. The regression test uses local
Git and Cargo package listing with a private replacement index, checks HEAD
identity, and exercises durable cleanup. It requires Git and Cargo but no
Docker, network, dependency fetch, or compilation, with low setup cost. A
rootless Docker integration test also runs the production build script and Git
identity module through the app-owned resolver and verifies unknown identity
and the read-only mount. It is
opt-in with `KOOLADE_DOCKER_BACKEND_INTEGRATION=1` and requires the locked Rust
image and two small Cargo test runs, with moderate setup cost.

Containers use a read-only root filesystem, a non-root UID, dropped Linux
capabilities, `no-new-privileges`, private process and IPC namespaces, no
ambient network, and bounded CPU, memory, process count, temporary storage,
output, and deadline. Only the explicitly selected workspace is exposed. Host
home directories, provider credentials, Docker sockets, sibling projects, and
unrelated task clones are not mounted. Dependency and public-resource access is
mediated by application-owned brokers.

The provider CLI runs on the controller to preserve its account authentication
and model connection. Repository tools are disabled in the provider CLI and
provided through Kool.ad/e's private MCP bridge. This keeps provider credentials
out of the container; the provider-side host process remains part of the trusted
computing base. Locally visible host hooks or extra tools that could execute
outside the app-owned boundary are rejected where the provider exposes them to
inspection. Account-managed policies may not be fully inspectable, so operators
must trust those administrators and accounts.

Docker is a practical isolation layer, not a guarantee against every container
or host vulnerability. Docker daemon access and host mounts are powerful; the
application keeps the daemon connection in its trusted controller/worker and
never passes the Docker socket into the task container. See the [Docker
security matrix](docker-security-matrix.md) for test and release evidence.
