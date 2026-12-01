use std::{fs::File, io::{BufReader, Read}, path::Path, time::UNIX_EPOCH};

pub fn fallback(path: &Path, filename: &str) -> Option<(i64, &'static str)> {
    embedded(path)
        .or_else(|| filename_date(filename).map(|date| (date, "filename")))
        .or_else(|| {
            let modified = path.metadata().ok()?.modified().ok()?;
            let seconds = i64::try_from(modified.duration_since(UNIX_EPOCH).ok()?.as_secs()).ok()?;
            // Epoch and earlier mtimes are often extraction placeholders, not capture evidence.
            (1..=253_402_300_799).contains(&seconds).then_some((seconds, "filesystem"))
        })
}

fn embedded(path: &Path) -> Option<(i64, &'static str)> {
    let mut reader = BufReader::new(File::open(path).ok()?).take(1024 * 1024);
    let mut magic = [0; 2];
    reader.read_exact(&mut magic).ok()?;
    if matches!(&magic, b"II" | b"MM") {
        let mut tiff = magic.to_vec();
        reader.read_to_end(&mut tiff).ok()?;
        return exif(&tiff).map(|date| (date, "exif"));
    }
    if magic != [0xff, 0xd8] {
        return None;
    }
    let mut xmp_date = None;
    loop {
        let mut marker = [0; 1];
        if reader.read_exact(&mut marker).is_err() || marker[0] != 0xff {
            break;
        }
        while marker[0] == 0xff {
            if reader.read_exact(&mut marker).is_err() {
                return xmp_date.map(|date| (date, "xmp"));
            }
        }
        if matches!(marker[0], 0x00 | 0xd9 | 0xda) {
            break;
        }
        if matches!(marker[0], 0x01 | 0xd0..=0xd7) {
            continue;
        }
        let mut length = [0; 2];
        if reader.read_exact(&mut length).is_err() {
            break;
        }
        let Some(length) = u16::from_be_bytes(length).checked_sub(2) else { break };
        let mut payload = vec![0; usize::from(length)];
        if reader.read_exact(&mut payload).is_err() {
            break;
        }
        if marker[0] != 0xe1 {
            continue;
        }
        if let Some(tiff) = payload.strip_prefix(b"Exif\0\0") {
            if let Some(date) = exif(tiff) {
                return Some((date, "exif"));
            }
        }
        if xmp_date.is_none() {
            xmp_date = payload.strip_prefix(b"http://ns.adobe.com/xap/1.0/\0").and_then(xmp);
        }
    }
    xmp_date.map(|date| (date, "xmp"))
}

fn exif(tiff: &[u8]) -> Option<i64> {
    let little = match tiff.get(..2)? { b"II" => true, b"MM" => false, _ => return None };
    let u16_at = |offset: usize| {
        let value: [u8; 2] = tiff.get(offset..)?.get(..2)?.try_into().ok()?;
        Some(if little { u16::from_le_bytes(value) } else { u16::from_be_bytes(value) })
    };
    let u32_at = |offset: usize| {
        let value: [u8; 4] = tiff.get(offset..)?.get(..4)?.try_into().ok()?;
        Some(if little { u32::from_le_bytes(value) } else { u32::from_be_bytes(value) } as usize)
    };
    if u16_at(2)? != 42 { return None }
    let tag = |directory: usize, code: u16, kind: u16| {
        let count = usize::from(u16_at(directory)?);
        let start = directory.checked_add(2)?;
        let end = start.checked_add(count * 12)?;
        for (index, _) in tiff.get(start..end)?.chunks_exact(12).enumerate() {
            let base = start + index * 12;
            if u16_at(base)? == code && u16_at(base + 2)? == kind {
                return Some((u32_at(base + 4)?, base + 8));
            }
        }
        None
    };
    let ascii = |directory, code| {
        let (length, slot) = tag(directory, code, 2)?;
        let start = if length <= 4 { slot } else { u32_at(slot)? };
        tiff.get(start..)?.get(..length)?.strip_suffix(b"\0")
    };
    let root = u32_at(4)?;
    let (1, pointer) = tag(root, 0x8769, 4)? else { return None };
    let directory = u32_at(pointer)?;
    let date = ascii(directory, 0x9003)?;
    let offset = ascii(directory, 0x9011).unwrap_or_default();
    timestamp(date, b':', b' ', offset)
}

