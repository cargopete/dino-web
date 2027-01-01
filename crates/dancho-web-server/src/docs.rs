//! Documents, slide decks and spreadsheets, built by `deploy/docgen.py` from an outline the
//! model writes. python-docx and python-pptx are far ahead of anything in Rust.

use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;

use anyhow::Context;
use anyhow::bail;
use serde_json::Value;
use tokio::io::AsyncBufReadExt;
use tokio::io::AsyncWriteExt;

pub const DOCX: &str = "application/vnd.openxmlformats-officedocument.wordprocessingml.document";
pub const PPTX: &str = "application/vnd.openxmlformats-officedocument.presentationml.presentation";
pub const XLSX: &str = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet";
pub const CSV: &str = "text/csv";
pub const XLS: &str = "application/vnd.ms-excel";
pub const ODS: &str = "application/vnd.oasis.opendocument.spreadsheet";
pub const ODT: &str = "application/vnd.oasis.opendocument.text";
pub const ODP: &str = "application/vnd.oasis.opendocument.presentation";
pub const EPUB: &str = "application/epub+zip";
pub const RTF: &str = "application/rtf";
pub const TXT: &str = "text/plain";
pub const MD: &str = "text/markdown";
pub const HTML: &str = "text/html";
pub const DOC: &str = "application/msword";
pub const PPT: &str = "application/vnd.ms-powerpoint";
/// Only ever unpacked into a project's files, never read as one.
pub const ZIP: &str = "application/zip";
const TIMEOUT: Duration = Duration::from_secs(60);
/// How long one OCR'd page of a chat attachment may go without a line.
const OCR_IDLE: Duration = Duration::from_secs(120);
const MAX_BYTES: u64 = 30 * 1024 * 1024;
/// A reply as Word is text and equations; this is a long book's worth.
pub const MAX_REPLY_DOCX_BYTES: usize = 10 * 1024 * 1024;
/// A deck is turned into a PDF first, which takes `LibreOffice` a while.
const RENDER_TIMEOUT: Duration = Duration::from_secs(300);

/// The command that runs the generator, split on whitespace, as configured.
pub struct DocGen {
    program: String,
    args: Vec<String>,
}

/// What the model is told when the server, not the outline, is at fault. The detail is logged.
pub const HOST_FAULT: &str = "the file could not be made because of a fault on the server, not in \
     the outline. Tell the person briefly that making the file failed on our side and to try again \
     in a few minutes. Do not quote this message or any error text.";

/// Whether the generator died of the host (a full disk, a permission) rather than the spec.
fn host_fault(last: &str) -> bool {
    ["OSError", "PermissionError", "MemoryError"]
        .iter()
        .any(|kind| last.starts_with(kind))
}

impl DocGen {
    pub fn parse(command: &str) -> Option<Self> {
        let mut parts = command.split_whitespace().map(str::to_owned);
        Some(Self {
            program: parts.next()?,
            args: parts.collect(),
        })
    }

    /// Runs the generator on `spec` and returns the file's bytes, and a PDF of
    /// it when `spec` asks for one.
    pub async fn build(&self, spec: &Value) -> anyhow::Result<Built> {
        let out: PathBuf = std::env::temp_dir().join(format!("dancho-doc-{}", crate::db::new_id()));
        let mut pdf_out = out.clone().into_os_string();
        pdf_out.push(".pdf");
        let pdf_out = PathBuf::from(pdf_out);
        let mut child = tokio::process::Command::new(&self.program)
            .args(&self.args)
            .arg(&out)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .context("the document generator could not be started")?;
        let mut stdin = child.stdin.take().context("no stdin for the generator")?;
        stdin.write_all(spec.to_string().as_bytes()).await?;
        drop(stdin);
        let output = tokio::time::timeout(TIMEOUT, child.wait_with_output())
            .await
            .context("the document took too long to build")??;
        let said = String::from_utf8_lossy(&output.stderr);
        let result = async {
            if !output.status.success() {
                let last = said.lines().last().unwrap_or("no message");
                if host_fault(last) {
                    tracing::error!("the document generator failed on the host: {said}");
                    bail!(HOST_FAULT);
                }
                bail!("the document could not be built: {last}");
            }
            if tokio::fs::metadata(&out).await?.len() > MAX_BYTES {
                bail!("the document came out larger than expected");
            }
            let bytes = tokio::fs::read(&out).await?;
            let pdf = if spec["pdf"].as_bool() == Some(true) {
                Some(match tokio::fs::read(&pdf_out).await {
                    Ok(pdf) if pdf.len() as u64 <= MAX_BYTES => Ok(pdf),
                    Ok(_) => Err("the PDF came out larger than expected".to_owned()),
                    Err(_) => Err(said
                        .lines()
                        .rev()
                        .find_map(|line| line.strip_prefix("pdf failed: "))
                        .unwrap_or("no PDF was written")
                        .to_owned()),
                })
            } else {
                None
            };
            let contents = String::from_utf8_lossy(&output.stdout)
                .lines()
                .last()
                .and_then(|line| serde_json::from_str::<Value>(line).ok())
                .and_then(|found| describe_contents(&found));
            Ok(Built {
                bytes,
                pdf,
                contents,
            })
        }
        .await;
        let _ = tokio::fs::remove_file(&out).await;
        let _ = tokio::fs::remove_file(&pdf_out).await;
        result
    }
}

