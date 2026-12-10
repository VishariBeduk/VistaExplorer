//! Content preview (port of `FileProcessing`, `FileReader` and `FileExtensions`).
//!
//! Everything here runs on the preview worker thread; the result is a plain
//! `Output` value that the UI thread turns into Slint models.

use crate::files::{format_time, group_digits};
use slint::{Rgba8Pixel, SharedPixelBuffer};
use std::io::Read;
use std::path::Path;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    Preview,
    Binary,
    FullText,
    Extracted,
    Properties,
}

impl Mode {
    pub fn from_index(i: i32) -> Self {
        match i {
            1 => Mode::Binary,
            2 => Mode::FullText,
            3 => Mode::Extracted,
            4 => Mode::Properties,
            _ => Mode::Preview,
        }
    }
}

/// Colors of `StartVista.Model.Binary.Col`; the index is mapped to a theme color in Slint.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Col {
    White = 0,
    #[allow(dead_code)]
    Red = 1,
    Green = 2,
    #[allow(dead_code)]
    Blue = 3,
    #[allow(dead_code)]
    Brown = 4,
    Cyan = 5,
    #[allow(dead_code)]
    Gray = 6,
}

pub type RichLine = Vec<(String, Col)>;

pub enum Output {
    /// Proportional, word-wrapped text, one entry per line.
    Lines(Vec<String>),
    /// Monospaced, unwrapped text (hex dump).
    Mono(String),
    Rich(Vec<RichLine>),
    Image(SharedPixelBuffer<Rgba8Pixel>),
    Message(String),
}

const IMAGE_EXTENSIONS: &[&str] = &["jpg", "jpeg", "png", "gif", "bmp", "tif", "cr2", "nef", "rw2", "orf"];

const TEXT_EXTENSIONS: &[&str] = &[
    // from the original StartVista list
    "txt", "cs", "cpp", "h", "url", "ini", "log", "bat", "sql", "cmd", "inf", "js", "json", "reg",
    "xaml", "aspx", "php", "css", "rb", "xml", "config", "xsd", "xsx", "htm", "html", "mht",
    "manifest", "edi", "ts", "scss", "ps1",
    // common on Linux
    "rs", "toml", "md", "py", "sh", "c", "hpp", "yaml", "yml", "conf", "cfg", "csv", "slint",
    "desktop", "service", "lock", "java", "go", "kt", "svg",
];

const MAX_EXTRACT_BYTES: usize = 100_000; // FileReader Limits.MaxFileLength
const MAX_DUMP_BYTES: usize = 64 * 1024;
const MAX_TEXT_BYTES: usize = 1024 * 1024;
const MAX_IMAGE_SIDE: u32 = 4096;

fn ext_of(path: &Path) -> String {
    path.extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default()
}

pub fn is_image_file(path: &Path) -> bool {
    IMAGE_EXTENSIONS.contains(&ext_of(path).as_str())
}

pub fn is_text_file(path: &Path) -> bool {
    TEXT_EXTENSIONS.contains(&ext_of(path).as_str())
}

/// Build the preview for `path` in `mode` (port of `PreparePreview`).
pub fn build(path: &Path, mode: Mode) -> Output {
    match mode {
        Mode::Preview => {
            if is_image_file(path) {
                match decode_image(path) {
                    Ok(img) => Output::Image(img),
                    Err(e) => Output::Message(format!("No image preview available\n\n{e}")),
                }
            } else {
                text_output(text_content(path))
            }
        }
        Mode::Binary => match read_head(path, MAX_DUMP_BYTES) {
            Ok((buf, total)) => Output::Mono(hex_dump(&buf, total)),
            Err(e) => Output::Message(format!("Unable to read file\n\n{e}")),
        },
        Mode::FullText => text_output(full_text(path)),
        Mode::Extracted => text_output(text_content(path)),
        Mode::Properties => Output::Rich(rich_properties(path)),
    }
}

fn text_output(r: std::io::Result<String>) -> Output {
    match r {
        Ok(s) if s.is_empty() => Output::Message("No text content".into()),
        Ok(s) => Output::Lines(s.lines().map(str::to_owned).collect()),
        Err(e) => Output::Message(format!("Unable to read file\n\n{e}")),
    }
}

/// `GetTextContent`: full text for text files, extracted text otherwise.
fn text_content(path: &Path) -> std::io::Result<String> {
    if is_text_file(path) {
        full_text(path)
    } else {
        let (buf, _) = read_head(path, MAX_EXTRACT_BYTES)?;
        Ok(extracted_text(&buf))
    }
}

/// Read at most `max` bytes; also returns the total file length.
fn read_head(path: &Path, max: usize) -> std::io::Result<(Vec<u8>, u64)> {
    let f = std::fs::File::open(path)?;
    let total = f.metadata()?.len();
    let mut buf = Vec::with_capacity(max.min(total as usize));
    f.take(max as u64).read_to_end(&mut buf)?;
    Ok((buf, total))
}

