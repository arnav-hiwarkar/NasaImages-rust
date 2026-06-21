use std::path::{Path, PathBuf};

/// Sanitizes the filename by stripping illegal characters: <>:"/\|?*
/// and truncating the result to 150 characters.
pub fn sanitize_filename(title: &str) -> String {
    let invalid_chars = ['<', '>', ':', '"', '/', '\\', '|', '?', '*'];
    let sanitized: String = title
        .chars()
        .filter(|&c| !invalid_chars.contains(&c) && !c.is_control())
        .collect();

    let trimmed = sanitized.trim();

    // Truncate to 150 bytes/chars safely
    let mut truncated = String::new();
    for c in trimmed.chars() {
        if truncated.len() + c.len_utf8() > 150 {
            break;
        }
        truncated.push(c);
    }

    if truncated.is_empty() {
        "nasa_image".to_string()
    } else {
        truncated
    }
}

/// Generates a unique filepath in the output directory.
/// If filename.extension exists, appends _1, _2, etc. until a unique name is found.
pub fn get_unique_filepath(output_dir: &Path, filename: &str, extension: &str) -> PathBuf {
    let path = output_dir.join(format!("{}.{}", filename, extension));
    if !path.exists() {
        return path;
    }

    let mut counter = 1;
    loop {
        let candidate = output_dir.join(format!("{}_{}.{}", filename, counter, extension));
        if !candidate.exists() {
            return candidate;
        }
        counter += 1;
    }
}

/// Extract extension from URL, falling back to "jpg".
pub fn get_extension_from_url(url: &str) -> String {
    let path_part = url.split('?').next().unwrap_or(url);
    if let Some(pos) = path_part.rfind('.') {
        let ext = &path_part[pos + 1..];
        if ext.len() <= 5 && ext.chars().all(|c| c.is_alphanumeric()) {
            return ext.to_lowercase();
        }
    }
    "jpg".to_string()
}
