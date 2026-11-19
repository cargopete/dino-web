//! Finding an earlier chat by its title or by what was said in it.

use serde::Serialize;
use sqlx::FromRow;
use sqlx::SqlitePool;

use crate::db::Chat;

pub const MIN_QUERY_CHARS: usize = 2;
pub const MAX_QUERY_CHARS: usize = 100;
const MAX_WORDS: usize = 8;
const MAX_CHATS: u32 = 20;
const SNIPPET_WORDS: i64 = 12;
// Wrapped round each match by FTS5; neither is a character anyone types.
const HIT_OPEN: char = '\u{1}';
const HIT_CLOSE: char = '\u{2}';

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct Part {
    pub text: String,
    pub hit: bool,
}

#[derive(Serialize)]
pub struct Found {
    #[serde(flatten)]
    pub chat: Chat,
    /// `message` when something said matched, `title` when only the title did.
    pub matched: &'static str,
    /// The words round the match in the first message to say it, or the whole title.
    pub snippet: Vec<Part>,
}

#[derive(FromRow)]
struct Said {
    #[sqlx(flatten)]
    chat: Chat,
    seq: i64,
}

#[derive(FromRow)]
struct Titled {
    #[sqlx(flatten)]
    chat: Chat,
    marked: String,
}

/// This person's chats holding every word of `query`, newest first, only
/// those in `project` when one is given.
pub async fn chats(
    pool: &SqlitePool,
    user: &str,
    project: Option<&str>,
    query: &str,
) -> anyhow::Result<Vec<Found>> {
    let Some(matching) = match_query(query) else {
        return Ok(Vec::new());
    };
    let said: Vec<Said> = sqlx::query_as(
        "SELECT c.id, c.title, c.updated_at, c.project_id, c.pinned, min(m.seq) AS seq \
         FROM message_search JOIN messages m ON m.seq = message_search.rowid \
         JOIN chats c ON c.id = m.chat_id \
         WHERE message_search MATCH ? AND c.user_id = ? AND (? IS NULL OR c.project_id = ?) \
         GROUP BY c.id ORDER BY c.updated_at DESC LIMIT ?",
    )
    .bind(&matching)
    .bind(user)
    .bind(project)
    .bind(project)
    .bind(MAX_CHATS)
    .fetch_all(pool)
    .await?;
    let first: Vec<i64> = said.iter().map(|s| s.seq).collect();
    let snippets: Vec<(i64, String)> = sqlx::query_as(
        "SELECT rowid, snippet(message_search, 0, ?, ?, '…', ?) FROM message_search \
         WHERE message_search MATCH ? AND rowid IN (SELECT value FROM json_each(?))",
    )
    .bind(HIT_OPEN.to_string())
    .bind(HIT_CLOSE.to_string())
    .bind(SNIPPET_WORDS)
    .bind(&matching)
    .bind(serde_json::to_string(&first)?)
    .fetch_all(pool)
    .await?;
    let mut found: Vec<Found> = said
        .into_iter()
        .map(|Said { chat, seq }| Found {
            chat,
            matched: "message",
            snippet: snippets
                .iter()
                .find(|(rowid, _)| *rowid == seq)
                .map(|(_, marked)| parts(marked, true))
                .unwrap_or_default(),
        })
        .collect();

    // A chat not yet named is listed under a translated name, so its stored one is no match.
    let titled: Vec<Titled> = sqlx::query_as(
        "SELECT c.id, c.title, c.updated_at, c.project_id, c.pinned, \
         highlight(chat_title_search, 0, ?, ?) AS marked \
         FROM chat_title_search JOIN chats c ON c.id = chat_title_search.chat_id \
         WHERE chat_title_search MATCH ? AND c.user_id = ? AND c.title <> ? \
         AND (? IS NULL OR c.project_id = ?) \
         ORDER BY c.updated_at DESC LIMIT ?",
    )
    .bind(HIT_OPEN.to_string())
    .bind(HIT_CLOSE.to_string())
    .bind(&matching)
    .bind(user)
    .bind(crate::chat::DEFAULT_TITLE)
    .bind(project)
    .bind(project)
    .bind(MAX_CHATS)
    .fetch_all(pool)
    .await?;
    for Titled { chat, marked } in titled {
        if !found.iter().any(|f| f.chat.id == chat.id) {
            found.push(Found {
                chat,
                matched: "title",
                snippet: parts(&marked, false),
            });
        }
    }
    found.sort_by(|a, b| b.chat.updated_at.cmp(&a.chat.updated_at));
    found.truncate(MAX_CHATS as usize);
    Ok(found)
}