/// `GetFullTextContent`: decode the file as text (BOM aware, like StreamReader).
pub fn full_text(path: &Path) -> std::io::Result<String> {
    let (buf, total) = read_head(path, MAX_TEXT_BYTES)?;
    let mut text = decode_text(&buf);
    if total > buf.len() as u64 {
        text.push_str(&format!(
            "\n\n… truncated: showing the first {} of {} bytes",
            group_digits(buf.len() as u64),
            group_digits(total)
        ));
    }
    Ok(text)
}

pub fn decode_text(buf: &[u8]) -> String {
    let utf16 = |bytes: &[u8], le: bool| {
        let units: Vec<u16> = bytes
            .chunks_exact(2)
            .map(|c| if le { u16::from_le_bytes([c[0], c[1]]) } else { u16::from_be_bytes([c[0], c[1]]) })
            .collect();
        String::from_utf16_lossy(&units)
    };
    if let Some(rest) = buf.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        String::from_utf8_lossy(rest).into_owned()
    } else if let Some(rest) = buf.strip_prefix(&[0xFF, 0xFE]) {
        utf16(rest, true)
    } else if let Some(rest) = buf.strip_prefix(&[0xFE, 0xFF]) {
        utf16(rest, false)
    } else {
        String::from_utf8_lossy(buf).into_owned()
    }
}

/// `FileReader.GetExtractedText`: collect runs of printable ASCII that start
/// with more than `threshold` letters. 0x00 bytes are skipped ("lazy unicode").
pub fn extracted_text(buf: &[u8]) -> String {
    const THRESHOLD: usize = 5;
    let mut content = String::new();
    let mut line = String::new();
    let mut text_mode = false;
    let mut found = 0usize;

    for &b in buf {
        if b == 0x00 {
            continue;
        }
        if b.is_ascii_alphabetic() {
            if found == 0 {
                line.clear();
            }
            text_mode = true;
            found += 1;
            line.push(b as char);
        } else if text_mode && found > THRESHOLD {
            if (0x20..0x7F).contains(&b) {
                found += 1;
                line.push(b as char);
            } else if b == 0x0A {
                found += 1;
                line.push('\n');
            } else {
                text_mode = false;
                line.push(' ');
                content.push_str(&line);
                found = 0;
                line.clear();
            }
        } else {
            found = 0;
        }
    }
    if found > THRESHOLD {
        content.push_str(&line);
    }
    content
}

/// `FileProcessing.GetBinaryDump`: 32 bytes per line, `{pos:X8}  HEX  ASCII`.
/// `buf` holds the first (at most 64 KiB) bytes, `total` is the file length.
pub fn hex_dump(buf: &[u8], total: u64) -> String {
    const LINE: usize = 32;
    let finished = total <= MAX_DUMP_BYTES as u64;
    let size = buf.len().min(MAX_DUMP_BYTES);
    let mut out = String::with_capacity(size / LINE * 110 + 120);

    let ascii = |b: u8| if (0x20..=0x7E).contains(&b) { b as char } else { '.' };

    let full = size / LINE;
    for j in 0..full {
        let pos = j * LINE;
        let row = &buf[pos..pos + LINE];
        out.push_str(&format!("{pos:08X}  "));
        row.iter().for_each(|b| out.push_str(&format!("{b:02X}")));
        out.push_str("  ");
        row.iter().for_each(|&b| out.push(ascii(b)));
        out.push('\n');
    }
    if finished {
        let rem = size % LINE;
        if rem > 0 {
            let pos = full * LINE;
            let row = &buf[pos..pos + rem];
            out.push_str(&format!("{pos:08X}  "));
            row.iter().for_each(|b| out.push_str(&format!("{b:02X}")));
            out.push_str(&"  ".repeat(LINE - rem));
            out.push_str("  ");
            row.iter().for_each(|&b| out.push(ascii(b)));
            out.push('\n');
        }
    } else {
        out.push_str("  dump break ...\n");
    }
    out
}

/// `FileProcessing.GetRichProperties` (generic part only).
pub fn rich_properties(path: &Path) -> Vec<RichLine> {
    let mut lines: Vec<RichLine> = vec![vec![("File".into(), Col::Green)]];
    let prop = |label: &str, value: String| -> RichLine {
        vec![(format!("{label:<16}: "), Col::White), (value, Col::Cyan)]
    };

    let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let ext = path.extension().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let dir = path.parent().map(|p| p.display().to_string()).unwrap_or_default();
    lines.push(prop("  Name", stem));
    lines.push(prop("  Extension", ext));
    lines.push(prop("  Directory", dir));

    match std::fs::metadata(path) {
        Ok(md) => {
            const FMT: &str = "%Y/%m/%d  %H:%M:%S";
            lines.push(prop("  Size", format!("{} bytes", group_digits(md.len()))));
            let created = format_time(md.created().ok(), FMT);
            lines.push(prop("  Created", if created.is_empty() { "unknown".into() } else { created }));
            lines.push(prop("  Modified", format_time(md.modified().ok(), FMT)));
            lines.push(prop("  Permissions", permissions(&md)));
            let kind = if is_image_file(path) {
                "image"
            } else if is_text_file(path) {
                "text"
            } else {
                "binary"
            };
            lines.push(prop("  Type", kind.into()));
        }
        Err(e) => lines.push(vec![(format!("  {e}"), Col::Red)]),
    }
    lines.push(vec![(String::new(), Col::White)]);
    lines
}

