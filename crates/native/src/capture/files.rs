//! Explicit, single-file clipboard transfers. Only the content crosses the tunnel.
//! The selected file's path and name are never placed on either clipboard.
use super::transfer::{MAX_BYTES, MAX_TEXT, shareable};
use anyhow::{Context, Result, bail, ensure};
use devicesteer_core::Clipboard;
use std::{io::Read, path::Path};

#[derive(Debug, PartialEq)]
enum Kind {
    Text,
    Png,
    Jpeg,
}

fn kind(path: &Path) -> Option<Kind> {
    match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
        "txt" | "md" | "csv" => Some(Kind::Text),
        "png" => Some(Kind::Png),
        "jpg" | "jpeg" => Some(Kind::Jpeg),
        _ => None,
    }
}

pub fn eligible(path: &Path) -> bool {
    kind(path).is_some()
}

// Recognize the pasteboard service's three image representations. File names are
// generated locally with a fixed extension. Never trust a filename from a device.
fn encoding(bytes: &[u8]) -> Option<(&'static str, &'static str)> {
    if bytes.len() < 12 {
        return None;
    }
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") && bytes.get(12..16) == Some(b"IHDR") {
        Some(("public.png", "png"))
    } else if bytes.starts_with(&[255, 216, 255]) {
        Some(("public.jpeg", "jpg"))
    } else if bytes.starts_with(b"II*\0") || bytes.starts_with(b"MM\0*") {
        Some(("public.tiff", "tiff"))
    } else {
        None
    }
}

/// Reuse the encoded buffer. A decoded 48 MP image alone would cost ~183 MiB.
pub fn export_payload(value: Clipboard) -> Result<(&'static str, Vec<u8>)> {
    ensure!(shareable(&value), "unsupported clipboard");
    match value {
        Clipboard::Text(text) => Ok(("txt", text.into_bytes())),
        Clipboard::Image { uti, bytes } => {
            let (expected, extension) = encoding(&bytes).context("unrecognized image")?;
            ensure!(uti == expected, "mismatched clipboard type");
            Ok((extension, bytes))
        }
        _ => bail!("empty clipboard"),
    }
}

fn parse(k: Kind, data: Vec<u8>) -> Result<Clipboard> {
    let item = match k {
        Kind::Text => {
            let mut text = String::from_utf8(data)?;
            if text.starts_with('\u{feff}') {
                text.drain(..3);
            }
            Clipboard::Text(text)
        }
        Kind::Png | Kind::Jpeg => {
            let (uti, ext) = encoding(&data).context("unrecognized file contents")?;
            ensure!(
                matches!((k, ext), (Kind::Png, "png") | (Kind::Jpeg, "jpg")),
                "incorrect image type"
            );
            Clipboard::Image {
                uti: uti.into(),
                bytes: data,
            }
        }
    };
    ensure!(shareable(&item), "unsupported clipboard data");
    Ok(item)
}

pub fn read_drop(path: &Path) -> Result<Clipboard> {
    let k = kind(path).context("unsupported file")?;
    let limit = if k == Kind::Text { MAX_TEXT } else { MAX_BYTES };
    let meta = path.symlink_metadata()?;
    ensure!(
        meta.is_file() && meta.len() <= limit as u64,
        "single local file required"
    );
    let file = std::fs::File::open(path)?;
    ensure!(file.metadata()?.is_file(), "single file required");
    let mut data = Vec::new();
    file.take(limit as u64 + 1).read_to_end(&mut data)?;
    ensure!(data.len() <= limit, "file grew");
    parse(k, data)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn explicit_file_types_only() {
        assert!(eligible(Path::new("pic.JpEg")));
        assert!(eligible(Path::new("memo.MD")));
        assert!(!eligible(Path::new("memo.txt.exe")));
        assert!(!eligible(Path::new("file.pdf")));
        assert!(parse(Kind::Text, vec![0xff]).is_err());
        assert!(parse(Kind::Text, b"no\0tail".to_vec()).is_err());
        assert!(parse(Kind::Png, b"other".to_vec()).is_err());
        assert!(parse(Kind::Jpeg, b"other".to_vec()).is_err());
        assert!(parse(Kind::Text, vec![b'a'; MAX_TEXT + 1]).is_err());
    }
    #[test]
    fn export_preserves_encoded_photos_without_allocating_pixels() {
        let png = include_bytes!("../../assets/icon-64.png").to_vec();
        let address = png.as_ptr();
        assert!(parse(Kind::Jpeg, png.clone()).is_err());
        assert!(
            export_payload(Clipboard::Image {
                uti: "public.jpeg".into(),
                bytes: png.clone()
            })
            .is_err()
        );
        let (ext, bytes) = export_payload(parse(Kind::Png, png).unwrap()).unwrap();
        assert_eq!(ext, "png");
        assert_eq!(bytes.as_ptr(), address);
        assert_eq!(&bytes, include_bytes!("../../assets/icon-64.png"));
        assert!(export_payload(Clipboard::Other).is_err());
        assert!(export_payload(Clipboard::Empty).is_err());
        assert_eq!(
            export_payload(Clipboard::Text("abc".into())).unwrap(),
            ("txt", b"abc".to_vec())
        );
    }

    #[test]
    fn drop_never_copies_the_path_or_overwrites_the_source() {
        let path = std::env::temp_dir().join(format!("ds-test-{}.txt", std::process::id()));
        let bytes = "\u{feff}café 🍎".as_bytes();
        std::fs::File::create_new(&path)
            .and_then(|mut f| std::io::Write::write_all(&mut f, bytes))
            .unwrap();
        let result = read_drop(&path);
        let check = std::fs::read(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        assert_eq!(bytes, check);
        assert!(matches!(result,Ok(Clipboard::Text(s)) if s=="café 🍎"));
    }
}
