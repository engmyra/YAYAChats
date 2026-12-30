//! Moving a picked MP4's index (its `moov` box) ahead of its media (the
//! first `mdat` box), so the other side can start playing before the
//! whole file has downloaded — the "fast start" layout FFmpeg writes for
//! GIFs and video notes, which a picked file often lacks.
//!
//! The move is done in place on the bytes already read for sending: the
//! stretch from the first `mdat` to the end of `moov` is rotated so
//! `moov` comes first, and the chunk offsets inside it (`stco`/`co64`)
//! are shifted by the size of `moov` where their media moved with that
//! stretch. Nothing is copied and the file keeps its exact size. Every
//! check runs before any byte changes, so a file this cannot handle is
//! left byte-for-byte as it was and still sends.

use std::fmt;

/// Why a file's index was not moved. The bytes are untouched either way.
#[derive(Debug)]
pub(crate) enum FaststartError {
    /// The boxes do not parse: truncated, oversized or overlapping.
    Invalid(&'static str),
    /// The file parses but is a shape this does not reorder, such as a
    /// fragmented MP4, whose offsets live in more places than `stco`.
    Unsupported(&'static str),
}

impl fmt::Display for FaststartError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Invalid(why) => write!(f, "invalid MP4: {why}"),
            Self::Unsupported(why) => write!(f, "unsupported MP4: {why}"),
        }
    }
}

/// One box header: where the box starts, how long it is in all, and how
/// much of that is header.
#[derive(Debug, Clone, Copy)]
struct BoxHead {
    start: usize,
    size: usize,
    header: usize,
    kind: [u8; 4],
}

impl BoxHead {
    fn end(self) -> usize {
        self.start + self.size
    }

    fn payload(self) -> (usize, usize) {
        (self.start + self.header, self.end())
    }
}

/// One chunk offset inside `moov`: where its value sits in the file, how
/// wide it is, and what it must become once `moov` moves.
#[derive(Debug)]
struct ChunkOffset {
    at: usize,
    wide: bool,
    moved: u64,
}

/// Moves `bytes`' `moov` box before its first `mdat` box, fixing the
/// chunk offsets that point into the media that shifts. Returns whether
/// anything moved; `false` means the index was already first.
///
/// # Errors
///
/// Fails, leaving `bytes` untouched, when the boxes do not parse or the
/// file is a shape this does not reorder (fragmented, no index, chunk
/// offsets pointing outside the media, and the like).
pub(crate) fn faststart(bytes: &mut [u8]) -> Result<bool, FaststartError> {
    let boxes = parse_boxes(bytes, 0, bytes.len())?;
    let mut moov = None;
    let mut first_mdat = None;
    for head in &boxes {
        match &head.kind {
            b"moov" => {
                if moov.replace(*head).is_some() {
                    return Err(FaststartError::Unsupported("more than one moov box"));
                }
            }
            b"mdat" => {
                first_mdat.get_or_insert(head.start);
            }
            // A fragmented or segmented file keeps offsets in its
            // fragments too; moving only `moov` would break them.
            b"moof" | b"mfra" | b"sidx" | b"styp" => {
                return Err(FaststartError::Unsupported("fragmented MP4"));
            }
            _ => {}
        }
    }
    let moov = moov.ok_or(FaststartError::Unsupported("no moov box"))?;
    let first_mdat = first_mdat.ok_or(FaststartError::Unsupported("no mdat box"))?;
    if moov.start < first_mdat {
        return Ok(false);
    }

    // Everything is checked before any byte changes: the offsets are
    // gathered and their new values settled first, so a refusal below
    // still leaves the file exactly as picked.
    let mut offsets = Vec::new();
    let (payload_start, payload_end) = moov.payload();
    collect_offsets(bytes, payload_start, payload_end, 0, &mut offsets)?;
    let moov_size = u64::try_from(moov.size).unwrap_or(u64::MAX);
    for offset in &mut offsets {
        offset.moved = moved_value(offset.moved, first_mdat, moov, bytes.len(), moov_size)?;
        if !offset.wide && offset.moved > u64::from(u32::MAX) {
            return Err(FaststartError::Unsupported(
                "chunk offset no longer fits stco",
            ));
        }
    }

    for offset in &offsets {
        if offset.wide {
            bytes[offset.at..offset.at + 8].copy_from_slice(&offset.moved.to_be_bytes());
        } else {
            let value = u32::try_from(offset.moved).unwrap_or(u32::MAX);
            bytes[offset.at..offset.at + 4].copy_from_slice(&value.to_be_bytes());
        }
    }
    // The stretch holding the media and then the index, turned so the
    // index comes first. In place: no second copy of the file.
    bytes[first_mdat..moov.end()].rotate_right(moov.size);
    Ok(true)
}

