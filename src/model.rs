use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::path::Path;
use uuid::Uuid;

pub const MAX_FILE: u64 = 2 * 1024 * 1024 * 1024;
pub const MAX_SESSION: u64 = 4 * 1024 * 1024 * 1024;
pub const MAX_COUNT: usize = 100;
pub const BUFFER: usize = 256 * 1024;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Receipt {
    pub id: String,
    pub name: String,
    pub bytes: u64,
    pub sha256: String,
}

impl Receipt {
    pub fn validate(&self) -> Result<()> {
        validate_id(&self.id)?;
        validate_name(&self.name)?;
        ensure!(self.bytes <= MAX_FILE, "file exceeds 2 GiB");
        validate_digest(&self.sha256)
    }
}

pub fn id() -> String {
    Uuid::new_v4().simple().to_string()
}

pub fn validate_id(s: &str) -> Result<()> {
    ensure!(
        s.len() == 32
            && s.bytes()
                .all(|v| v.is_ascii_hexdigit() && !v.is_ascii_uppercase()),
        "invalid transfer ID"
    );
    Ok(())
}

pub fn validate_digest(s: &str) -> Result<()> {
    ensure!(
        s.len() == 64
            && s.bytes()
                .all(|v| v.is_ascii_hexdigit() && !v.is_ascii_uppercase()),
        "expected lowercase SHA-256"
    );
    Ok(())
}

// Use exactly the same portable name rules on Linux and Windows.
pub fn validate_name(name: &str) -> Result<()> {
    ensure!(
        !name.is_empty()
            && name.len() <= 180
            && !name.starts_with(['.', '-', ' '])
            && name.trim() == name
            && !name.ends_with('.'),
        "invalid file name"
    );
    ensure!(!name.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|']) &&
        !name.chars().any(|c| c.is_control() || matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{feff}')), "unsafe file name");
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    ensure!(
        !matches!(
            stem.as_str(),
            "CON" | "AUX" | "NUL" | "PRN" | "CONIN$" | "CONOUT$" | "CLOCK$"
        ),
        "reserved Windows name"
    );
    for prefix in ["COM", "LPT"] {
        if let Some(suffix) = stem.strip_prefix(prefix) {
            ensure!(
                !(suffix.chars().count() == 1 && "0123456789¹²³".contains(suffix)),
                "reserved Windows name"
            );
        }
    }
    let extension = name
        .rsplit_once('.')
        .map(|(_, s)| s.to_ascii_lowercase())
        .unwrap_or_default();
    ensure!(
        matches!(
            extension.as_str(),
            "jpg"
                | "jpeg"
                | "png"
                | "heic"
                | "heif"
                | "dng"
                | "avif"
                | "gif"
                | "webp"
                | "tiff"
                | "tif"
                | "mov"
                | "m4v"
                | "mp4"
                | "wav"
                | "mp3"
                | "m4a"
                | "pdf"
                | "txt"
                | "csv"
                | "docx"
                | "pptx"
                | "xlsx"
        ),
        "unsupported extension, see the file types in README.md"
    );
    Ok(())
}

pub fn leaf(path: &Path) -> Result<String> {
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| anyhow::anyhow!("expected a UTF-8 file name"))?;
    validate_name(name)?;
    Ok(name.to_owned())
}
