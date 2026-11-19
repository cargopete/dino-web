//! How full the disks the server writes to are, for `/api/health` and a warning before they fill.

use std::path::Path;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Duration;

use crate::alert::Alerter;

const EVERY: Duration = Duration::from_mins(10);
pub const WARN_AT: u8 = 85;

static LATEST: Mutex<Vec<(&'static str, u8)>> = Mutex::new(Vec::new());

/// The last reading of each watched disk, as percent used.
pub fn latest() -> serde_json::Value {
    let latest = LATEST.lock().expect("disk readings");
    latest
        .iter()
        .map(|(name, used)| ((*name).to_owned(), serde_json::json!(used)))
        .collect::<serde_json::Map<_, _>>()
        .into()
}

/// Percent used of the filesystem holding `path`, by POSIX `df` since unsafe code is forbidden.
pub async fn used_percent(path: &Path) -> Option<u8> {
    let output = tokio::process::Command::new("df")
        .arg("-Pk")
        .arg(path)
        .output()
        .await
        .ok()?;
    parse_df(&String::from_utf8_lossy(&output.stdout))
}

fn parse_df(said: &str) -> Option<u8> {
    said.lines()
        .nth(1)?
        .split_whitespace()
        .nth(4)?
        .strip_suffix('%')?
        .parse()
        .ok()
}

pub struct Watch {
    pub disks: Vec<(&'static str, PathBuf)>,
    pub alerter: Option<Alerter>,
}

impl Watch {
    pub async fn watch(self) {
        loop {
            let mut readings = Vec::new();
            for (name, path) in &self.disks {
                let Some(used) = used_percent(path).await else {
                    continue;
                };
                if used >= WARN_AT {
                    tracing::warn!(disk = name, used, "disk nearly full");
                    if let Some(alerter) = &self.alerter {
                        alerter.send(&format!(
                            "dancho: the {name} disk ({}) is {used}% full",
                            path.display()
                        ));
                    }
                }
                readings.push((*name, used));
            }
            *LATEST.lock().expect("disk readings") = readings;
            tokio::time::sleep(EVERY).await;
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn reads_capacity_from_posix_df() {
        let said = "Filesystem     1024-blocks      Used Available Capacity Mounted on\n\
                    /dev/mapper/r   1900000000 1300000000 455000000      74% /\n";
        assert_eq!(super::parse_df(said), Some(74));
        assert_eq!(super::parse_df(""), None);
    }
}