impl DocGen {
    /// A PDF of a .docx the browser built from a reply, by `LibreOffice`.
    pub async fn pdf_of_docx(&self, docx: &[u8]) -> anyhow::Result<Vec<u8>> {
        // Each conversion is a whole LibreOffice process; a queue of them should not starve chat.
        static CONVERSIONS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(2);
        let _turn = CONVERSIONS.acquire().await?;
        let stem = std::env::temp_dir().join(format!("dancho-pdf-{}", crate::db::new_id()));
        let source = stem.with_extension("docx");
        let out = stem.with_extension("pdf");
        tokio::fs::write(&source, docx).await?;
        let result = async {
            let mut child = tokio::process::Command::new(&self.program)
                .args(&self.args)
                .arg(&out)
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::piped())
                .kill_on_drop(true)
                .spawn()
                .context("the document generator could not be started")?;
            let mut stdin = child.stdin.take().context("no stdin for the generator")?;
            let spec = serde_json::json!({ "kind": "pdf", "source": source });
            stdin.write_all(spec.to_string().as_bytes()).await?;
            drop(stdin);
            let output = tokio::time::timeout(TIMEOUT, child.wait_with_output())
                .await
                .context("the PDF took too long to make")??;
            match tokio::fs::read(&out).await {
                Ok(pdf) if pdf.len() as u64 <= MAX_BYTES => Ok(pdf),
                Ok(_) => bail!("the PDF came out larger than expected"),
                Err(_) => {
                    let said = String::from_utf8_lossy(&output.stderr);
                    bail!(
                        "{}",
                        said.lines()
                            .rev()
                            .find_map(|line| line.strip_prefix("pdf failed: "))
                            .unwrap_or("no PDF was written")
                    )
                }
            }
        }
        .await;
        let _ = tokio::fs::remove_file(&source).await;
        let _ = tokio::fs::remove_file(&out).await;
        result
    }
}

/// A made file, and its PDF when one was asked for, or why there is none.
pub struct Built {
    pub bytes: Vec<u8>,
    pub pdf: Option<Result<Vec<u8>, String>>,
    /// What the generator found in the finished file, as a sentence for the model.
    pub contents: Option<String>,
}

/// Says what a finished file holds, from the generator's read-back of it.
pub fn describe_contents(found: &Value) -> Option<String> {
    let yes = |key: &str| found[key].as_bool().unwrap_or(false);
    let count = |key: &str| found[key].as_u64().unwrap_or(0);
    let mut facts = Vec::new();
    match found["kind"].as_str()? {
        "docx" => {
            facts.push(format!(
                "page numbers in the footer: {}",
                if yes("page_numbers") { "yes" } else { "no" }
            ));
            facts.push(format!(
                "automatic table of contents: {}",
                if yes("contents") { "yes" } else { "no" }
            ));
            facts.push(format!("tables: {}", count("tables")));
            facts.push(format!("pictures: {}", count("pictures")));
        }
        "pptx" => {
            facts.push(format!("slides: {}", count("slides")));
            facts.push(format!(
                "slide numbers: {}",
                if yes("slide_numbers") { "yes" } else { "no" }
            ));
            facts.push(format!("tables: {}", count("tables")));
            facts.push(format!("pictures: {}", count("pictures")));
        }
        "xlsx" => facts.push(format!("sheets: {}", count("sheets"))),
        _ => return None,
    }
    facts.push(format!("charts: {}", count("charts")));
    Some(format!(
        "Checked in the finished file: {}. Describe only what this confirms. For a feature it \
         shows as no or 0 (charts, an automatic contents, slide numbers), do not say the file has \
         it; if the person asked for it, say plainly it is not in the file.",
        facts.join("; ")
    ))
}

pub fn is_spreadsheet(media_type: &str) -> bool {
    [XLSX, XLS, ODS, CSV].contains(&media_type)
}

/// Columns kept of a wide sheet: its first, which name the rows, and its last,
/// which in a series are the latest dates. A bnb.bg series runs 86 columns
/// from 2005, and its households row is row 91, past any cap taken whole.
pub const LEADING_COLUMNS: usize = 3;
pub const LATEST_COLUMNS: usize = 16;

/// Each row of a sheet read by extract.py cut to its first and latest columns, and the
/// widest row's column count, 0 when no row needed cutting.
pub fn first_and_latest_columns(text: &str) -> (String, usize) {
    let keep = LEADING_COLUMNS + LATEST_COLUMNS;
    let mut widest = 0;
    let rows: Vec<String> = text
        .lines()
        .map(|line| {
            let cells: Vec<&str> = line.split(" | ").collect();
            // The row number comes first, so a row's columns start one cell in.
            if cells.len() <= keep + 1 {
                return line.to_owned();
            }
            widest = widest.max(cells.len() - 1);
            let mut kept = cells[..=LEADING_COLUMNS].to_vec();
            kept.push("…");
            kept.extend_from_slice(&cells[cells.len() - LATEST_COLUMNS..]);
            kept.join(" | ")
        })
        .collect();
    (rows.join("\n"), widest)
}

fn is_sheet_mark(line: &str) -> bool {
    (line.starts_with("[sheet ") || line.starts_with("[table ")) && line.ends_with(']')
}

/// The row number a grid line starts with, which the header line has none of.
fn row_number(line: &str) -> Option<&str> {
    let number = line.split(" | ").next()?;
    (!number.is_empty() && number.bytes().all(|b| b.is_ascii_digit())).then_some(number)
}

struct Sheet<'a> {
    mark: &'a str,
    lines: Vec<&'a str>,
}