/// Where a chunk offset `value` points once `moov` moves before the
/// first `mdat`: media between the two shifts by the size of `moov`,
/// media after `moov` stays where it is, and anything else — inside
/// `moov`, before the media, past the end of the file — is refused.
fn moved_value(
    value: u64,
    first_mdat: usize,
    moov: BoxHead,
    file_len: usize,
    moov_size: u64,
) -> Result<u64, FaststartError> {
    let first_mdat = u64::try_from(first_mdat).unwrap_or(u64::MAX);
    let moov_start = u64::try_from(moov.start).unwrap_or(u64::MAX);
    let moov_end = u64::try_from(moov.end()).unwrap_or(u64::MAX);
    let file_len = u64::try_from(file_len).unwrap_or(u64::MAX);
    if (first_mdat..moov_start).contains(&value) {
        value
            .checked_add(moov_size)
            .ok_or(FaststartError::Unsupported("chunk offset overflows"))
    } else if (moov_end..file_len).contains(&value) {
        Ok(value)
    } else {
        Err(FaststartError::Unsupported(
            "chunk offset points outside the media",
        ))
    }
}

/// The boxes tiling `bytes[start..end]`, checked to fit exactly: no
/// truncated header, no box running past its parent, no size smaller
/// than its own header.
fn parse_boxes(bytes: &[u8], start: usize, end: usize) -> Result<Vec<BoxHead>, FaststartError> {
    let mut boxes = Vec::new();
    let mut at = start;
    while at < end {
        if end - at < 8 {
            return Err(FaststartError::Invalid("truncated box header"));
        }
        let size32 = read_u32(bytes, at);
        let kind: [u8; 4] = bytes[at + 4..at + 8]
            .try_into()
            .map_err(|_| FaststartError::Invalid("truncated box header"))?;
        if !kind.iter().all(|byte| (0x20..=0x7e).contains(byte)) {
            return Err(FaststartError::Invalid("box type is not printable"));
        }
        let mut header = 8;
        let size = match size32 {
            // The real size follows the type, as a 64-bit number.
            1 => {
                header = 16;
                if end - at < header {
                    return Err(FaststartError::Invalid("truncated box header"));
                }
                let large = read_u64(bytes, at + 8);
                usize::try_from(large)
                    .map_err(|_| FaststartError::Invalid("box larger than this machine"))?
            }
            // The box runs to the end of its parent (the file, at the
            // top level).
            0 => end - at,
            size => usize::try_from(size).unwrap_or(usize::MAX),
        };
        if &kind == b"uuid" {
            header += 16;
        }
        if size < header || size > end - at {
            return Err(FaststartError::Invalid("box size does not fit"));
        }
        boxes.push(BoxHead {
            start: at,
            size,
            header,
            kind,
        });
        at += size;
    }
    Ok(boxes)
}

/// Gathers every `stco`/`co64` entry under `bytes[start..end]`, walking
/// the container boxes an index is built from. A fragmented index
/// (`mvex`) is refused, as its fragments carry their own offsets.
fn collect_offsets(
    bytes: &[u8],
    start: usize,
    end: usize,
    depth: usize,
    offsets: &mut Vec<ChunkOffset>,
) -> Result<(), FaststartError> {
    if depth > 16 {
        return Err(FaststartError::Invalid("boxes nested too deep"));
    }
    for head in parse_boxes(bytes, start, end)? {
        let (payload_start, payload_end) = head.payload();
        match &head.kind {
            b"stco" => read_offsets(bytes, payload_start, payload_end, false, offsets)?,
            b"co64" => read_offsets(bytes, payload_start, payload_end, true, offsets)?,
            b"mvex" => return Err(FaststartError::Unsupported("fragmented MP4")),
            // Only the path chunk offsets live on is walked. The rest
            // of the index — metadata and the like, whose box types are
            // not always printable — is skipped whole, never parsed.
            b"trak" | b"mdia" | b"minf" | b"stbl" => {
                collect_offsets(bytes, payload_start, payload_end, depth + 1, offsets)?;
            }
            _ => {}
        }
    }
    Ok(())
}

/// Reads the entries of one `stco` (`wide` false) or `co64` box payload:
/// version and flags, a count, then that many offsets.
fn read_offsets(
    bytes: &[u8],
    start: usize,
    end: usize,
    wide: bool,
    offsets: &mut Vec<ChunkOffset>,
) -> Result<(), FaststartError> {
    if end - start < 8 {
        return Err(FaststartError::Invalid("truncated chunk offset box"));
    }
    if bytes[start] != 0 {
        return Err(FaststartError::Unsupported("chunk offset box version"));
    }
    let count = usize::try_from(read_u32(bytes, start + 4)).unwrap_or(usize::MAX);
    let width = if wide { 8 } else { 4 };
    let needed = count
        .checked_mul(width)
        .and_then(|entries| entries.checked_add(8))
        .ok_or(FaststartError::Invalid("chunk offset count overflows"))?;
    if needed > end - start {
        return Err(FaststartError::Invalid("chunk offsets run past their box"));
    }
    for index in 0..count {
        let at = start + 8 + index * width;
        let value = if wide {
            read_u64(bytes, at)
        } else {
            u64::from(read_u32(bytes, at))
        };
        offsets.push(ChunkOffset {
            at,
            wide,
            moved: value,
        });
    }
    Ok(())
}

