//! A zip of stored files, written and read by hand: settings are small
//! and a zip writer is not worth a dependency. Reading also takes
//! deflated entries, so a zip re-saved by another tool still reads.

use std::io::Read as _;

/// The most a zip read here may hold, whole and per entry count.
const MOST_BYTES: usize = 64 * 1024 * 1024;
const MOST_ENTRIES: usize = 512;

/// `entries` as a zip of stored files, names in UTF-8.
pub(crate) fn zip_bytes(entries: &[(String, Vec<u8>)]) -> Option<Vec<u8>> {
    let mut out: Vec<u8> = Vec::new();
    let mut central: Vec<u8> = Vec::new();
    for (name, bytes) in entries {
        let size = u32::try_from(bytes.len()).ok()?;
        let name_len = u16::try_from(name.len()).ok()?;
        let offset = u32::try_from(out.len()).ok()?;
        let crc = crc32(bytes);
        out.extend_from_slice(&0x0403_4b50_u32.to_le_bytes());
        out.extend_from_slice(&20_u16.to_le_bytes());
        out.extend_from_slice(&0x0800_u16.to_le_bytes()); // UTF-8 names
        out.extend_from_slice(&0_u16.to_le_bytes()); // stored
        out.extend_from_slice(&0_u16.to_le_bytes());
        out.extend_from_slice(&0x21_u16.to_le_bytes()); // 1980-01-01
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&size.to_le_bytes());
        out.extend_from_slice(&size.to_le_bytes());
        out.extend_from_slice(&name_len.to_le_bytes());
        out.extend_from_slice(&0_u16.to_le_bytes());
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(bytes);
        central.extend_from_slice(&0x0201_4b50_u32.to_le_bytes());
        central.extend_from_slice(&20_u16.to_le_bytes());
        central.extend_from_slice(&20_u16.to_le_bytes());
        central.extend_from_slice(&0x0800_u16.to_le_bytes());
        central.extend_from_slice(&0_u16.to_le_bytes());
        central.extend_from_slice(&0_u16.to_le_bytes());
        central.extend_from_slice(&0x21_u16.to_le_bytes());
        central.extend_from_slice(&crc.to_le_bytes());
        central.extend_from_slice(&size.to_le_bytes());
        central.extend_from_slice(&size.to_le_bytes());
        central.extend_from_slice(&name_len.to_le_bytes());
        central.extend_from_slice(&[0_u8; 12]);
        central.extend_from_slice(&offset.to_le_bytes());
        central.extend_from_slice(name.as_bytes());
    }
    let count = u16::try_from(entries.len()).ok()?;
    let central_at = u32::try_from(out.len()).ok()?;
    let central_len = u32::try_from(central.len()).ok()?;
    out.extend_from_slice(&central);
    out.extend_from_slice(&0x0605_4b50_u32.to_le_bytes());
    out.extend_from_slice(&[0_u8; 4]);
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&central_len.to_le_bytes());
    out.extend_from_slice(&central_at.to_le_bytes());
    out.extend_from_slice(&0_u16.to_le_bytes());
    Some(out)
}

/// The entries of a zip, stored or deflated, each checked against its
/// CRC. `None` for anything that is not a whole, small zip.
pub(crate) fn unzip(bytes: &[u8]) -> Option<Vec<(String, Vec<u8>)>> {
    if bytes.len() > MOST_BYTES {
        return None;
    }
    // The end-of-directory record, with no comment or a short one.
    let end = (bytes.len().saturating_sub(22 + 65_535)..=bytes.len().saturating_sub(22))
        .rev()
        .find(|at| bytes.get(*at..*at + 4) == Some(&0x0605_4b50_u32.to_le_bytes()))?;
    let count = u16_at(bytes, end + 10)? as usize;
    if count > MOST_ENTRIES {
        return None;
    }
    let mut at = u32_at(bytes, end + 16)? as usize;
    let mut entries = Vec::with_capacity(count);
    let mut total = 0_usize;
    for _ in 0..count {
        if bytes.get(at..at + 4) != Some(&0x0201_4b50_u32.to_le_bytes()) {
            return None;
        }
        let method = u16_at(bytes, at + 10)?;
        let crc = u32_at(bytes, at + 16)?;
        let packed = u32_at(bytes, at + 20)? as usize;
        let size = u32_at(bytes, at + 24)? as usize;
        let name_len = u16_at(bytes, at + 28)? as usize;
        let extra_len = u16_at(bytes, at + 30)? as usize;
        let comment_len = u16_at(bytes, at + 32)? as usize;
        let local = u32_at(bytes, at + 42)? as usize;
        let name = String::from_utf8(bytes.get(at + 46..at + 46 + name_len)?.to_vec()).ok()?;
        at += 46 + name_len + extra_len + comment_len;
        // The local header repeats the name, and may carry an extra field.
        if bytes.get(local..local + 4) != Some(&0x0403_4b50_u32.to_le_bytes()) {
            return None;
        }
        let local_name = u16_at(bytes, local + 26)? as usize;
        let local_extra = u16_at(bytes, local + 28)? as usize;
        let data_at = local + 30 + local_name + local_extra;
        let packed_bytes = bytes.get(data_at..data_at + packed)?;
        let content = match method {
            0 => packed_bytes.to_vec(),
            8 => {
                let mut read = Vec::new();
                flate2::read::DeflateDecoder::new(packed_bytes)
                    .take((MOST_BYTES + 1) as u64)
                    .read_to_end(&mut read)
                    .ok()?;
                read
            }
            _ => return None,
        };
        if content.len() != size || crc32(&content) != crc {
            return None;
        }
        total += content.len();
        if total > MOST_BYTES {
            return None;
        }
        if !name.ends_with('/') {
            entries.push((name, content));
        }
    }
    Some(entries)
}

fn u16_at(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(bytes.get(at..at + 2)?.try_into().ok()?))
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

/// The CRC-32 (IEEE) a zip entry carries.
fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = !0_u32;
    for byte in bytes {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xedb8_8320 & 0_u32.wrapping_sub(crc & 1));
        }
    }
    !crc
}
