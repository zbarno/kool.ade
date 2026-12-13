# Local Rust build memory opt-in

Local implementation sessions using the locked Rust runtime can opt into a
higher memory ceiling by setting `KOOLADE_LOCAL_RUST_BUILD_MEMORY_MIB` to an
integer from `4096` through `12288` before launching Kool.ad/e. The value is
MiB. Unset keeps the existing default. A malformed or out-of-range value
rejects an otherwise applicable session.

The setting applies only when the local Rust implementation session uses the
default resource profile. Elevated memory is requested only for the exact
single-command locked `cargo test`, `cargo check`, or bounded `cargo nextest run`
forms recognized by the execution policy. Inspection commands keep the default
budget. CPU, process, disk, network, capability, isolation, cleanup, and session
admission rules do not change. Remote, planning, review, and custom-resource
sessions do not use the setting.

The opt-in cannot guarantee that Docker or the host has the requested memory
available; normal capacity enforcement still applies. Larger Rust builds may
still fail from disk, CPU, or compiler-specific pressure.

## Operator-supplied quality tools

For local Docker `Implementation` requests only, an operator can set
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
staged `rustfmt` wrapper sets the locked toolchain library path only for
`rustfmt`. This setting creates no host mount, changes no workspace file, and
does not download or execute host tools. Its PATH is never added when disabled.