impl Sheet<'_> {
    fn name(&self) -> &str {
        match self.mark.trim_start_matches('[').trim_end_matches(']') {
            "" => "the sheet",
            name => name,
        }
    }

    fn rows(&self) -> impl DoubleEndedIterator<Item = &str> {
        self.lines.iter().copied().filter_map(row_number)
    }

    fn size(&self) -> usize {
        self.mark.chars().count()
            + self
                .lines
                .iter()
                .map(|l| l.chars().count() + 1)
                .sum::<usize>()
    }

    fn summary(&self) -> String {
        let rows = self.rows().count();
        let span = match (self.rows().next(), self.rows().next_back()) {
            (Some(first), Some(last)) => format!(", rows {first}-{last}"),
            _ => String::new(),
        };
        let columns = self
            .lines
            .iter()
            .find(|line| line.starts_with("  | "))
            .and_then(|header| header.rsplit(" | ").next())
            .map(|last| format!(", columns A-{last}"))
            .unwrap_or_default();
        format!("{} ({rows} rows{span}{columns})", self.name())
    }

    /// The sheet in at most `budget` characters, cut between rows and saying where.
    fn fitted(&self, budget: usize) -> String {
        use std::fmt::Write as _;
        let whole = std::iter::once(self.mark)
            .chain(self.lines.iter().copied())
            .filter(|l| !l.is_empty())
            .collect::<Vec<_>>()
            .join("\n");
        if whole.chars().count() <= budget {
            return whole;
        }
        let (trimmed, widest) = first_and_latest_columns(&self.lines.join("\n"));
        let columns = if widest > 0 {
            format!(
                " Each row shows its first {LEADING_COLUMNS} and latest {LATEST_COLUMNS} of {widest} columns."
            )
        } else {
            String::new()
        };
        let total = self.rows().count();
        let reserve = 160 + self.name().chars().count() + columns.chars().count();
        let mut out = self.mark.to_owned();
        let mut used = out.chars().count();
        let (mut kept, mut last) = (0, None);
        for line in trimmed.lines().filter(|l| !l.is_empty()) {
            let size = line.chars().count() + 1;
            if used + size + reserve > budget {
                break;
            }
            if !out.is_empty() {
                out.push('\n');
            }
            out.push_str(line);
            used += size;
            if let Some(number) = row_number(line) {
                kept += 1;
                last = Some(number);
            }
        }
        let through = last
            .map(|n| format!(", through row {n}"))
            .unwrap_or_default();
        let _ = write!(
            out,
            "\n[{}: {kept} of {total} rows shown{through}; the rest are left out.{columns}]",
            self.name()
        );
        out
    }
}

fn sheets(text: &str) -> Vec<Sheet<'_>> {
    let mut sheets: Vec<Sheet> = Vec::new();
    for line in text.lines() {
        if is_sheet_mark(line) {
            sheets.push(Sheet {
                mark: line,
                lines: Vec::new(),
            });
        } else if let Some(sheet) = sheets.last_mut() {
            sheet.lines.push(line);
        } else {
            sheets.push(Sheet {
                mark: "",
                lines: vec![line],
            });
        }
    }
    sheets
}

/// What one call of `read_sheet` may return.
pub const MAX_SHEET_READ: usize = 30_000;

/// `AB` as 28, as Excel numbers its columns.
fn column_number(letters: &str) -> Option<u32> {
    let letters = letters.trim().to_ascii_uppercase();
    if letters.is_empty() || letters.len() > 3 || !letters.bytes().all(|b| b.is_ascii_uppercase()) {
        return None;
    }
    Some(
        letters
            .bytes()
            .fold(0, |n, b| n * 26 + u32::from(b - b'A' + 1)),
    )
}

/// `"250-300"` or `"300"` as an inclusive range of whatever `parse` reads.
fn span<T: Copy + PartialOrd>(part: &str, parse: impl Fn(&str) -> Option<T>) -> Option<(T, T)> {
    let (from, to) = part.split_once('-').unwrap_or((part, part));
    let (from, to) = (parse(from.trim())?, parse(to.trim())?);
    Some(if from <= to { (from, to) } else { (to, from) })
}

/// The places in a row, after its row number, of the columns `spec` names: all when absent.
fn wanted_columns(header: &[&str], spec: Option<&str>) -> Result<Vec<usize>, String> {
    let spans = match spec.map(str::trim).filter(|c| !c.is_empty()) {
        Some(spec) => Some(
            spec.split(',')
                .map(|part| span(part, column_number))
                .collect::<Option<Vec<_>>>()
                .ok_or_else(|| format!("columns are given like A-C, CZ, not \"{spec}\""))?,
        ),
        None => None,
    };
    let keep: Vec<usize> = header
        .iter()
        .enumerate()
        .filter(|(_, letters)| {
            spans.as_ref().is_none_or(|spans| {
                column_number(letters)
                    .is_some_and(|n| spans.iter().any(|&(a, b)| (a..=b).contains(&n)))
            })
        })
        .map(|(i, _)| i)
        .collect();
    if keep.is_empty() {
        return Err("none of those columns has anything in it".into());
    }
    Ok(keep)
}

