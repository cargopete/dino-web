//! The time now, anywhere, from the server's clock and the zone database.

use std::fmt::Write as _;

use dancho_protocol::ToolDefinition;
use jiff::Timestamp;
use jiff::tz::TimeZone;
use serde::Deserialize;
use serde_json::json;

pub const CLOCK: &str = "current_time";

#[derive(Deserialize)]
pub struct Args {
    #[serde(default)]
    zones: Vec<String>,
}

pub fn definition() -> ToolDefinition {
    ToolDefinition {
        name: CLOCK.into(),
        description: "The exact date and time now, in Bulgaria and in any other time zones, with \
                      summer time applied. Use it for any question about the time now or the time \
                      difference between places."
            .into(),
        input_schema: json!({
            "type": "object",
            "properties": {
                "zones": {
                    "type": "array",
                    "maxItems": 6,
                    "items": { "type": "string" },
                    "description": "IANA time zones besides Europe/Sofia, like Asia/Tokyo or America/New_York."
                }
            }
        }),
    }
}

pub fn now(args: &Args, at: Timestamp) -> Result<String, String> {
    let mut out = format!("UTC: {}", at.strftime("%Y-%m-%d %H:%M"));
    for zone in std::iter::once("Europe/Sofia").chain(args.zones.iter().take(6).map(String::as_str))
    {
        let tz =
            TimeZone::get(zone.trim()).map_err(|_| format!("{zone} is not an IANA time zone"))?;
        let local = at.to_zoned(tz);
        let _ = write!(
            out,
            "\n{zone}: {} (UTC{})",
            local.strftime("%A %Y-%m-%d %H:%M"),
            local.strftime("%:z")
        );
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokyo_and_sofia_in_winter() {
        let at: Timestamp = "2026-11-20T15:30:00Z".parse().unwrap();
        let args = Args {
            zones: vec!["Asia/Tokyo".into()],
        };
        let text = now(&args, at).unwrap();
        assert!(
            text.contains("Europe/Sofia: Friday 2026-11-20 17:30 (UTC+02:00)"),
            "{text}"
        );
        assert!(
            text.contains("Asia/Tokyo: Saturday 2026-11-21 00:30 (UTC+09:00)"),
            "{text}"
        );
        assert!(
            now(
                &Args {
                    zones: vec!["Mars/Base".into()]
                },
                at
            )
            .is_err()
        );
    }
}