/// [`match_query`], and the same words joined by OR.
pub fn match_queries(query: &str) -> Option<(String, String)> {
    let every = match_query(query)?;
    let any = every.split(' ').collect::<Vec<_>>().join(" OR ");
    Some((every, any))
}

/// An FTS5 query for text holding every word typed, each as the start of a
/// word. Each is quoted, so nothing typed is read as FTS5 syntax.
fn match_query(query: &str) -> Option<String> {
    let words: Vec<String> = query
        .split(|c: char| c.is_whitespace() || c.is_control())
        .filter(|word| word.chars().any(char::is_alphanumeric))
        .take(MAX_WORDS)
        .map(|word| format!("\"{}\"*", word.replace('"', "\"\"")))
        .collect();
    (!words.is_empty()).then(|| words.join(" "))
}

/// FTS5's marked text as parts, the matches flagged, on one line. A message
/// loses the Markdown marks a reply is written with; a title is kept as it is.
fn parts(marked: &str, markdown: bool) -> Vec<Part> {
    let mut out: Vec<Part> = Vec::new();
    let mut text = String::new();
    let mut hit = false;
    // A space owed before the next character, so none trails.
    let mut gap = false;
    for c in marked.chars() {
        match c {
            HIT_OPEN | HIT_CLOSE => {
                if gap && c == HIT_OPEN {
                    text.push(' ');
                    gap = false;
                }
                if !text.is_empty() {
                    out.push(Part {
                        text: std::mem::take(&mut text),
                        hit,
                    });
                }
                hit = c == HIT_OPEN;
            }
            '*' | '`' | '#' if markdown => {}
            c if c.is_whitespace() || c.is_control() => gap = !(out.is_empty() && text.is_empty()),
            c => {
                if gap {
                    text.push(' ');
                    gap = false;
                }
                text.push(c);
            }
        }
    }
    if !text.is_empty() {
        out.push(Part { text, hit });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_typed_is_quoted_word_by_word() {
        assert_eq!(
            match_query("  Соф  bani ").as_deref(),
            Some("\"Соф\"* \"bani\"*")
        );
        assert_eq!(
            match_query("a\" OR \"b* -c NEAR(d) title:e").as_deref(),
            Some("\"a\"\"\"* \"OR\"* \"\"\"b*\"* \"-c\"* \"NEAR(d)\"* \"title:e\"*")
        );
        assert_eq!(match_query("x\0y").as_deref(), Some("\"x\"* \"y\"*"));
        assert_eq!(match_query("\" * - : ( )"), None);
    }

    #[test]
    fn a_snippet_is_one_line_with_its_matches_flagged() {
        let part = |text: &str, hit| Part {
            text: text.into(),
            hit,
        };
        assert_eq!(
            parts("…## Рецепта\n\nза **\u{1}баница\u{2}** със  сирене…", true),
            [
                part("… Рецепта за ", false),
                part("баница", true),
                part(" със сирене…", false)
            ]
        );
        assert_eq!(parts("\u{1}Sofia\u{2} \n", true), [part("Sofia", true)]);
        assert_eq!(
            parts("\u{1}C#\u{2} \u{1}basics\u{2}", false),
            [part("C#", true), part(" ", false), part("basics", true)]
        );
    }
}
