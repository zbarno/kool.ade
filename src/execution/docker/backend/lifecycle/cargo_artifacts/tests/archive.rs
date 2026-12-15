use super::*;

#[test]
fn archive_validation_rejects_traversal_and_non_target_entries() {
    let traversal = raw_path_archive(b"../workspace/src/lib.rs");
    assert!(validate_archive(&traversal).is_err());

    let gzip = GzEncoder::new(Vec::new(), Compression::fast());
    let mut tar = tar::Builder::new(gzip);
    let mut header = tar::Header::new_gnu();
    header.set_size(1);
    header.set_mode(0o600);
    header.set_cksum();
    tar.append_data(&mut header, "./other/file", &b"x"[..])
        .unwrap();
    let gzip = tar.into_inner().unwrap().finish().unwrap();
    assert!(validate_archive(&gzip).is_err());
}

#[test]
fn malformed_gzip_and_archive_size_are_rejected() {
    assert!(validate_archive(b"not gzip").is_err());
    let mut bytes = archive();
    bytes.pop();
    assert!(validate_archive(&bytes).is_err());
}

fn raw_path_archive(path: &[u8]) -> Vec<u8> {
    let gzip = GzEncoder::new(Vec::new(), Compression::fast());
    let mut tar = tar::Builder::new(gzip);
    let mut header = tar::Header::new_gnu();
    header.as_mut_bytes()[..path.len()].copy_from_slice(path);
    header.set_size(1);
    header.set_mode(0o600);
    header.set_cksum();
    tar.append(&header, &b"x"[..]).unwrap();
    tar.into_inner().unwrap().finish().unwrap()
}