// Standard JPEG XMP shorthand attributes and simple text elements; no entity expansion.
fn xmp(packet: &[u8]) -> Option<i64> {
    let text = std::str::from_utf8(packet).ok()?;
    for key in ["exif:DateTimeOriginal", "xmp:CreateDate"] {
        for tag in text.split('<').skip(1).filter_map(|s| s.split_once('>')) {
            let (head, body) = tag;
            if head.starts_with(['!', '?', '/']) { continue }
            if head.split_ascii_whitespace().next() == Some(key) && body.starts_with(|c: char| c.is_ascii_digit()) {
                if let Some(value) = iso_date(body.as_bytes()) { return Some(value) }
            }
            // Match an attribute name at a whitespace boundary and require a quoted value.
            for (index, _) in head.match_indices(key) {
                if index == 0 || !head.as_bytes()[index - 1].is_ascii_whitespace() { continue }
                let value = head[index + key.len()..].trim_start().strip_prefix('=');
                let Some(value) = value.map(str::trim_start) else { continue };
                let Some(quote @ ('\'' | '"')) = value.chars().next() else { continue };
                if let Some((date, _)) = value[1..].split_once(quote) {
                    if let Some(seconds) = iso_date(date.as_bytes()) { return Some(seconds) }
                }
            }
        }
    }
    None
}

fn iso_date(value: &[u8]) -> Option<i64> {
    let clock = value.get(..19)?;
    let mut offset = &value[19..];
    if let Some(fraction) = offset.strip_prefix(b".") {
        let digits = fraction.iter().take_while(|b| b.is_ascii_digit()).count();
        if digits == 0 { return None }
        offset = &fraction[digits..];
    }
    timestamp(clock, b'-', b'T', offset)
}

fn filename_date(filename: &str) -> Option<i64> {
    let stem = filename.rsplit_once('.')?.0;
    let value = ["IMG_", "VID_", "PXL_", "DSC_"].into_iter()
        .find_map(|prefix| stem.strip_prefix(prefix)).unwrap_or(stem).as_bytes();
    let head = value.get(..15)?;
    if !matches!(head[8], b'_' | b'-') || value.get(15).is_some_and(u8::is_ascii_digit) {
        return None;
    }
    calendar(number(&head[..4])?, number(&head[4..6])?, number(&head[6..8])?,
        number(&head[9..11])?, number(&head[11..13])?, number(&head[13..15])?)
}

fn number(bytes: &[u8]) -> Option<i64> {
    bytes.iter().try_fold(0, |n, &b| b.is_ascii_digit().then(|| n * 10 + i64::from(b - b'0')))
}

fn timestamp(date: &[u8], separator: u8, join: u8, offset: &[u8]) -> Option<i64> {
    if date.len() != 19 || [date[4], date[7], date[10], date[13], date[16]] != [separator, separator, join, b':', b':'] {
        return None;
    }
    let seconds = calendar(number(&date[..4])?, number(&date[5..7])?, number(&date[8..10])?,
        number(&date[11..13])?, number(&date[14..16])?, number(&date[17..19])?)?;
    match offset {
        b"" | b"Z" => Some(seconds),
        [sign @ (b'+' | b'-'), h1, h2, b':', m1, m2] => {
            let hours = number(&[*h1, *h2])?;
            let minutes = number(&[*m1, *m2])?;
            if hours > 23 || minutes > 59 { return None }
            let delta = hours * 3600 + minutes * 60;
            let utc = if *sign == b'+' { seconds - delta } else { seconds + delta };
            (-62_135_596_800..=253_402_300_799).contains(&utc).then_some(utc)
        }
        _ => None,
    }
}

fn calendar(year: i64, month: i64, day: i64, hours: i64, minutes: i64, seconds: i64) -> Option<i64> {
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let lengths = [31, 28 + i64::from(leap), 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    if !(1..=9999).contains(&year) || !(1..=12).contains(&month) || !(1..=lengths[month as usize - 1]).contains(&day)
        || hours > 23 || minutes > 59 || seconds > 59 {
        return None;
    }
    let prior = year - 1;
    let days = prior * 365 + prior / 4 - prior / 100 + prior / 400
        + lengths[..month as usize - 1].iter().sum::<i64>() + day - 1 - 719_162;
    Some(days * 86_400 + hours * 3600 + minutes * 60 + seconds)
}