/// The rows and columns asked for of one sheet of a spreadsheet's full text, in at most
/// `limit` characters. `sheet` is its name or number; `rows` like `"250-300"` and `columns`
/// like `"A-C, CZ"`, each all of them when absent.
pub fn read_sheet(
    text: &str,
    sheet: &str,
    rows: Option<&str>,
    columns: Option<&str>,
    limit: usize,
) -> Result<String, String> {
    use std::fmt::Write as _;

    let all = sheets(text);
    let wanted = sheet.trim().to_lowercase();
    let found = all.iter().find(|s| {
        let name = s.name().to_lowercase();
        let (number, title) = name.split_once(": ").unwrap_or((&name, ""));
        let number = number
            .trim_start_matches("sheet ")
            .trim_start_matches("table ");
        wanted == name || wanted == title || wanted == number
    });
    let found = match found {
        Some(found) => found,
        None if all.len() == 1 && (wanted.is_empty() || all[0].mark.is_empty()) => &all[0],
        None => {
            let names: Vec<&str> = all.iter().map(Sheet::name).collect();
            return Err(format!(
                "there is no sheet \"{sheet}\"; it has {}",
                names.join("; ")
            ));
        }
    };
    let rows = match rows.map(str::trim).filter(|r| !r.is_empty()) {
        Some(spec) => Some(
            span(spec, |n| n.parse::<u64>().ok())
                .ok_or_else(|| format!("rows are given like 250-300, not \"{spec}\""))?,
        ),
        None => None,
    };
    let header: Vec<&str> = found
        .lines
        .iter()
        .find(|line| line.starts_with("  | "))
        .map(|h| h.split(" | ").skip(1).collect())
        .unwrap_or_default();
    let keep = wanted_columns(&header, columns)
        .map_err(|e| format!("{e}; {} has columns {}", found.name(), header.join(", ")))?;
    let pick = |cells: &[&str]| -> String {
        keep.iter()
            .filter_map(|&i| cells.get(i).copied())
            .collect::<Vec<_>>()
            .join(" | ")
    };
    let mut out = format!("[{}]\n  | {}", found.name(), pick(&header));
    let mut used = out.chars().count();
    let (mut shown, mut matched, mut through) = (0_usize, 0_usize, 0_u64);
    for line in &found.lines {
        let Some(number) = row_number(line).and_then(|n| n.parse::<u64>().ok()) else {
            continue;
        };
        if rows.is_some_and(|(a, b)| !(a..=b).contains(&number)) {
            continue;
        }
        matched += 1;
        if shown + 1 < matched {
            continue;
        }
        let cells: Vec<&str> = line.split(" | ").skip(1).collect();
        let row = format!("{number} | {}", pick(&cells));
        let size = row.chars().count() + 1;
        if used + size + 200 > limit {
            continue;
        }
        let _ = write!(out, "\n{row}");
        used += size;
        shown += 1;
        through = number;
    }
    if matched == 0 {
        let has = match (found.rows().next(), found.rows().next_back()) {
            (Some(a), Some(b)) => format!("rows {a}-{b}"),
            _ => "no rows".into(),
        };
        return Ok(format!(
            "[{}: no row asked for has anything in it; the sheet has {has}.]",
            found.name()
        ));
    }
    if shown < matched {
        let _ = write!(
            out,
            "\n[Only {shown} of the {matched} rows asked for fit, through row {through}; ask \
             again for the rest, or for fewer columns.]"
        );
    }
    Ok(out)
}

/// A spreadsheet's text over `limit`: every sheet named first, then each cut to its share,
/// so a wide first sheet cannot fill the budget and hide the others.
pub fn fit_sheets(text: &str, limit: usize) -> String {
    let sheets = sheets(text);
    let summaries: Vec<String> = sheets.iter().map(Sheet::summary).collect();
    let index = format!(
        "[A large spreadsheet, shown in part. It has {} sheet(s): {}. Each is cut below as noted; \
         a row or column left out is not in this text. Read it with read_sheet, or say it was \
         left out; never fill it in from a pattern in the rows shown.]",
        sheets.len(),
        summaries.join("; ")
    );
    let separators = 2 * (sheets.len() + 1);
    let mut left = limit.saturating_sub(index.chars().count() + separators);
    // Small sheets go whole; what they leave is shared among the bigger ones.
    let mut order: Vec<usize> = (0..sheets.len()).collect();
    order.sort_by_key(|&i| sheets[i].size());
    let mut budgets = vec![0; sheets.len()];
    for (done, &i) in order.iter().enumerate() {
        let share = left / (sheets.len() - done);
        budgets[i] = sheets[i].size().min(share);
        left -= budgets[i];
    }
    let mut out = index;
    for (sheet, budget) in sheets.iter().zip(budgets) {
        out.push_str("\n\n");
        out.push_str(&sheet.fitted(budget));
    }
    if out.chars().count() > limit {
        out = out.chars().take(limit).collect();
    }
    out
}

/// Reads the text out of a document with `deploy/extract.py`.
pub struct Extractor {
    program: String,
    args: Vec<String>,
}

/// About 15,000 tokens of text per file: enough for a contract or a CV, not a book.
pub const MAX_TEXT_CHARS: usize = 50_000;

impl Extractor {
    pub fn parse(command: &str) -> Option<Self> {
        let mut parts = command.split_whitespace().map(str::to_owned);
        Some(Self {
            program: parts.next()?,
            args: parts.collect(),
        })
    }

    /// The file's text, cut to [`MAX_TEXT_CHARS`], and whether it was cut.
    pub async fn text(
        &self,
        path: &std::path::Path,
        media_type: &str,
    ) -> anyhow::Result<(String, bool)> {
        self.text_up_to(path, media_type, MAX_TEXT_CHARS).await
    }

    /// The file's text, cut to `limit` characters, and whether it was cut.
    pub async fn text_up_to(
        &self,
        path: &std::path::Path,
        media_type: &str,
        limit: usize,
    ) -> anyhow::Result<(String, bool)> {
        let child = tokio::process::Command::new(&self.program)
            .args(&self.args)
            .arg(path)
            .arg(media_type)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .context("the file reader could not be started")?;
        let output = tokio::time::timeout(TIMEOUT, child.wait_with_output())
            .await
            .context("reading the file took too long")??;
        if !output.status.success() {
            let said = String::from_utf8_lossy(&output.stderr);
            bail!(
                "{}",
                said.lines().last().unwrap_or("the file could not be read")
            );
        }
        let text = String::from_utf8_lossy(&output.stdout);
        if text.chars().count() <= limit {
            Ok((text.into_owned(), false))
        } else if is_spreadsheet(media_type) {
            Ok((fit_sheets(&text, limit), true))
        } else {
            Ok((text.chars().take(limit).collect(), true))
        }
    }

