//! Staging clipboard payloads as files.
//!
//! Taildrop only moves files, so text and images must be materialized first. Payloads
//! live in `$XDG_RUNTIME_DIR/tailtoss` (tmpfs, 0700, cleared at boot) and are removed
//! once the transfer finishes, successfully or not.

use std::path::{Path, PathBuf};

use crate::error::Result;
use crate::paths;

/// `20260812-143355`, from the local clock.
pub fn timestamp() -> String {
    // Formatting a local timestamp without pulling in a date library: ask the kernel.
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    // Days-since-epoch -> civil date (Howard Hinnant's algorithm).
    let days = (now / 86_400) as i64;
    let secs_of_day = now % 86_400;
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!(
        "{:04}{:02}{:02}-{:02}{:02}{:02}",
        y,
        m,
        d,
        secs_of_day / 3600,
        (secs_of_day % 3600) / 60,
        secs_of_day % 60
    )
}

/// Make a string safe to use as a filename on the receiving side.
pub fn sanitize_name(s: &str) -> String {
    let mut out: String = s
        .chars()
        .map(|c| match c {
            '/' | '\\' | '\0' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .collect();
    out = out.trim().to_string();
    if out.starts_with('.') {
        out.insert(0, '_');
        out.remove(1);
    }
    if out.is_empty() {
        out.push_str("tailtoss");
    }
    // Truncate to 200 bytes, keeping the extension.
    if out.len() > 200 {
        let ext = Path::new(&out)
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| format!(".{e}"))
            .unwrap_or_default();
        let keep = 200usize.saturating_sub(ext.len());
        let mut stem: String = out.chars().take(keep).collect();
        while stem.len() > keep {
            stem.pop();
        }
        out = format!("{stem}{ext}");
    }
    out
}

/// A staged payload file, removed when dropped.
#[derive(Debug)]
pub struct Staged {
    path: PathBuf,
}

impl Staged {
    pub fn path(&self) -> &Path {
        &self.path
    }
    /// The name the receiving device should see.
    pub fn file_name(&self) -> String {
        self.path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("tailtoss")
            .to_string()
    }
}

impl Drop for Staged {
    fn drop(&mut self) {
        if let Err(e) = std::fs::remove_file(&self.path)
            && e.kind() != std::io::ErrorKind::NotFound
        {
            tracing::warn!(path = %self.path.display(), error = %e, "could not remove staged payload");
        }
    }
}

fn stage_bytes(bytes: &[u8], name: &str) -> Result<Staged> {
    let dir = paths::stage_dir();
    std::fs::create_dir_all(&dir)?;
    restrict(&dir);
    let path = dir.join(sanitize_name(name));
    std::fs::write(&path, bytes)?;
    Ok(Staged { path })
}

#[cfg(unix)]
fn restrict(dir: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
}

/// Stage clipboard text. The name should keep the `.clip.txt` marker so the receiving
/// device copies it straight into its clipboard.
pub fn stage_text(text: &str, name_template: &str) -> Result<Staged> {
    let name = name_template.replace("{ts}", &timestamp());
    stage_bytes(text.as_bytes(), &name)
}

/// Stage a clipboard image, already encoded as PNG.
pub fn stage_png(png: &[u8], name_template: &str) -> Result<Staged> {
    let name = name_template.replace("{ts}", &timestamp());
    stage_bytes(png, &name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timestamp_shape() {
        let ts = timestamp();
        assert_eq!(ts.len(), 15, "{ts}");
        assert_eq!(&ts[8..9], "-");
        assert!(ts[..8].chars().all(|c| c.is_ascii_digit()));
    }

    #[test]
    fn sanitize_handles_hostile_names() {
        assert_eq!(sanitize_name("a/b"), "a_b");
        assert_eq!(sanitize_name("with space.txt"), "with space.txt");
        assert_eq!(sanitize_name(".hidden"), "_hidden");
        assert_eq!(sanitize_name(""), "tailtoss");
        assert_eq!(sanitize_name("x\ny"), "x_y");
        assert!(sanitize_name(&"a".repeat(500)).len() <= 200);
        let long = format!("{}.txt", "a".repeat(500));
        let s = sanitize_name(&long);
        assert!(s.len() <= 200 && s.ends_with(".txt"));
    }

    #[test]
    fn staged_file_is_removed_on_drop() {
        let s = stage_text("hello", "tailtoss-test-{ts}.clip.txt").expect("staged");
        let p = s.path().to_path_buf();
        assert!(p.exists());
        assert!(s.file_name().ends_with(".clip.txt"));
        drop(s);
        assert!(!p.exists());
    }
}
