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

    /// The words in `audio`, in `language` when it is known, else whatever was spoken.
    pub async fn transcribe(
        &self,
        audio: Vec<u8>,
        media_type: &str,
        language: Option<crate::lang::Lang>,
    ) -> anyhow::Result<String> {
        let reply = self.request(audio, media_type, language, None).await?;
        Ok(reply["text"].as_str().unwrap_or_default().trim().to_owned())
    }

    /// A piece of a recording: each word with the second it starts at, and
    /// the language Scribe heard.
    pub async fn words(
        &self,
        audio: Vec<u8>,
        media_type: &str,
    ) -> anyhow::Result<(Vec<(f64, String)>, Option<String>)> {
        let reply = self
            .request(audio, media_type, None, Some(PIECE_WAIT))
            .await?;
        let words = reply["words"]
            .as_array()
            .map(|words| {
                words
                    .iter()
                    .filter(|w| w["type"].as_str().unwrap_or("word") == "word")
                    .filter_map(|w| {
                        let text = w["text"].as_str()?.trim();
                        (!text.is_empty())
                            .then(|| (w["start"].as_f64().unwrap_or(0.0), text.to_owned()))
                    })
                    .collect()
            })
            .unwrap_or_default();
        let language = reply["language_code"].as_str().map(str::to_owned);
        Ok((words, language))
    }

    async fn request(
        &self,
        audio: Vec<u8>,
        media_type: &str,
        language: Option<crate::lang::Lang>,
        wait: Option<Duration>,
    ) -> anyhow::Result<Value> {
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
        let mut form = reqwest::multipart::Form::new()
            .text("model_id", MODEL)
            .text("tag_audio_events", "false")
            .part("file", file);
        // Left to guess, Scribe heard short Bulgarian questions as English.
        if let Some(language) = language {
            form = form.text(
                "language_code",
                match language {
                    crate::lang::Lang::Bg => "bul",
                    crate::lang::Lang::En => "eng",
                },
            );
        }
        let mut request = self
            .client
            .post(&self.endpoint)
            .header("xi-api-key", &self.key)
            .multipart(form);
        if let Some(wait) = wait {
            request = request.timeout(wait);
        }
        let response = request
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
        Ok(reply)
    }
}

/// Ten minutes of a lecture can take Scribe longer than a dictation's wait.
const PIECE_WAIT: Duration = Duration::from_secs(600);

const SPEECH_ENDPOINT: &str = "https://api.elevenlabs.io/v1/text-to-speech";
/// The quickest to the first sound of `ElevenLabs`' models that speak Bulgarian.
const SPEECH_MODEL: &str = "eleven_flash_v2_5";
/// George, a premade voice every account has.
pub const DEFAULT_VOICE: &str = "JBFqnCBsd6RMkjVDRZzb";
/// A sentence or two; a call speaks its answer a piece at a time.
pub const MAX_SPEECH_CHARS: usize = 600;
/// Of what came before, only the end is sent.
const MAX_PREVIOUS_CHARS: usize = 600;

pub struct Speaker {
    client: reqwest::Client,
    endpoint: String,
    key: String,
    voice: String,
}

impl Speaker {
    pub fn new(key: String, voice: Option<String>) -> Self {
        Self::with_endpoint(
            SPEECH_ENDPOINT.into(),
            key,
            voice.unwrap_or_else(|| DEFAULT_VOICE.into()),
        )
    }

    pub fn with_endpoint(endpoint: String, key: String, voice: String) -> Self {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(60))
            .user_agent(concat!("dancho-web/", env!("CARGO_PKG_VERSION")))
            .build()
            .expect("a client with a timeout and an agent builds");
        Self {
            client,
            endpoint,
            key,
            voice,
        }
    }

    /// `text` spoken as MP3, streamed as it is made. `previous` is what was
    /// said just before it, so a reply spoken a sentence at a time keeps one
    /// pitch and loudness instead of starting afresh each time.
    pub async fn speak(
        &self,
        text: &str,
        previous: Option<&str>,
        lang: crate::lang::Lang,
    ) -> anyhow::Result<reqwest::Response> {
        let previous = previous.map(|p| {
            let skip = p.chars().count().saturating_sub(MAX_PREVIOUS_CHARS);
            p.chars().skip(skip).collect::<String>()
        });
        let language = match lang {
            crate::lang::Lang::Bg => "bg",
            crate::lang::Lang::En => "en",
        };
        let response = self
            .client
            .post(format!(
                "{}/{}/stream?output_format=mp3_44100_64",
                self.endpoint, self.voice
            ))
            .header("xi-api-key", &self.key)
            .json(&serde_json::json!({
                "text": text,
                "previous_text": previous,
                "model_id": SPEECH_MODEL,
                "language_code": language,
                "voice_settings": { "stability": 0.6, "similarity_boost": 0.75 },
            }))
            .send()
            .await
            .context("the speech service could not be reached")?;
        let status = response.status();
        if !status.is_success() {
            let reply: Value = response.json().await.unwrap_or_default();
            let message = reply["detail"]["message"]
                .as_str()
                .or_else(|| reply["detail"].as_str())
                .unwrap_or("no message");
            bail!("the speech service refused ({status}): {message}");
        }
        Ok(response)
    }
}