    /// The text of a file with no text layer, read the way a project reads it:
    /// pages are OCR'd, and at most `max_pages` of them are kept. Returns the
    /// text, whether later pages were left out, and how many pages were OCR'd.
    pub async fn ocr_text(
        &self,
        path: &std::path::Path,
        media_type: &str,
        max_pages: i64,
    ) -> anyhow::Result<(String, bool, i64)> {
        let mut text = String::new();
        let mut ocr_pages = 0i64;
        let mut cut = false;
        self.read_pages(path, media_type, OCR_IDLE, |update| {
            if update.number.is_some_and(|n| n > max_pages) || update.done > max_pages {
                cut = true;
                return std::future::ready(Ok(false));
            }
            if update.kind == "ocr" {
                ocr_pages += 1;
            }
            if !update.block.trim().is_empty() && update.kind != "empty" {
                if !text.is_empty() {
                    text.push_str("\n\n");
                }
                text.push_str(update.block.trim_end());
            }
            std::future::ready(Ok(true))
        })
        .await?;
        let text = text.trim().to_owned();
        if text.chars().count() > MAX_TEXT_CHARS {
            Ok((text.chars().take(MAX_TEXT_CHARS).collect(), true, ocr_pages))
        } else {
            Ok((text, cut, ocr_pages))
        }
    }

    /// Wraps a photo as a one-page PDF, so a project reads it like a scan.
    pub async fn image_pdf(
        &self,
        src: &std::path::Path,
        dst: &std::path::Path,
    ) -> anyhow::Result<()> {
        let output = tokio::time::timeout(
            TIMEOUT,
            tokio::process::Command::new(&self.program)
                .args(&self.args)
                .arg(src)
                .arg("image/jpeg")
                .arg("topdf")
                .arg(dst)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::piped())
                .kill_on_drop(true)
                .output(),
        )
        .await
        .context("wrapping the photo took too long")??;
        if !output.status.success() {
            bail!("the photo could not be wrapped as a PDF");
        }
        Ok(())
    }

    /// The given pages (or slides) as PNGs (a photo as a JPEG), for a vision model. Pages the file
    /// does not have are left out.
    pub async fn render(
        &self,
        path: &std::path::Path,
        media_type: &str,
        pages: &[i64],
    ) -> anyhow::Result<Vec<(i64, Vec<u8>)>> {
        let dir = std::env::temp_dir().join(format!("dancho-look-{}", crate::db::new_id()));
        tokio::fs::create_dir_all(&dir).await?;
        let listed = pages
            .iter()
            .map(i64::to_string)
            .collect::<Vec<_>>()
            .join(",");
        let result = async {
            let child = tokio::process::Command::new(&self.program)
                .args(&self.args)
                .arg(path)
                .arg(media_type)
                .arg("render")
                .arg(&dir)
                .arg(&listed)
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .kill_on_drop(true)
                .spawn()
                .context("the page renderer could not be started")?;
            let output = tokio::time::timeout(RENDER_TIMEOUT, child.wait_with_output())
                .await
                .context("drawing the pages took too long")??;
            if !output.status.success() {
                let said = String::from_utf8_lossy(&output.stderr);
                bail!(
                    "{}",
                    said.lines()
                        .last()
                        .unwrap_or("the pages could not be drawn")
                );
            }
            let mut drawn = Vec::new();
            for &page in pages {
                for extension in ["png", "jpg"] {
                    if let Ok(image) =
                        tokio::fs::read(dir.join(format!("{page}.{extension}"))).await
                    {
                        drawn.push((page, image));
                        break;
                    }
                }
            }
            Ok(drawn)
        }
        .await;
        let _ = tokio::fs::remove_dir_all(&dir).await;
        result
    }

    /// Reads the file page by page. `on_page` sees each page as it is printed;
    /// returning `false` stops the read. There is no limit on the whole file:
    /// `idle` is how long one page may go without producing a line.
    pub async fn read_pages<F, Fut>(
        &self,
        path: &std::path::Path,
        media_type: &str,
        idle: Duration,
        mut on_page: F,
    ) -> anyhow::Result<()>
    where
        F: FnMut(PageUpdate) -> Fut,
        Fut: std::future::Future<Output = anyhow::Result<bool>>,
    {
        let mut child = tokio::process::Command::new(&self.program)
            .args(&self.args)
            .arg(path)
            .arg(media_type)
            .arg("ocr")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .context("the file reader could not be started")?;
        let stdout = child
            .stdout
            .take()
            .context("no stdout from the file reader")?;
        let mut stderr = child
            .stderr
            .take()
            .context("no stderr from the file reader")?;
        let errors = tokio::spawn(async move {
            let mut buf = Vec::new();
            let _ = tokio::io::AsyncReadExt::read_to_end(&mut stderr, &mut buf).await;
            String::from_utf8_lossy(&buf).into_owned()
        });
        let mut lines = tokio::io::BufReader::new(stdout).lines();
        let mut parser = PageParser::default();
        let mut stopped = false;
        loop {
            let line = match tokio::time::timeout(idle, lines.next_line()).await {
                Err(_elapsed) => {
                    let _ = child.start_kill();
                    let _ = child.wait().await;
                    let _ = errors.await;
                    bail!("reading a page took too long");
                }
                Ok(read) => read.context("the file reader stopped")?,
            };
            let Some(line) = line else { break };
            if let Some(update) = parser.push_line(&line)
                && !on_page(update).await?
            {
                stopped = true;
                break;
            }
        }
        if !stopped && let Some(update) = parser.finish() {
            let _ = on_page(update).await?;
        }
        if stopped {
            let _ = child.start_kill();
        }
        let status = child.wait().await.context("the file reader stopped")?;
        let said = errors.await.unwrap_or_default();
        if stopped {
            return Ok(());
        }
        if !status.success() {
            bail!(
                "{}",
                said.lines()
                    .rev()
                    .find(|line| !line.trim().is_empty())
                    .unwrap_or("the file could not be read")
            );
        }
        Ok(())
    }
}

