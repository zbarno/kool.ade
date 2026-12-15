# Local Rust build memory opt-in

Local implementation sessions using the locked Rust runtime can opt into a
higher memory ceiling by setting `KOOLADE_LOCAL_RUST_BUILD_MEMORY_MIB` to an
integer from `4096` through `12288` before launching Kool.ad/e. The value is
MiB. Unset keeps the existing default. A malformed or out-of-range value
rejects an otherwise applicable session.

When additional bounded build space is needed, set
`KOOLADE_LOCAL_RUST_BUILD_DISK_MIB` alongside the memory setting to an integer
from `4096` through `8192` MiB. This overrides the temporary disk budget for
the same eligible local Rust build requests. The disk setting by itself is
unsupported and rejects the session; unset preserves the existing disk budget.
Both settings accept only unsigned ASCII decimal integers within their stated
bounds.

For a local locked Rust `Verification` build, an operator may additionally set
`KOOLADE_LOCAL_RUST_BUILD_SWAP_MIB` to an unsigned ASCII decimal value from
`1` through `4096` MiB. This setting requires the explicit memory setting, and
resident memory plus requested swap must not exceed `12288` MiB. The resident
memory cap stays at the configured memory value; Docker's total RAM-plus-swap
limit is raised by the configured swap value. Unset keeps the existing
no-swap limit. Before enabling it, the operator must ensure host swap is
encrypted at rest. The setting applies only to local default-resource sessions
running one of the exact locked Rust Verification commands with the staged
Cargo target and unchanged policy. It does not apply to Implementation,
remote execution, QA, custom resource budgets, or requests with private files.

The setting applies only when a local Rust implementation or verification
session uses the default resource profile. Implementation retains its bounded
locked test, check, and nextest forms. Verification opts in for
`cargo +1.98.1 nextest run --locked --all-targets --no-fail-fast`,
`cargo +1.98.1 test --locked --doc`, and
`cargo +1.98.1 clippy --locked --all-targets -- -D warnings`, plus report
scratch checks in only these additional offline forms:
`cargo check --locked --offline --tests` or
`cargo +1.98.1 check --locked --offline --tests`; and
`cargo test --locked --offline --lib <filter>` or
`cargo +1.98.1 test --locked --offline --lib <filter>`. A test filter is one
non-flag ASCII alphanumeric, underscore, or colon token. No extra flags,
targets, or shell composition qualify. These commands use the bounded cargo
target tmpfs; Verification sets `CARGO_BUILD_JOBS=1`.
The exact all-targets nextest command also uses an executor-owned, private,
executable `/t` tmpfs as
`TMPDIR`, with page-aligned shares of the selected disk budget: 52% cargo target,
27% temporary fixtures, 15% home/cache, 4% workspace snapshot, and 1% each for
`/tmp` and `/run`. Integer page rounding may leave at most five pages unassigned.
This keeps temporary test fixtures off the small, noexec `/tmp`. `/t` is not
part of workspace stage-out and is available only with an 8192 MiB temporary
disk budget. The existing workspace access policy remains in force for
Verification requests.
Inspection commands keep the default budget. CPU, process, network, capability,
isolation, cleanup, and session admission rules do not change. The disk value
remains subject to existing temporary disk budget enforcement. Remote,
planning, review, and custom-resource sessions do not use the setting.

The opt-in cannot guarantee that Docker or the host has the requested memory
available; normal capacity enforcement still applies. Larger Rust builds may
still fail from disk, CPU, or compiler-specific pressure.

## Operator-supplied quality tools

For local Docker `Implementation` and ordinary task `Verification` requests, an operator can set
`KOOLADE_RUST_QUALITY_TOOLS_DIR` to an absolute directory containing bounded,
non-symlink regular files named `rustfmt`, `cargo-fmt`, and `cargo-nextest`. The
application accepts the opt-in only for the locked Rust `linux/amd64` image
`sha256:c49256cbe5ea0188bc658a689500d70c41eb51f009a7a7be209caf60a944f3ec`.
Unset leaves the existing container `PATH` unchanged. When enabled, the
application validates each file's SHA-256, builds a fixed-name executable
archive, and stages it under `/run/koolade-runtime-qa/quality-tools` on the
existing executable tmpfs before a workspace command can run. Invalid files or
staging errors fail the request and clean up a created container.

The accepted hashes are `rustfmt` `99e625e0640b50d773a0f54b93a7e66a0e89afd5351a4de9a17abe7087c11ac4`
and `cargo-fmt` `565dd9620e543887d4b955f6985a903a9ef30ef85b9efeac6c233ccf7aee9b6c`
from official rustup 1.98.1 `x86_64-unknown-linux-gnu`, plus `cargo-nextest`
`e0db240fb291059e2b07f1b49beb9ebe9d36390c90b1a27e76af77cb231ff66c` from
upstream 0.9.148 `x86_64-unknown-linux-musl` (release archive SHA-256
`bf92cb81450872d960ffa13857a83084d557ec0cdc141663d263bb23ef756f97`). The
operator may also provide both `cargo-clippy` and `clippy-driver` to enable
`cargo +1.98.1 clippy`. They must be the official rustup 1.98.1
`x86_64-unknown-linux-gnu` Linux amd64 files with SHA-256 values
`56478e37c2bc0a09b7442cb975bad0f00cd16a9c80463daca022756a12ef1b93` and
`ac4a71be2cb2df0f3947419e757a76dabb6110ce4196e1b0bde43296f702287b`,
respectively. Supplying only one is rejected. All supplied tools share the
existing total size bound. The staged `rustfmt` wrapper sets the locked
toolchain library path only for `rustfmt`; the cargo-clippy wrapper preserves
any existing `LD_LIBRARY_PATH` and stages its driver beside the executable.
Verification tools are eligible only for ordinary task checks without approved
recipes, scoped workspace writes, or private files. Verification staging only
extracts pinned tools into the private runtime tmpfs; it does not add a
workspace mount or synchronize workspace changes. The staged PATH is limited
to this exact digest and Linux amd64 platform, and is never added when disabled.
No network access or container capabilities are added.
