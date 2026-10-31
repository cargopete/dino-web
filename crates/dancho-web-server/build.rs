//! Embeds the release (`VERSION` at the repo root) and the commit it was built from.

use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=../../VERSION");
    println!("cargo:rerun-if-changed=../../.git/HEAD");
    println!("cargo:rerun-if-env-changed=DANCHO_WEB_COMMIT");
    let version = std::fs::read_to_string("../../VERSION").unwrap_or_default();
    let commit = std::env::var("DANCHO_WEB_COMMIT").ok().or_else(|| {
        let out = Command::new("git")
            .args(["rev-parse", "--short=7", "HEAD"])
            .output()
            .ok()?;
        out.status
            .success()
            .then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned())
    });
    println!("cargo:rustc-env=DANCHO_WEB_VERSION={}", version.trim());
    println!(
        "cargo:rustc-env=DANCHO_WEB_COMMIT={}",
        commit.unwrap_or_else(|| "unknown".into())
    );
}