fn permissions(md: &std::fs::Metadata) -> String {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let mode = md.permissions().mode();
    let mut s = String::with_capacity(9);
    for shift in [6, 3, 0] {
        let bits = (mode >> shift) & 7;
        s.push(if bits & 4 != 0 { 'r' } else { '-' });
        s.push(if bits & 2 != 0 { 'w' } else { '-' });
        s.push(if bits & 1 != 0 { 'x' } else { '-' });
    }
    format!("{s} ({:o})  uid {} gid {}", mode & 0o7777, md.uid(), md.gid())
}

fn decode_image(path: &Path) -> anyhow::Result<SharedPixelBuffer<Rgba8Pixel>> {
    Ok(to_pixel_buffer(open_image(path)?, MAX_IMAGE_SIDE))
}

/// Decode an image file, detecting the format from its content.
pub fn open_image(path: &Path) -> anyhow::Result<image::DynamicImage> {
    Ok(image::ImageReader::open(path)?.with_guessed_format()?.decode()?)
}

/// Convert for display, downscaling so neither side exceeds `max_side`.
pub fn to_pixel_buffer(img: image::DynamicImage, max_side: u32) -> SharedPixelBuffer<Rgba8Pixel> {
    let img = if img.width() > max_side || img.height() > max_side {
        img.resize(max_side, max_side, image::imageops::FilterType::Triangle)
    } else {
        img
    };
    let rgba = img.to_rgba8();
    SharedPixelBuffer::clone_from_slice(rgba.as_raw(), rgba.width(), rgba.height())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_dump_full_lines_and_remainder() {
        let buf: Vec<u8> = (0..40u8).map(|i| i + 0x30).collect();
        let d = hex_dump(&buf, buf.len() as u64);
        let lines: Vec<&str> = d.lines().collect();
        assert_eq!(lines.len(), 2);
        assert!(lines[0].starts_with("00000000  303132"));
        assert!(lines[0].ends_with("  0123456789:;<=>?@ABCDEFGHIJKLMNO"));
        // remainder line: 8 bytes, hex padded to 32 columns
        let expected = format!("00000020  {}{}  PQRSTUVW", "5051525354555657", "  ".repeat(24));
        assert_eq!(lines[1], expected);
    }

    #[test]
    fn hex_dump_non_printable_and_break() {
        let buf = vec![0u8; MAX_DUMP_BYTES];
        let d = hex_dump(&buf, MAX_DUMP_BYTES as u64 + 1);
        assert_eq!(d.lines().count(), MAX_DUMP_BYTES / 32 + 1);
        assert!(d.lines().next().unwrap().ends_with(&".".repeat(32)));
        assert_eq!(d.lines().last().unwrap(), "  dump break ...");
    }

    #[test]
    fn extracted_text_rules() {
        // short words (<= 5 letters before a non-letter) are dropped
        assert_eq!(extracted_text(b"\x01abc\x02"), "");
        // a run needs > 5 letters before punctuation/space is accepted
        assert_eq!(extracted_text(b"\x01Hello World!\x02xx"), "");
        // long run terminated by a control byte gets a trailing space
        assert_eq!(extracted_text(b"\x01Program files!\x02xx"), "Program files! ");
        // NUL bytes are skipped (UTF-16LE text)
        assert_eq!(extracted_text(b"P\0r\0o\0g\0r\0a\0m\0\x01"), "Program ");
        // newline is kept inside a run, run at EOF is flushed
        assert_eq!(extracted_text(b"Abcdefg\nhij"), "Abcdefg\nhij");
        // a punctuation before reaching the threshold resets the run
        assert_eq!(extracted_text(b"abc.defghi\x01"), "defghi ");
    }

    #[test]
    fn decode_boms() {
        assert_eq!(decode_text(b"\xEF\xBB\xBFhi"), "hi");
        assert_eq!(decode_text(b"\xFF\xFEh\0i\0"), "hi");
        assert_eq!(decode_text(b"\xFE\xFF\0h\0i"), "hi");
    }

    #[test]
    fn extension_lists() {
        assert!(is_image_file(Path::new("a/B.JPG")));
        assert!(is_text_file(Path::new("x.cs")));
        assert!(!is_text_file(Path::new("x.bin")));
        assert!(!is_image_file(Path::new("noext")));
    }
}
