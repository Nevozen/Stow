//! Managed batch thumbnails: validated copies of user-picked images stored
//! inside the app data folder and served to the renderer as data URLs.

use std::path::Path;

use base64::{Engine, engine::general_purpose::STANDARD};

use crate::fault::{Fault, Result};

const LIMIT: u64 = 8 * 1024 * 1024;

pub enum Kind {
    Png,
    Jpeg,
    Gif,
    Webp,
}

impl Kind {
    pub fn extension(&self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Jpeg => "jpg",
            Self::Gif => "gif",
            Self::Webp => "webp",
        }
    }

    fn mime(&self) -> &'static str {
        match self {
            Self::Png => "image/png",
            Self::Jpeg => "image/jpeg",
            Self::Gif => "image/gif",
            Self::Webp => "image/webp",
        }
    }
}

/// Check the size limit and magic bytes of a picked image.
pub fn inspect(path: &Path) -> Result<Kind> {
    let data = std::fs::read(path).map_err(|_| Fault::STORAGE)?;
    if data.len() as u64 > LIMIT {
        return Err(Fault::new(
            "thumbnail_size",
            "Choose an image of 8 MiB or smaller.",
        ));
    }
    let kind = sniff(&data).ok_or(Fault::new(
        "thumbnail_type",
        "Choose a PNG, JPEG, WebP, or GIF image.",
    ))?;
    Ok(kind)
}

fn sniff(data: &[u8]) -> Option<Kind> {
    if data.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some(Kind::Png)
    } else if data.starts_with(b"\xff\xd8\xff") {
        Some(Kind::Jpeg)
    } else if data.starts_with(b"GIF87a") || data.starts_with(b"GIF89a") {
        Some(Kind::Gif)
    } else if data.len() >= 12 && data.starts_with(b"RIFF") && &data[8..12] == b"WEBP" {
        Some(Kind::Webp)
    } else {
        None
    }
}

/// Render a stored thumbnail file as a `data:` URL for the renderer.
pub fn data_url(_name: &str, data: &[u8]) -> String {
    let kind = sniff(data);
    let mime = kind
        .as_ref()
        .map(Kind::mime)
        .unwrap_or("application/octet-stream");
    format!("data:{mime};base64,{}", STANDARD.encode(data))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_real_magic_and_rejects_other_bytes() {
        assert!(matches!(sniff(b"\x89PNG\r\n\x1a\nrest"), Some(Kind::Png)));
        assert!(matches!(sniff(b"\xff\xd8\xff\xe0"), Some(Kind::Jpeg)));
        assert!(matches!(sniff(b"GIF89a...."), Some(Kind::Gif)));
        assert!(matches!(
            sniff(b"RIFF\x04\x00\x00\x00WEBPVP8 "),
            Some(Kind::Webp)
        ));
        assert!(sniff(b"not an image").is_none());
        assert!(sniff(b"RIFF\x04\x00\x00\x00AVI ").is_none());
    }
}
