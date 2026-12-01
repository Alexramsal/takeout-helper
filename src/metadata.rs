use crate::plan;
use std::io::{self, Read, Write};

const EXIF: &[u8] = b"Exif\0\0";
const XMP: &[u8] = b"http://ns.adobe.com/xap/1.0/\0";
const EXTENDED_XMP: &[u8] = b"http://ns.adobe.com/xmp/extension/\0";

// Return the insertion point and only the APP1 segments that are absent.
// A malformed or exceptionally large header is left alone.
pub fn additions(mut jpeg: impl Read, timestamp: i64) -> io::Result<Option<(u64, Vec<u8>)>> {
    let mut header = Vec::new();
    jpeg.by_ref().take(1024 * 1024).read_to_end(&mut header)?;
    if !header.starts_with(&[0xff, 0xd8]) {
        return Ok(None);
    }
    let (mut cursor, mut insert, mut has_exif, mut has_xmp) = (2, 2, false, false);
    loop {
        if header.get(cursor) != Some(&0xff) {
            return Ok(None);
        }
        while header.get(cursor) == Some(&0xff) {
            cursor += 1;
        }
        let Some(&marker) = header.get(cursor) else { return Ok(None) };
        cursor += 1;
        if marker == 0xd9 {
            break;
        }
        if matches!(marker, 0x00 | 0x01 | 0xd0..=0xd8) {
            return Ok(None);
        }
        let Some(size) = header.get(cursor..cursor + 2) else { return Ok(None) };
        let length = usize::from(u16::from_be_bytes([size[0], size[1]]));
        if length < 2 { return Ok(None) }
        let Some(payload) = header.get(cursor + 2..cursor + length) else { return Ok(None) };
        if marker == 0xda {
            break;
        }
        if marker == 0xe0 && payload.starts_with(b"JFIF\0") && insert == 2 {
            insert = cursor + length;
        }
        if marker == 0xe1 {
            has_exif |= payload.starts_with(EXIF);
            has_xmp |= payload.starts_with(XMP) || payload.starts_with(EXTENDED_XMP);
        }
        cursor += length;
    }
    if has_exif && has_xmp { return Ok(None) }

    let (year, month, day) = plan::civil_date(timestamp.div_euclid(86_400));
    let seconds = timestamp.rem_euclid(86_400);
    let (hour, minute, second) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    let mut segments = Vec::new();
    if !has_exif {
        let mut payload = EXIF.to_vec();
        payload.extend(b"II\x2a\0\x08\0\0\0");
        // IFD0: Exif IFD pointer (26). Exif IFD: DateTimeOriginal (56), OffsetTimeOriginal (76).
        payload.extend(b"\x01\0\x69\x87\x04\0\x01\0\0\0\x1a\0\0\0\0\0\0\0");
        payload.extend(b"\x02\0\x11\x90\x02\0\x07\0\0\0\x4c\0\0\0\x03\x90\x02\0\x14\0\0\0\x38\0\0\0\0\0\0\0");
        write!(payload, "{year:04}:{month:02}:{day:02} {hour:02}:{minute:02}:{second:02}\0+00:00\0")?;
        segment(&mut segments, &payload);
    }
    if !has_xmp {
        let mut payload = XMP.to_vec();
        write!(payload, concat!(
            "<x:xmpmeta xmlns:x='adobe:ns:meta/'><rdf:RDF xmlns:rdf='http://www.w3.org/1999/02/22-rdf-syntax-ns#'>",
            "<rdf:Description rdf:about='' xmlns:exif='http://ns.adobe.com/exif/1.0/' ",
            "exif:DateTimeOriginal='{}'/></rdf:RDF></x:xmpmeta>"),
            format_args!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z"))?;
        segment(&mut segments, &payload);
    }
    Ok(Some((insert as u64, segments)))
}

fn segment(out: &mut Vec<u8>, payload: &[u8]) {
    out.extend([0xff, 0xe1]);
    out.extend(u16::try_from(payload.len() + 2).expect("fixed-size metadata").to_be_bytes());
    out.extend(payload);
}
