//! A lecture recording read as a transcript that gives the time each minute
//! or so, so an answer can say where in the recording it heard something.
//! ffmpeg cuts it into pieces short enough for speech to text, whatever its
//! length or format, and the pieces' times are put back together.

use std::fmt::Write as _;
use std::path::Path;
use std::time::Duration;

use anyhow::Context;
use anyhow::bail;

/// Ten minutes of mono speech at 48 kbit/s is under 4 MB.
const PIECE_SECONDS: f64 = 600.0;
/// A lecture series runs long, but not past this.
const MAX_SECONDS: f64 = 6.0 * 3600.0;
const CUT_WAIT: Duration = Duration::from_secs(120);

pub struct Splitter {
    ffmpeg: String,
    ffprobe: String,
}

impl Splitter {
    pub fn system() -> Self {
        Self::new("ffmpeg", "ffprobe")
    }

    pub fn new(ffmpeg: impl Into<String>, ffprobe: impl Into<String>) -> Self {
        Self {
            ffmpeg: ffmpeg.into(),
            ffprobe: ffprobe.into(),
        }
    }

    async fn run(&self, program: &str, args: &[&str]) -> anyhow::Result<Vec<u8>> {
        let run = tokio::process::Command::new(program)
            .args(args)
            .stdin(std::process::Stdio::null())
            .kill_on_drop(true)
            .output();
        let output = tokio::time::timeout(CUT_WAIT, run)
            .await
            .map_err(|_| anyhow::anyhow!("{program} took too long"))?
            .map_err(|error| {
                if error.kind() == std::io::ErrorKind::NotFound {
                    anyhow::anyhow!("recordings need ffmpeg on the server")
                } else {
                    anyhow::anyhow!("{program} could not be started: {error}")
                }
            })?;
        if !output.status.success() {
            let said = String::from_utf8_lossy(&output.stderr);
            let said = said.trim().lines().last().unwrap_or("no reason given");
            bail!("the recording could not be read: {said}");
        }
        Ok(output.stdout)
    }

    async fn seconds(&self, path: &Path) -> anyhow::Result<f64> {
        let path = path.to_string_lossy();
        let out = self
            .run(
                &self.ffprobe,
                &[
                    "-v",
                    "error",
                    "-show_entries",
                    "format=duration",
                    "-of",
                    "default=noprint_wrappers=1:nokey=1",
                    &path,
                ],
            )
            .await?;
        String::from_utf8_lossy(&out)
            .trim()
            .parse::<f64>()
            .ok()
            .filter(|s| s.is_finite() && *s > 0.0)
            .context("the recording has no length that can be read")
    }

    /// `seconds` of the recording from `start`, as mono MP3.
    async fn piece(&self, path: &Path, start: f64, seconds: f64) -> anyhow::Result<Vec<u8>> {
        let path = path.to_string_lossy();
        let (start, seconds) = (format!("{start:.3}"), format!("{seconds:.3}"));
        let audio = self
            .run(
                &self.ffmpeg,
                &[
                    "-v", "error", "-nostdin", "-ss", &start, "-t", &seconds, "-i", &path, "-vn",
                    "-ac", "1", "-ar", "16000", "-b:a", "48k", "-f", "mp3", "pipe:1",
                ],
            )
            .await?;
        if audio.is_empty() {
            bail!("the recording has no sound to read");
        }
        Ok(audio)
    }
}

/// The recording at `path` as Markdown. `on_piece(done, total)` is told as
/// each piece is heard, and stops the reading by returning false.
pub async fn transcribe<F, Fut>(
    splitter: &Splitter,
    transcriber: &crate::voice::Transcriber,
    path: &Path,
    mut on_piece: F,
) -> anyhow::Result<Option<String>>
where
    F: FnMut(i64, i64) -> Fut,
    Fut: std::future::Future<Output = anyhow::Result<bool>>,
{
    let length = splitter.seconds(path).await?;
    if length > MAX_SECONDS {
        bail!("a recording is at most {} hours long", MAX_SECONDS / 3600.0);
    }
    #[allow(clippy::cast_possible_truncation)]
    let total = (length / PIECE_SECONDS).ceil().max(1.0) as i64;
    if !on_piece(0, total).await? {
        return Ok(None);
    }
    let mut words = Vec::new();
    let mut language = None;
    for index in 0..total {
        #[allow(clippy::cast_precision_loss)]
        let start = index as f64 * PIECE_SECONDS;
        let audio = splitter
            .piece(path, start, PIECE_SECONDS.min(length - start))
            .await?;
        let (heard, said_in) = transcriber
            .words(audio, "audio/mpeg")
            .await
            .with_context(|| format!("at {} in the recording", clock(start)))?;
        language = language.or(said_in);
        words.extend(heard.into_iter().map(|(at, word)| (start + at, word)));
        if !on_piece(index + 1, total).await? {
            return Ok(None);
        }
    }
    if words.is_empty() {
        bail!("no speech was heard in the recording");
    }
    let mut out = format!("Transcript of a recording, {} long", clock(length));
    if let Some(language) = language {
        let _ = write!(out, ", in {language}");
    }
    out.push_str(".\n");
    out.push_str(&stamped(words.iter().map(|(at, w)| (*at, w.as_str()))));
    Ok(Some(out))
}

/// Timed lines as paragraphs, each opening with its time, a new one at least
/// a minute after the last.
pub fn stamped<'a>(lines: impl Iterator<Item = (f64, &'a str)>) -> String {
    let mut out = String::new();
    let mut stamped = f64::NEG_INFINITY;
    let mut paragraph = String::new();
    for (start, text) in lines {
        let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
        if text.is_empty() {
            continue;
        }
        if start - stamped >= 60.0 {
            if !paragraph.is_empty() {
                out.push('\n');
                out.push_str(paragraph.trim_end());
                out.push('\n');
                paragraph.clear();
            }
            stamped = start;
            let _ = write!(paragraph, "[{}] ", clock(start));
        }
        paragraph.push_str(&text);
        paragraph.push(' ');
    }
    if !paragraph.is_empty() {
        out.push('\n');
        out.push_str(paragraph.trim_end());
        out.push('\n');
    }
    out
}

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
pub fn clock(seconds: f64) -> String {
    let total = seconds.max(0.0) as u64;
    let (h, m, s) = (total / 3600, total / 60 % 60, total % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}