fn read_u32(bytes: &[u8], at: usize) -> u32 {
    u32::from_be_bytes(bytes[at..at + 4].try_into().unwrap_or_default())
}

fn read_u64(bytes: &[u8], at: usize) -> u64 {
    u64::from_be_bytes(bytes[at..at + 8].try_into().unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(value: usize) -> u64 {
        u64::try_from(value).unwrap_or_default()
    }

    /// A box of `kind` holding `payload`.
    fn bx(kind: [u8; 4], payload: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(
            &u32::try_from(payload.len() + 8)
                .unwrap_or(u32::MAX)
                .to_be_bytes(),
        );
        out.extend_from_slice(&kind);
        out.extend_from_slice(payload);
        out
    }

    fn ftyp() -> Vec<u8> {
        bx(*b"ftyp", b"isom\0\0\0\0isomiso2")
    }

    /// A `moov` whose one track's chunk offsets are `entries`, as `stco`
    /// or, when `wide`, `co64`.
    fn moov(entries: &[u64], wide: bool) -> Vec<u8> {
        let mut table = vec![0, 0, 0, 0];
        table.extend_from_slice(
            &u32::try_from(entries.len())
                .unwrap_or(u32::MAX)
                .to_be_bytes(),
        );
        for entry in entries {
            if wide {
                table.extend_from_slice(&entry.to_be_bytes());
            } else {
                table.extend_from_slice(&u32::try_from(*entry).unwrap_or(u32::MAX).to_be_bytes());
            }
        }
        let offsets = bx(if wide { *b"co64" } else { *b"stco" }, &table);
        bx(
            *b"moov",
            &bx(
                *b"trak",
                &bx(*b"mdia", &bx(*b"minf", &bx(*b"stbl", &offsets))),
            ),
        )
    }

    /// The box types of `bytes`, top level, in order.
    fn kinds(bytes: &[u8]) -> Vec<[u8; 4]> {
        parse_boxes(bytes, 0, bytes.len())
            .map_or_default(|boxes| boxes.iter().map(|head| head.kind).collect())
    }

    /// The chunk offsets stored in the `moov` of `bytes`.
    fn stored_offsets(bytes: &[u8]) -> Vec<u64> {
        let boxes = parse_boxes(bytes, 0, bytes.len()).unwrap_or_default();
        let Some(head) = boxes.iter().find(|head| &head.kind == b"moov") else {
            return Vec::new();
        };
        let (start, end) = head.payload();
        let mut offsets = Vec::new();
        collect_offsets(bytes, start, end, 0, &mut offsets).unwrap_or_default();
        offsets.iter().map(|offset| offset.moved).collect()
    }

    #[test]
    fn moves_moov_before_mdat_and_fixes_stco() {
        let head = ftyp();
        let media = bx(*b"mdat", b"CHUNK-ONECHUNK-TWO");
        let chunk_one = head.len() + 8;
        let chunk_two = chunk_one + 9;
        let index = moov(&[at(chunk_one), at(chunk_two)], false);
        let moov_size = index.len();
        let mut bytes = [head, media, index].concat();
        let size = bytes.len();

        assert!(matches!(faststart(&mut bytes), Ok(true)));
        assert_eq!(bytes.len(), size);
        assert_eq!(kinds(&bytes), [*b"ftyp", *b"moov", *b"mdat"]);
        let moved = stored_offsets(&bytes);
        assert_eq!(
            moved,
            [at(chunk_one + moov_size), at(chunk_two + moov_size)]
        );
        // The offsets still point at their chunks.
        let at = usize::try_from(moved[0]).unwrap_or(usize::MAX);
        assert_eq!(&bytes[at..at + 9], b"CHUNK-ONE");
        let at = usize::try_from(moved[1]).unwrap_or(usize::MAX);
        assert_eq!(&bytes[at..at + 9], b"CHUNK-TWO");
    }

    #[test]
    fn fixes_co64_and_leaves_media_after_moov_where_it_is() {
        let head = ftyp();
        let first = bx(*b"mdat", b"FIRST-CHUNK");
        let chunk_one = head.len() + 8;
        // The second chunk sits in an `mdat` after the index; that media
        // does not move, so its offset must not change.
        let index_len = moov(&[0, 0], true).len();
        let second_at = head.len() + first.len() + index_len;
        let chunk_two = second_at + 8;
        let index = moov(&[at(chunk_one), at(chunk_two)], true);
        let second = bx(*b"mdat", b"SECOND-CHUNK");
        let mut bytes = [head, first, index, second].concat();

        assert!(matches!(faststart(&mut bytes), Ok(true)));
        assert_eq!(kinds(&bytes), [*b"ftyp", *b"moov", *b"mdat", *b"mdat"]);
        let moved = stored_offsets(&bytes);
        assert_eq!(moved, [at(chunk_one + index_len), at(chunk_two)]);
        let at = usize::try_from(moved[0]).unwrap_or(usize::MAX);
        assert_eq!(&bytes[at..at + 11], b"FIRST-CHUNK");
        let at = usize::try_from(moved[1]).unwrap_or(usize::MAX);
        assert_eq!(&bytes[at..at + 12], b"SECOND-CHUNK");
    }

    #[test]
    fn an_index_already_first_is_left_alone() {
        let head = ftyp();
        let index_len = moov(&[0], false).len();
        let chunk = head.len() + index_len + 8;
        let bytes = [head, moov(&[at(chunk)], false), bx(*b"mdat", b"CHUNK")].concat();
        let mut moved = bytes.clone();
        assert!(matches!(faststart(&mut moved), Ok(false)));
        assert_eq!(moved, bytes);
    }

    #[test]
    fn a_large_size_mdat_moves_too() {
        let head = ftyp();
        let mut media = Vec::new();
        media.extend_from_slice(&1_u32.to_be_bytes());
        media.extend_from_slice(b"mdat");
        media.extend_from_slice(&27_u64.to_be_bytes());
        media.extend_from_slice(b"CHUNK-DATA!");
        let chunk = head.len() + 16;
        let index = moov(&[at(chunk)], false);
        let moov_size = index.len();
        let mut bytes = [head, media, index].concat();

        assert!(matches!(faststart(&mut bytes), Ok(true)));
        assert_eq!(kinds(&bytes), [*b"ftyp", *b"moov", *b"mdat"]);
        let moved = stored_offsets(&bytes);
        assert_eq!(moved, [at(chunk + moov_size)]);
        let at = usize::try_from(moved[0]).unwrap_or(usize::MAX);
        assert_eq!(&bytes[at..at + 11], b"CHUNK-DATA!");
    }

    #[test]
    fn refused_files_are_left_byte_for_byte() {
        let head = ftyp();
        let media = bx(*b"mdat", b"CHUNK");
        let chunk = head.len() + 8;
        let cases: Vec<Vec<u8>> = vec![
            // Not boxes at all.
            b"this is not an mp4 file at all".to_vec(),
            // No index.
            [head.clone(), media.clone()].concat(),
            // No media.
            [head.clone(), moov(&[at(chunk)], false)].concat(),
            // Fragmented: a `moof` beside the index.
            [
                head.clone(),
                media.clone(),
                bx(*b"moof", b"\0\0\0\0"),
                moov(&[at(chunk)], false),
            ]
            .concat(),
            // Two indexes.
            [
                head.clone(),
                media.clone(),
                moov(&[at(chunk)], false),
                moov(&[at(chunk)], false),
            ]
            .concat(),
            // A chunk offset pointing into the index itself.
            [
                head.clone(),
                media.clone(),
                moov(&[at(head.len() + media.len() + 4)], false),
            ]
            .concat(),
            // A chunk offset past the end of the file.
            [head.clone(), media.clone(), moov(&[999_999], false)].concat(),
            // A truncated last box.
            [head, media, moov(&[at(chunk)], false), vec![0, 0, 0]].concat(),
        ];
        for case in cases {
            let mut bytes = case.clone();
            assert!(faststart(&mut bytes).is_err(), "accepted {case:?}");
            assert_eq!(bytes, case);
        }
    }

    #[test]
    fn a_lying_chunk_count_is_refused_untouched() {
        // The `stco` claims three entries but holds one.
        let mut table = vec![0, 0, 0, 0];
        table.extend_from_slice(&3_u32.to_be_bytes());
        table.extend_from_slice(&24_u32.to_be_bytes());
        let index = bx(
            *b"moov",
            &bx(
                *b"trak",
                &bx(
                    *b"mdia",
                    &bx(*b"minf", &bx(*b"stbl", &bx(*b"stco", &table))),
                ),
            ),
        );
        let bytes = [ftyp(), bx(*b"mdat", b"CHUNK"), index].concat();
        let mut moved = bytes.clone();
        assert!(faststart(&mut moved).is_err());
        assert_eq!(moved, bytes);
    }
}