/// One page, slide or sheet as the reader prints it, or the whole file when it
/// has no such marks. An empty `block` is only the page count, before page one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageUpdate {
    pub total: Option<i64>,
    pub done: i64,
    pub kind: &'static str,
    pub block: String,
    /// The page's (or slide's) number in the file, when the reader marked one.
    pub number: Option<i64>,
    pub look: Look,
}

/// What a vision model could add to a page's text, as the reader marks it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Look {
    pub figure: bool,
    pub maths: bool,
}

impl Look {
    pub fn any(self) -> bool {
        self.figure || self.maths
    }

    fn parse(line: &str) -> Option<Self> {
        let inner = line.trim().strip_prefix("[look:")?.strip_suffix(']')?;
        let mut look = Self::default();
        for word in inner.split(',').map(str::trim) {
            match word {
                "figure" => look.figure = true,
                "maths" => look.maths = true,
                _ => {}
            }
        }
        Some(look)
    }
}

#[derive(Default)]
struct PageParser {
    total: Option<i64>,
    done: i64,
    open: Option<OpenPage>,
    lead: String,
    marked: bool,
}

struct OpenPage {
    kind: &'static str,
    marker: String,
    number: i64,
    look: Look,
    body: String,
}

impl PageParser {
    fn push_line(&mut self, line: &str) -> Option<PageUpdate> {
        if let Some(total) = file_pages(line) {
            self.total = Some(total);
            return Some(self.note());
        }
        if let Some((kind, number, marker)) = page_marker(line) {
            self.marked = true;
            let update = self.take_open();
            self.open = Some(OpenPage {
                kind,
                marker,
                number,
                look: Look::default(),
                body: String::new(),
            });
            return update;
        }
        if let Some(open) = &mut self.open {
            if let Some(look) = Look::parse(line) {
                open.look = look;
                return None;
            }
            if !open.body.is_empty() {
                open.body.push('\n');
            }
            open.body.push_str(line);
        } else if !self.marked {
            if !self.lead.is_empty() {
                self.lead.push('\n');
            }
            self.lead.push_str(line);
        }
        None
    }

    fn finish(mut self) -> Option<PageUpdate> {
        if self.open.is_some() {
            return self.take_open();
        }
        if self.marked {
            return None;
        }
        let lead = self.lead.trim();
        if lead.is_empty() {
            return None;
        }
        self.done = 1;
        Some(PageUpdate {
            total: self.total,
            done: 1,
            kind: "text",
            block: format!("{lead}\n"),
            number: None,
            look: Look::default(),
        })
    }

    fn take_open(&mut self) -> Option<PageUpdate> {
        let open = self.open.take()?;
        self.done += 1;
        let body = open.body.trim_matches('\n');
        let block = if body.is_empty() {
            format!("{}\n", open.marker)
        } else {
            format!("{}\n{body}\n", open.marker)
        };
        Some(PageUpdate {
            total: self.total,
            done: self.done,
            kind: open.kind,
            block,
            number: Some(open.number),
            look: open.look,
        })
    }

    fn note(&self) -> PageUpdate {
        PageUpdate {
            total: self.total,
            done: self.done,
            kind: "text",
            block: String::new(),
            number: None,
            look: Look::default(),
        }
    }
}

fn file_pages(line: &str) -> Option<i64> {
    let inner = line.trim().strip_prefix('[')?.strip_suffix(']')?;
    inner.strip_prefix("file pages=")?.trim().parse().ok()
}

/// Whether the page was OCR'd, empty, or ordinary text, its number, and the marker line.
fn page_marker(line: &str) -> Option<(&'static str, i64, String)> {
    let trimmed = line.trim();
    let inner = trimmed.strip_prefix('[')?.strip_suffix(']')?;
    let rest = inner
        .strip_prefix("page ")
        .or_else(|| inner.strip_prefix("slide "))
        .or_else(|| inner.strip_prefix("sheet "))?;
    let (number, note) = match rest.split_once(':') {
        Some((number, note)) => (number.trim(), note.trim()),
        None => (rest.trim(), ""),
    };
    let number = number.parse::<i64>().ok()?;
    // A printed page number may follow, as in `ocr, p. 35`.
    let kind = match note.split(',').next().map(str::trim) {
        Some("ocr") => "ocr",
        Some("no text") => "empty",
        _ => "text",
    };
    Some((kind, number, trimmed.to_owned()))
}

