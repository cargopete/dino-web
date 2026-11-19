//! How full the filesystem is. `/api/health` reports it, and generated
//! downloads are dropped once it passes [`WARN_PERCENT`], so a build is not
//! the thing that discovers the disk is full.

use std::path::Path;

/// Usage at or above this is called out on `/api/health`.
pub const WARN_PERCENT: u8 = 85;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Usage {
    pub total_bytes: u64,
    pub free_bytes: u64,
    pub used_bytes: u64,
    pub used_percent: u8,
    device: u64,
}

impl Usage {
    pub fn warns(self) -> bool {
        self.used_percent >= WARN_PERCENT
    }

    pub fn same_device(self, other: Self) -> bool {
        self.device == other.device
    }
}

/// `path`'s filesystem, or nothing when it cannot be read. `free_bytes` is
/// what a new file can still take; the percent is that space against the whole
/// filesystem, which is what "85% full" means here.
pub fn usage(path: &Path) -> Option<Usage> {
    let output = std::process::Command::new("stat")
        .args(["-f", "-c", "%S %b %a %i"])
        .arg(path)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8(output.stdout).ok()?;
    let mut parts = text.split_whitespace();
    let frsize: u64 = parts.next()?.parse().ok()?;
    let blocks: u64 = parts.next()?.parse().ok()?;
    let avail: u64 = parts.next()?.parse().ok()?;
    // `%i` is the filesystem id in hex, so a value with a letter is not a decimal.
    let device = parse_id(parts.next()?);
    let total = blocks.saturating_mul(frsize);
    if total == 0 {
        return None;
    }
    let free = avail.saturating_mul(frsize).min(total);
    let used = total - free;
    let used_percent = u8::try_from(used.saturating_mul(100) / total).unwrap_or(100);
    Some(Usage {
        total_bytes: total,
        free_bytes: free,
        used_bytes: used,
        used_percent,
        device,
    })
}

/// `stat -f -c %i` prints the filesystem id in hex, with or without a `0x`.
fn parse_id(raw: &str) -> u64 {
    let raw = raw.trim().trim_start_matches("0x").trim_start_matches("0X");
    u64::from_str_radix(raw, 16).unwrap_or(0)
}

/// The sentence `/api/health` adds once usage is at [`WARN_PERCENT`].
pub fn warning(used_percent: u8, temporary: bool) -> Option<String> {
    if used_percent < WARN_PERCENT {
        return None;
    }
    let where_ = if temporary { "temporary disk" } else { "disk" };
    Some(format!("{where_} is {used_percent}% full"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_warning_starts_at_85_percent() {
        assert_eq!(warning(84, false), None);
        assert_eq!(warning(85, false).as_deref(), Some("disk is 85% full"));
        assert_eq!(
            warning(100, true).as_deref(),
            Some("temporary disk is 100% full")
        );
    }

    #[test]
    fn a_filesystem_id_is_hex() {
        assert_eq!(parse_id("4000000"), 0x400_0000);
        assert_eq!(parse_id("ef53"), 0xef53);
        assert_eq!(parse_id("0xEF53"), 0xef53);
    }

    #[test]
    fn usage_of_a_real_directory_is_within_range() {
        let usage = usage(Path::new(".")).expect("the working directory has a filesystem");
        assert!(usage.used_percent <= 100);
        assert!(usage.free_bytes <= usage.total_bytes);
        assert_eq!(usage.used_bytes, usage.total_bytes - usage.free_bytes);
    }
}
