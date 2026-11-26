//! Helpers the sync engine shares with the HelixNotes app. The app re-exports these from its own
//! `vault::operations`, so there is one definition of each.

use crate::types::TagStyle;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

pub fn helixnotes_dir(vault_path: &str) -> PathBuf {
    Path::new(vault_path).join(".helixnotes")
}

pub fn replace_file_atomically(path: &Path, content: &[u8]) -> Result<(), String> {
    let permissions = match fs::metadata(path) {
        Ok(metadata) => {
            let permissions = metadata.permissions();
            if permissions.readonly() {
                return Err("File is read-only".to_string());
            }
            Some(permissions)
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => return Err(error.to_string()),
    };
    let parent = path.parent().ok_or("File has no parent directory")?;
    let mut temporary = tempfile::Builder::new()
        .prefix(".helixnotes-save-")
        .tempfile_in(parent)
        .map_err(|error| error.to_string())?;
    temporary
        .write_all(content)
        .map_err(|error| error.to_string())?;
    temporary.flush().map_err(|error| error.to_string())?;
    if let Some(permissions) = permissions {
        temporary
            .as_file()
            .set_permissions(permissions)
            .map_err(|error| error.to_string())?;
    }
    temporary
        .as_file()
        .sync_all()
        .map_err(|error| error.to_string())?;
    // tempfile uses an atomic replacement on Unix and Windows, and owns cleanup
    // on every failure before the replacement succeeds.
    temporary.persist(path).map_err(|error| error.to_string())?;
    Ok(())
}

pub fn retitle_leading_heading(body: &str, old_title: &str, new_title: &str) -> String {
    let trimmed = body.trim_start();
    let leading_len = body.len() - trimmed.len();
    let first_line_end = trimmed.find('\n').unwrap_or(trimmed.len());
    let first_line = &trimmed[..first_line_end];
    let heading_len = first_line.chars().take_while(|&c| c == '#').count();

    if !(1..=6).contains(&heading_len) {
        return body.to_string();
    }

    let Some(heading_title) = first_line[heading_len..].strip_prefix(' ') else {
        return body.to_string();
    };
    if !heading_title.trim().eq_ignore_ascii_case(old_title.trim()) {
        return body.to_string();
    }

    let mut retitled = String::with_capacity(body.len() + new_title.len());
    retitled.push_str(&body[..leading_len]);
    retitled.push_str(&"#".repeat(heading_len));
    retitled.push(' ');
    retitled.push_str(new_title);
    retitled.push_str(&trimmed[first_line_end..]);
    retitled
}

pub fn normalize_tag_color(color: Option<&str>) -> Result<Option<String>, String> {
    let Some(color) = color.map(str::trim).filter(|value| !value.is_empty()) else {
        return Ok(None);
    };
    let hex = color
        .strip_prefix('#')
        .ok_or_else(|| "Tag color must be a #hex value".to_string())?;
    if !matches!(hex.len(), 3 | 6) || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err("Tag color must be #RGB or #RRGGBB".to_string());
    }
    Ok(Some(format!("#{}", hex.to_ascii_lowercase())))
}

pub fn attachment_metadata_references(mapping: &str, content: &str) -> Result<Vec<String>, String> {
    if mapping == "notebook_icons.json" {
        let icons: std::collections::HashMap<String, String> =
            serde_json::from_str(content).map_err(|error| error.to_string())?;
        Ok(icons.into_values().collect())
    } else {
        let styles: std::collections::HashMap<String, TagStyle> =
            serde_json::from_str(content).map_err(|error| error.to_string())?;
        let mut references = Vec::new();
        for style in styles.into_values() {
            normalize_tag_color(style.color.as_deref())?;
            if let Some(icon) = style.icon {
                references.push(icon);
            }
        }
        Ok(references)
    }
}

pub fn sanitize_filename(name: &str) -> String {
    name.chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '-',
            _ => c,
        })
        .collect::<String>()
        .trim()
        .to_string()
}

/// A folder or file the app does not treat as part of the notes: a name starting with `.`
/// (`.git`, `.obsidian`, `.trash`) or one of the usual attachment and dependency folders. The
/// app skips these when it lists, searches and watches notes, and so does the CLI.
pub fn is_hidden(path: &Path) -> bool {
    path.file_name()
        .and_then(|n| n.to_str())
        .map(|n| {
            n.starts_with('.')
                || matches!(
                    n,
                    "_res" | "_resources" | "_attachments" | "_assets" | "assets" | "node_modules"
                )
        })
        .unwrap_or(false)
}
