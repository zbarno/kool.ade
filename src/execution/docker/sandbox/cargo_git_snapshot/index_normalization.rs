use sha1::{Digest, Sha1};

const HEADER_LEN: usize = 12;
const V2_ENTRY_FIXED_LEN: usize = 62;
const SHA1_LEN: usize = 20;

/// Normalize only a verified Git index v2 copy. Unsupported or malformed
/// indexes return `None` so the caller can stage their original bytes.
pub(super) fn normalize_v2(raw: &[u8]) -> Option<Vec<u8>> {
    if raw.len() < HEADER_LEN + SHA1_LEN
        || raw.get(..4)? != b"DIRC"
        || u32::from_be_bytes(raw.get(4..8)?.try_into().ok()?) != 2
    {
        return None;
    }
    let content_end = raw.len().checked_sub(SHA1_LEN)?;
    if content_end < HEADER_LEN {
        return None;
    }
    let expected = Sha1::digest(raw.get(..content_end)?);
    if expected[..] != raw[content_end..] {
        return None;
    }

    let count = usize::try_from(u32::from_be_bytes(raw.get(8..12)?.try_into().ok()?)).ok()?;
    if count > content_end.saturating_sub(HEADER_LEN) / V2_ENTRY_FIXED_LEN {
        return None;
    }
    let mut normalized = raw.to_vec();
    let mut cursor = HEADER_LEN;
    for _ in 0..count {
        let fixed_end = cursor.checked_add(V2_ENTRY_FIXED_LEN)?;
        let entry = raw.get(cursor..fixed_end)?;
        let flags = u16::from_be_bytes(entry.get(60..62)?.try_into().ok()?);
        // Version 2 has no extended flags. Refuse rather than interpret them.
        if flags & 0x4000 != 0 {
            return None;
        }
        let path_start = fixed_end;
        let nul = raw
            .get(path_start..content_end)?
            .iter()
            .position(|byte| *byte == 0)?;
        let path_len = nul;
        if path_len == 0 {
            return None;
        }
        let encoded_len = usize::from(flags & 0x0fff);
        if (encoded_len == 0x0fff && path_len < 0x0fff)
            || (encoded_len != 0x0fff && encoded_len != path_len)
        {
            return None;
        }
        let unpadded_end = path_start.checked_add(path_len)?.checked_add(1)?;
        let entry_len = unpadded_end.checked_sub(cursor)?;
        let padded_len = entry_len.checked_add(7)? & !7;
        let entry_end = cursor.checked_add(padded_len)?;
        let padding = raw.get(unpadded_end..entry_end)?;
        if padding.iter().any(|byte| *byte != 0) {
            return None;
        }
        let normalized_entry = normalized.get_mut(cursor..fixed_end)?;
        normalized_entry[0..24].fill(0);
        normalized_entry[28..40].fill(0);
        cursor = entry_end;
    }

    let mut tree_seen = false;
    while cursor < content_end {
        let header_end = cursor.checked_add(8)?;
        let signature = raw.get(cursor..cursor.checked_add(4)?)?;
        let extension_len = usize::try_from(u32::from_be_bytes(
            raw.get(cursor + 4..header_end)?.try_into().ok()?,
        ))
        .ok()?;
        if signature != b"TREE" || tree_seen {
            return None;
        }
        cursor = header_end.checked_add(extension_len)?;
        if cursor > content_end {
            return None;
        }
        tree_seen = true;
    }
    if cursor != content_end {
        return None;
    }
    let checksum = Sha1::digest(normalized.get(..content_end)?);
    normalized
        .get_mut(content_end..)?
        .copy_from_slice(&checksum[..]);
    Some(normalized)
}

#[cfg(test)]
mod tests {
    use super::normalize_v2;
    use sha1::{Digest, Sha1};

    fn checksum(bytes: &mut Vec<u8>) {
        let digest = Sha1::digest(bytes.as_slice());
        bytes.extend_from_slice(&digest[..]);
    }

    #[test]
    fn normalizes_only_verified_v2_stat_regions() {
        let mut index = b"DIRC\0\0\0\x02\0\0\0\0".to_vec();
        let mut entry = vec![0x5a; 62];
        entry[24..28].copy_from_slice(&0o100644u32.to_be_bytes());
        entry[40..60].fill(0x11);
        entry[60..62].copy_from_slice(&1u16.to_be_bytes());
        entry.extend_from_slice(b"x\0");
        assert_eq!(entry.len(), 64);
        index[8..12].copy_from_slice(&1u32.to_be_bytes());
        index.extend_from_slice(&entry);
        index.extend_from_slice(b"TREE\0\0\0\x07fixture");
        checksum(&mut index);
        let normalized = normalize_v2(&index).unwrap();
        assert_eq!(&normalized[12..36], &[0; 24]);
        assert_eq!(&normalized[36..40], &entry[24..28]);
        assert_eq!(&normalized[40..52], &[0; 12]);
        assert_eq!(
            &normalized[52..normalized.len() - 20],
            &index[52..index.len() - 20]
        );
        assert!(
            normalized
                .windows(15)
                .any(|window| window == b"TREE\0\0\0\x07fixture")
        );
        assert_ne!(normalized, index);
        assert_eq!(normalize_v2(&normalized).unwrap(), normalized);
    }

    #[test]
    fn malformed_or_unsupported_indexes_fall_back_raw() {
        assert!(normalize_v2(b"not a git index").is_none());

        let mut bad_checksum = b"DIRC\0\0\0\x02\0\0\0\0".to_vec();
        bad_checksum.extend_from_slice(&[0; 20]);
        assert!(normalize_v2(&bad_checksum).is_none());

        let mut sha256_index = b"DIRC\0\0\0\x02\0\0\0\0".to_vec();
        let sha256_checksum = sha2::Sha256::digest(sha256_index.as_slice());
        sha256_index.extend_from_slice(&sha256_checksum[..]);
        assert!(normalize_v2(&sha256_index).is_none());

        let mut unknown_extension = b"DIRC\0\0\0\x02\0\0\0\0".to_vec();
        unknown_extension.extend_from_slice(b"UNKN\0\0\0\0");
        checksum(&mut unknown_extension);
        assert!(normalize_v2(&unknown_extension).is_none());

        let mut split_or_sparse = b"DIRC\0\0\0\x03\0\0\0\0".to_vec();
        checksum(&mut split_or_sparse);
        assert!(normalize_v2(&split_or_sparse).is_none());
    }
}