/// What a download is called: the title, made safe for a filename.
pub fn filename(title: &str, media_type: &str) -> String {
    let stem: String = title
        .chars()
        .fold(String::new(), |mut out, c| {
            match c {
                // Reserved in a name on Windows or macOS; a title's colon reads as a dash.
                ':' => out.push_str(" - "),
                '/' | '\\' | '*' | '?' | '"' | '<' | '>' | '|' => out.push(' '),
                c if c.is_control() => out.push(' '),
                c => out.push(c),
            }
            out
        })
        .split_whitespace()
        .filter(|word| !word.chars().all(|c| c == '.'))
        .collect::<Vec<_>>()
        .join(" ");
    let stem: String = stem.chars().take(80).collect();
    let stem = stem.trim_matches(|c: char| c == '.' || c == '-' || c.is_whitespace());
    let stem = if stem.is_empty() { "dino-web" } else { stem };
    format!("{stem}.{}", extension(media_type))
}

pub fn extension(media_type: &str) -> &'static str {
    match media_type {
        DOCX => "docx",
        PPTX => "pptx",
        XLSX => "xlsx",
        CSV => "csv",
        XLS => "xls",
        ODS => "ods",
        ODT => "odt",
        ODP => "odp",
        EPUB => "epub",
        RTF => "rtf",
        TXT => "txt",
        HTML => "html",
        DOC => "doc",
        PPT => "ppt",
        ZIP => "zip",
        "audio/mpeg" => "mp3",
        "audio/aac" => "aac",
        "audio/mp4" => "m4a",
        "audio/wav" => "wav",
        "audio/ogg" => "ogg",
        "audio/flac" => "flac",
        "audio/webm" => "webm",
        "video/mp4" => "mp4",
        "image/jpeg" => "jpg",
        "image/webp" => "webp",
        "application/pdf" => "pdf",
        "text/markdown" => "md",
        _ => "png",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A grid as extract.py prints it: `width` columns of `rN cM` cells.
    fn grid(rows: usize, width: usize) -> String {
        let letters: Vec<String> = (1..=width).map(|c| format!("C{c}")).collect();
        let mut lines = vec![format!("  | {}", letters.join(" | "))];
        for r in 1..=rows {
            let cells: Vec<String> = (1..=width).map(|c| format!("r{r}c{c}")).collect();
            lines.push(format!("{r} | {}", cells.join(" | ")));
        }
        lines.join("\n")
    }

    #[test]
    fn a_wide_first_sheet_leaves_room_for_the_others() {
        let text = format!(
            "[sheet 1: Данни]\n{}\n\n[sheet 2: Обобщение]\n  | A | B\n1 | Общо | DISTINCT-42",
            grid(400, 238)
        );
        assert!(text.chars().count() > 10 * MAX_TEXT_CHARS);
        let fitted = fit_sheets(&text, MAX_TEXT_CHARS);
        assert!(fitted.chars().count() <= MAX_TEXT_CHARS);
        assert!(fitted.starts_with("[A large spreadsheet, shown in part. It has 2 sheet(s): sheet 1: Данни (400 rows, rows 1-400, columns A-C238); sheet 2: Обобщение (1 rows, rows 1-1, columns A-B)."), "{}", &fitted[..300]);
        assert!(fitted.contains("[sheet 2: Обобщение]\n  | A | B\n1 | Общо | DISTINCT-42"));
        // Every row of the first sheet is whole: its first and latest columns, nothing cut mid-cell.
        let rows: Vec<&str> = fitted
            .lines()
            .filter(|l| l.starts_with(|c: char| c.is_ascii_digit()) && l.contains("c238"))
            .collect();
        assert!(rows.len() > 50, "{}", rows.len());
        for (i, row) in rows.iter().enumerate() {
            let r = i + 1;
            assert!(
                row.starts_with(&format!("{r} | r{r}c1 | r{r}c2 | r{r}c3 | … | r{r}c223 |")),
                "{row}"
            );
            assert!(row.ends_with(&format!("r{r}c238")), "{row}");
        }
        let note = format!(
            "[sheet 1: Данни: {} of 400 rows shown, through row {}; the rest are left out. Each row shows its first 3 and latest 16 of 238 columns.]",
            rows.len(),
            rows.len()
        );
        assert!(fitted.contains(&note), "{note}");
    }

    #[test]
    fn a_range_is_read_from_the_whole_sheet() {
        let text = format!(
            "[sheet 1: Alpha]\n{}\n\n[sheet 2: Zeta]\n  | A | B | CZ\n1 | x | 1 | a\n300 | Zeta-300 | SENTINEL | z",
            grid(3, 3)
        );
        assert_eq!(
            read_sheet(&text, "zeta", Some("300"), Some("B"), MAX_SHEET_READ).unwrap(),
            "[sheet 2: Zeta]\n  | B\n300 | SENTINEL"
        );
        assert_eq!(
            read_sheet(&text, "2", Some("1-400"), Some("A, CZ"), MAX_SHEET_READ).unwrap(),
            "[sheet 2: Zeta]\n  | A | CZ\n1 | x | a\n300 | Zeta-300 | z"
        );
        assert_eq!(
            read_sheet(&text, "Alpha", Some("2"), None, MAX_SHEET_READ).unwrap(),
            "[sheet 1: Alpha]\n  | C1 | C2 | C3\n2 | r2c1 | r2c2 | r2c3"
        );
        assert!(
            read_sheet(&text, "Zeta", Some("150"), None, MAX_SHEET_READ)
                .unwrap()
                .contains("no row asked for has anything in it; the sheet has rows 1-300")
        );
        let missing = read_sheet(&text, "Beta", None, None, MAX_SHEET_READ).unwrap_err();
        assert_eq!(
            missing,
            "there is no sheet \"Beta\"; it has sheet 1: Alpha; sheet 2: Zeta"
        );
        assert!(read_sheet(&text, "Zeta", Some("x"), None, MAX_SHEET_READ).is_err());
        assert!(read_sheet(&text, "Zeta", None, Some("ZZZZ"), MAX_SHEET_READ).is_err());
    }

    #[test]
    fn a_range_too_large_says_how_far_it_got() {
        let text = format!("[sheet 1: Wide]\n{}", grid(200, 50));
        let read = read_sheet(&text, "Wide", None, None, 5_000).unwrap();
        assert!(read.chars().count() <= 5_000);
        let shown = read
            .lines()
            .filter(|l| l.starts_with(|c: char| c.is_ascii_digit()))
            .count();
        assert!(read.ends_with(&format!("[Only {shown} of the 200 rows asked for fit, through row {shown}; ask again for the rest, or for fewer columns.]")), "{read}");
    }

    #[test]
    fn a_sheet_that_fits_is_left_as_it_is() {
        let text = format!("[sheet 1: A]\n{}", grid(5, 4));
        assert_eq!(
            fit_sheets(&text, 10_000)
                .lines()
                .skip(2)
                .collect::<Vec<_>>()
                .join("\n"),
            text
        );
    }

    fn openpyxl_ready() -> bool {
        std::process::Command::new("python3")
            .args(["-c", "import openpyxl"])
            .status()
            .is_ok_and(|status| status.success())
    }

    #[tokio::test]
    async fn a_wide_workbook_is_read_with_every_sheet_named() {
        if !openpyxl_ready() {
            assert!(
                std::env::var_os("CI").is_none(),
                "openpyxl is required in CI"
            );
            eprintln!("skipping: openpyxl is not installed");
            return;
        }
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let dir = std::env::temp_dir().join(format!("dancho-xlsx-{}", crate::db::new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (wide, small) = (dir.join("wide"), dir.join("small"));
        let made = std::process::Command::new("python3")
            .args([
                "-c",
                "import sys
from openpyxl import Workbook
book = Workbook()
book.active.title = 'Население'
for r in range(1, 301):
    book.active.append([f'обл. {r}', *[r * 1000 + c for c in range(1, 240)]])
book.create_sheet('Бележки').append(['Източник', 'НСИ-2025-ОТЛИЧЕН'])
book.save(sys.argv[1])
small = Workbook()
small.active.append(['Месец', 'Сума'])
small.active.append(['2025-12', 1234.5])
small.save(sys.argv[2])
",
            ])
            .arg(&wide)
            .arg(&small)
            .status()
            .unwrap();
        assert!(made.success());
        let script = root.join("deploy/extract.py");
        let extractor = Extractor::parse(&format!("python3 {}", script.display())).unwrap();

        let (text, cut) = extractor.text(&wide, XLSX).await.unwrap();
        assert!(cut);
        assert!(text.chars().count() <= MAX_TEXT_CHARS);
        assert!(
            text.contains("[sheet 1: Население]") && text.contains("[sheet 2: Бележки]"),
            "{}",
            &text[..400]
        );
        assert!(text.contains("1 | Източник | НСИ-2025-ОТЛИЧЕН"));
        assert!(text.contains("of 300 rows shown"));
        let last = text
            .lines()
            .rfind(|l| l.starts_with(|c: char| c.is_ascii_digit()) && l.contains("обл."))
            .unwrap();
        assert!(last.ends_with("239"), "{last}");

        let (text, cut) = extractor.text(&small, XLSX).await.unwrap();
        assert!(!cut);
        assert_eq!(
            text,
            "[sheet 1: Sheet]\n  | A | B\n1 | Месец | Сума\n2 | 2025-12 | 1234.5"
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn pages_are_split_as_they_arrive() {
        let mut parser = PageParser::default();
        let head = parser.push_line("[file pages=3]").unwrap();
        assert_eq!(head.total, Some(3));
        assert!(head.block.is_empty());
        assert!(parser.push_line("[page 1]").is_none());
        assert!(parser.push_line("[look: figure, maths]").is_none());
        assert!(parser.push_line("First.").is_none());
        let second = parser.push_line("[page 2: ocr]").unwrap();
        assert_eq!(second.kind, "text");
        assert_eq!(second.block, "[page 1]\nFirst.\n");
        assert_eq!(second.number, Some(1));
        assert_eq!(
            second.look,
            Look {
                figure: true,
                maths: true
            }
        );
        assert!(parser.push_line("Сканирано.").is_none());
        let third = parser.push_line("[page 3: no text]").unwrap();
        assert_eq!(third.kind, "ocr");
        assert!(!third.look.any());
        assert_eq!(third.block, "[page 2: ocr]\nСканирано.\n");
        let last = parser.finish().unwrap();
        assert_eq!(last.kind, "empty");
        assert_eq!(last.done, 3);
        assert_eq!(last.block, "[page 3: no text]\n");
    }

    #[test]
    fn a_file_without_page_marks_is_one_block() {
        let mut parser = PageParser::default();
        assert!(parser.push_line("Договор за наем.").is_none());
        let done = parser.finish().unwrap();
        assert_eq!(done.kind, "text");
        assert_eq!(done.block, "Договор за наем.\n");
        assert_eq!(done.total, None);
    }

    #[test]
    fn filenames_keep_cyrillic_and_punctuation_and_drop_the_rest() {
        assert_eq!(
            filename("Писмо до общината: ремонт/улица", DOCX),
            "Писмо до общината - ремонт улица.docx"
        );
        assert_eq!(
            filename(
                "PRML Chapters 1–4: Detailed Study Guide (v2), Part I.",
                DOCX
            ),
            "PRML Chapters 1–4 - Detailed Study Guide (v2), Part I.docx"
        );
        assert_eq!(filename("../../etc", PPTX), "etc.pptx");
        assert_eq!(filename("", DOCX), "dino-web.docx");
    }
}
