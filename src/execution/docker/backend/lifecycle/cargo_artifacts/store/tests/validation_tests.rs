use super::*;

#[test]
fn archive_validation_checks_cancellation_while_expanding_large_entries() {
    let archive = large_streaming_archive(32 * 1024 * 1024);
    let full_checks = std::sync::atomic::AtomicUsize::new(0);
    let poll_checks = std::sync::atomic::AtomicUsize::new(0);
    let result = validate_archive_with_guards(
        &archive,
        &|| {
            full_checks.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            true
        },
        &|| poll_checks.fetch_add(1, std::sync::atomic::Ordering::Relaxed) < 1,
    );

    assert!(result.is_err());
    assert_eq!(full_checks.load(std::sync::atomic::Ordering::Relaxed), 1);
    assert_eq!(poll_checks.load(std::sync::atomic::Ordering::Relaxed), 2);
}

#[test]
fn archive_validation_bounds_full_guard_calls_for_32_mib_entry() {
    let archive = large_streaming_archive(32 * 1024 * 1024);
    let full_checks = std::sync::atomic::AtomicUsize::new(0);
    let poll_checks = std::sync::atomic::AtomicUsize::new(0);
    validate_archive_with_guards(
        &archive,
        &|| {
            full_checks.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            true
        },
        &|| {
            poll_checks.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            true
        },
    )
    .unwrap();

    assert_eq!(full_checks.load(std::sync::atomic::Ordering::Relaxed), 2);
    assert!(poll_checks.load(std::sync::atomic::Ordering::Relaxed) <= 4);
}

#[test]
fn archive_validation_still_checks_large_entry_integrity() {
    let payload = vec![b'x'; 2 * 1024 * 1024];
    let mut archive = super::small_archive(&payload);
    assert!(validate_archive(&archive).is_ok());
    let last = archive.len() - 1;
    archive[last] ^= 0xff;
    assert!(validate_archive(&archive).is_err());
}

fn large_streaming_archive(payload_bytes: u64) -> Vec<u8> {
    use flate2::{Compression, write::GzEncoder};
    use std::io::Read;
    let gzip = GzEncoder::new(Vec::new(), Compression::fast());
    let mut tar = tar::Builder::new(gzip);
    let mut header = tar::Header::new_gnu();
    header.set_size(payload_bytes);
    header.set_mode(0o600);
    header.set_cksum();
    let payload = std::io::repeat(b'x').take(payload_bytes);
    tar.append_data(&mut header, "./debug/deps/large.rlib", payload)
        .unwrap();
    tar.into_inner().unwrap().finish().unwrap()
}
