//! Make a photo ready for a model: upright, smaller, JPEG, no metadata.

use std::fs;
use std::path::Path;
use std::process::Command;
use std::time::Duration;

use anyhow::{Context, Result, bail};

use crate::files;

const LONG_EDGE: u32 = 2000;

/// The ffmpeg filters that undo an EXIF orientation.
fn upright(orientation: u16) -> Option<&'static str> {
    match orientation {
        2 => Some("hflip"),
        3 => Some("hflip,vflip"),
        4 => Some("vflip"),
        5 => Some("transpose=0"),
        6 => Some("transpose=1"),
        7 => Some("transpose=3"),
        8 => Some("transpose=2"),
        _ => None,
    }
}

/// The EXIF orientation of a JPEG; 1 (upright) if it states none.
fn orientation(data: &[u8]) -> u16 {
    find_orientation(data).unwrap_or(1)
}

/// `?` returns `None` as soon as the file is shorter than it claims to be.
fn find_orientation(data: &[u8]) -> Option<u16> {
    if !data.starts_with(b"\xff\xd8") {
        return None;
    }
    let mut at = 2;
    // Walk the segments until the pixels start (0xDA).
    while *data.get(at)? == 0xFF && *data.get(at + 1)? != 0xDA {
        let length = usize::from(u16::from_be_bytes([*data.get(at + 2)?, *data.get(at + 3)?]));
        let end = (at + 2 + length).min(data.len());
        let segment = data.get(at + 4..end).unwrap_or_default();
        if data[at + 1] == 0xE1
            && let Some(tiff) = segment.strip_prefix(b"Exif\0\0")
        {
            return tiff_orientation(tiff);
        }
        at += 2 + length;
    }
    None
}

/// EXIF data is a small TIFF file, in either byte order.
fn tiff_orientation(tiff: &[u8]) -> Option<u16> {
    let little = match tiff.get(..2)? {
        b"II" => true,
        b"MM" => false,
        _ => return None,
    };
    let u16_at = |at: usize| -> Option<u16> {
        let bytes = tiff.get(at..at.checked_add(2)?)?.try_into().ok()?;
        Some(if little {
            u16::from_le_bytes(bytes)
        } else {
            u16::from_be_bytes(bytes)
        })
    };
    let u32_at = |at: usize| -> Option<u32> {
        let bytes = tiff.get(at..at.checked_add(4)?)?.try_into().ok()?;
        Some(if little {
            u32::from_le_bytes(bytes)
        } else {
            u32::from_be_bytes(bytes)
        })
    };
    let directory = usize::try_from(u32_at(4)?).ok()?;
    let count = usize::from(u16_at(directory)?);
    // Entries are 12 bytes each; tag 0x112 is the orientation.
    for index in 0..count {
        let entry = directory.checked_add(2 + 12 * index)?;
        if u16_at(entry)? == 0x112 {
            return u16_at(entry + 8);
        }
    }
    None
}

/// The picture in `path` as JPEG bytes.
pub fn prepare(path: &Path) -> Result<Vec<u8>> {
    let scale = format!(
        "scale=w='min({LONG_EDGE},iw)':h='min({LONG_EDGE},ih)'\
         :force_original_aspect_ratio=decrease"
    );
    let data = fs::read(path).with_context(|| format!("cannot read {}", path.display()))?;
    let filters = match upright(orientation(&data)) {
        Some(turn) => format!("{turn},{scale}"),
        None => scale,
    };
    let mut input = std::ffi::OsString::from("file:");
    input.push(path);

    let mut command = Command::new("ffmpeg");
    command
        .args(["-v", "error", "-nostdin"])
        // The file came by mail: let it reach no other resource.
        .args(["-protocol_whitelist", "file", "-noautorotate"])
        .arg("-i")
        .arg(input)
        .args(["-vf", &filters])
        .args(["-frames:v", "1", "-q:v", "3", "-map_metadata", "-1"])
        .args(["-f", "mjpeg", "pipe:1"]);
    let result =
        files::output(&mut command, Duration::from_secs(120)).context("cannot run ffmpeg")?;
    if !result.status.success() || result.stdout.is_empty() {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let error = String::from_utf8_lossy(&result.stderr);
        bail!("cannot read the picture {name}: {}", error.trim());
    }
    Ok(result.stdout)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use tempfile::TempDir;

    fn jpeg_size(data: &[u8]) -> (u16, u16) {
        let at = data.windows(2).position(|w| w == b"\xff\xc0").unwrap();
        let number = |i| u16::from_be_bytes([data[i], data[i + 1]]);
        (number(at + 7), number(at + 5)) // width, height
    }

    /// A 4000x2000 photo that says it is to be shown turned.
    fn photo(turned: u16) -> (TempDir, PathBuf) {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("p.jpg");
        let status = Command::new("ffmpeg")
            .args([
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "color=red:size=4000x2000",
            ])
            .args(["-frames:v", "1"])
            .arg(&path)
            .status()
            .unwrap();
        assert!(status.success());
        // A TIFF header and one directory with one entry.
        let mut tiff = b"II*\0".to_vec();
        tiff.extend(8u32.to_le_bytes());
        tiff.extend(1u16.to_le_bytes());
        tiff.extend(0x112u16.to_le_bytes());
        tiff.extend(3u16.to_le_bytes());
        tiff.extend(1u32.to_le_bytes());
        tiff.extend(turned.to_le_bytes());
        tiff.extend([0; 6]);
        let exif = [b"Exif\0\0".as_slice(), &tiff].concat();
        let data = fs::read(&path).unwrap();
        let length = (exif.len() as u16 + 2).to_be_bytes();
        let marked = [&data[..2], b"\xff\xe1", &length, &exif, &data[2..]].concat();
        fs::write(&path, marked).unwrap();
        (tmp, path)
    }

    #[test]
    fn downscales() {
        let (_tmp, path) = photo(1);
        assert_eq!(jpeg_size(&prepare(&path).unwrap()), (2000, 1000));
    }

    #[test]
    fn turns_upright_exactly_once() {
        let (_tmp, path) = photo(6);
        assert_eq!(orientation(&fs::read(&path).unwrap()), 6);
        let result = prepare(&path).unwrap();
        assert_eq!(jpeg_size(&result), (1000, 2000));
        assert_eq!(orientation(&result), 1);
    }

    #[test]
    fn damaged_exif_counts_as_upright() {
        for data in [
            b"\xff\xd8\xff".as_slice(),
            b"\xff\xd8\xff\xe1\xff\xffExif\0\0II*\0\xff\xff\xff\xff",
            b"\xff\xd8\xff\xe1\x00\x00",
        ] {
            assert_eq!(orientation(data), 1);
        }
    }

    #[test]
    fn unreadable_picture() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("bad.jpg");
        fs::write(&path, "nonsense").unwrap();
        assert!(prepare(&path).is_err());
    }
}
