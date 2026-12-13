# Local Rust build memory opt-in

Local implementation sessions using the locked Rust runtime can opt into a
higher memory ceiling by setting `KOOLADE_LOCAL_RUST_BUILD_MEMORY_MIB` to an
integer from `4096` through `12288` before launching Kool.ad/e. The value is
MiB. Unset keeps the existing default. A malformed or out-of-range value
rejects an otherwise applicable session.

The setting applies only when the local Rust implementation session uses the
default resource profile. Elevated memory is requested only for the exact
single-command locked `cargo test` or `cargo check` forms recognized by the
execution policy. Inspection commands keep the default budget. CPU, process,
disk, network, capability, isolation, cleanup, and session admission rules do
not change. Remote, planning, review, and custom-resource sessions do not use
the setting.

The opt-in cannot guarantee that Docker or the host has the requested memory
available; normal capacity enforcement still applies. Larger Rust builds may
still fail from disk, CPU, or compiler-specific pressure.
