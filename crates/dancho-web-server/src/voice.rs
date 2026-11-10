//! Speech to text with `ElevenLabs` Scribe, for browsers without their own
//! recognition and for dictation longer than theirs copes with.

use std::time::Duration;

use anyhow::Context;
use anyhow::bail;
use serde_json::Value;

const ENDPOINT: &str = "https://api.elevenlabs.io/v1/speech-to-text";
const MODEL: &str = "scribe_v2";
/// About half an hour of browser Opus; a minute of it is well under a megabyte.
pub const MAX_AUDIO_BYTES: usize = 25 * 1024 * 1024;

pub struct Transcriber {
    client: reqwest::Client,
    endpoint: String,
    key: String,
}

impl Transcriber {
    pub fn new(key: String) -> Self {
        Self::with_endpoint(ENDPOINT.into(), key)
    }

    pub fn with_endpoint(endpoint: String, key: String) -> Self {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(180))
            .user_agent(concat!("dancho-web/", env!("CARGO_PKG_VERSION")))
            .build()
            .expect("a client with a timeout and an agent builds");
        Self {
            client,
            endpoint,
            key,
        }
    }

    /// The words in `audio`, in whatever language was spoken.
    pub async fn transcribe(&self, audio: Vec<u8>, media_type: &str) -> anyhow::Result<String> {
        let extension = match media_type.split(';').next().unwrap_or_default().trim() {
            "audio/mp4" | "audio/aac" | "audio/x-m4a" => "m4a",
            "audio/ogg" => "ogg",
            "audio/wav" | "audio/x-wav" => "wav",
            "audio/mpeg" => "mp3",
            _ => "webm",
        };
        let file = reqwest::multipart::Part::bytes(audio)
            .file_name(format!("dictation.{extension}"))
            .mime_str(media_type)
            .context("the recording's type is not understood")?;
        let form = reqwest::multipart::Form::new()
            .text("model_id", MODEL)
            .text("tag_audio_events", "false")
            .part("file", file);
        let response = self
            .client
            .post(&self.endpoint)
            .header("xi-api-key", &self.key)
            .multipart(form)
            .send()
            .await
            .context("the speech service could not be reached")?;
        let status = response.status();
        let reply: Value = response
            .json()
            .await
            .context("the speech service replied oddly")?;
        if !status.is_success() {
            let message = reply["detail"]["message"]
                .as_str()
                .or_else(|| reply["detail"].as_str())
                .unwrap_or("no message");
            bail!("the speech service refused ({status}): {message}");
        }
        Ok(reply["text"].as_str().unwrap_or_default().trim().to_owned())
    }
}
