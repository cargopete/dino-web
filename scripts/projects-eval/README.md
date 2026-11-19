# Projects benchmark

Measures how well a project answers questions about its files: correctness
against gold answers, whether the cited pages hold the support, whether it
says so when the files do not, latency, and the length of a long answer. The
same questions go to Dancho in production and, as a baseline, to Claude through
the Anthropic API. ChatGPT and Grok Projects have no API for projects, so they
are run by hand with the protocol below.

There are two question sets. `questions.json` (v1, 40 questions) saturated:
Dancho and Claude both answered all of it. `questions-v2.json` (64 questions)
is the one to run now; the v1 description further down still applies to the
harness, except where this section says otherwise.

## Version 2

### Corpus

Three documents, listed in `corpus.json`:

- **OpenStax Calculus Volume 1**, as in v1.
- **OpenStax Calculus Volume 2, chapters 5 and 6** (Sequences and Series, Power
  Series): PDF pages 381 to 542 of the web edition, cut by `fetch_corpus.py`
  into a 162-page file, not committed (CC BY-NC-SA 4.0). Its mathematics is
  drawn as vector graphics, so the text layer has the prose but almost no
  formulas or table values: a system that reads only the text cannot see them.
  Gold pages are pages of the cut file; the printed number is that plus 372.
- **Производна**, the Bulgarian Wikipedia article, as in v1.

All of Volume 2 would not fit in the Claude baseline's context next to
Volume 1, which is why it is two chapters.

### Questions

| category | n | what it tests |
|---|---|---|
| multihop | 7 | a chain of results across distant chapters of Volume 1 |
| near_miss | 8 | the book says something close to the question's premise but different (open vs closed intervals, an inconclusive test, the same theorem number in two books, a worked example whose statement and solution disagree) |
| numeric | 8 | the book's exact values from worked examples |
| drawn | 10 | a table value or formula that exists only as graphics in Volume 2 |
| bg_paraphrase | 8 | Bulgarian questions that paraphrase English content without its words |
| cross_doc | 8 | answers that need two documents |
| long | 4 | two study guides (one must cover every section and subsection of Volume 1 chapter 4 with correct page ranges), a comparison table and a quiz with an answer key, each scored item by item against a rubric |
| unanswerable | 8 | topics next to covered ones (Raabe's test, Stirling's formula, Darboux's theorem...) that no document contains |
| collection | 3 | questions about the files rather than a passage: which file covers a topic (and that Volume 1 only mentions Taylor once), which files define the derivative and which is in Bulgarian, which file to open for each of two topics |

The collection questions (C1 to C3, added for #285) are answered by naming files and their
sections; their gold pages are where each topic starts, so citation hit still applies. Dancho
answers them from the file summaries, topics and project overview that `list_project_files`
returns, which are made after a file is read. Files read before the release that added them
are summarised in the background, one every ten seconds, so allow a few minutes after that
deploy before a run.

`verify.py --questions questions-v2.json` checks every evidence snippet on its
gold page, that each `drawn` value is missing from its page's text layer while
its anchor text is there (each was also read off the rendered page), and that
every unanswerable's terms occur in none of the documents. A strong model can
compute some drawn values (a partial sum, a Maclaurin series) without reading
the page; the judge's `refused` flag records an answer that says it could not
find them in the documents, and those count as false refusals.

### Measures added in v2

- **Retrieval recall@k, without the model.** `retrieval.py` sends each
  question's `queries` (short searches, one per hop, written as a person or the
  model would type them; Bulgarian for the Bulgarian questions) to the project's
  search endpoint, which runs the same retrieval as the model's search tool and
  returns its top 8. It spends no messages. `recall±1` also counts a passage
  that starts on the page before the gold page, because a passage is labelled
  with its first page.
- **Source recall, with the model.** `run_dancho.py` now records every passage
  the reply was given (its document and PDF page) and every search the model
  ran, so the score shows whether the gold page was among what the model read.
- **Citation precision** per document: a cited page counts when it is within
  one page of a gold page of the same document.
- **Cost per answer.** Claude's from its token counts at list price, Dancho's
  from the `cost` every reply carries since 1.0.2 (also at list price). Runs
  before that read "not exposed".
- **Truncation**: replies cut off at the output limit.

### Running v2

```sh
.venv/bin/python scripts/projects-eval/fetch_corpus.py
.venv/bin/python scripts/projects-eval/verify.py --questions questions-v2.json

# once: adds the documents a project lacks (the QA account's "Projects benchmark",
# 01a1f255-ef74-7706-8dc3-f8592dce4309, holds all three since 2026-11-19)
.venv/bin/python scripts/projects-eval/setup_project.py --credentials qa-account.txt \
    --questions questions-v2.json --project <id>

.venv/bin/python scripts/projects-eval/retrieval.py --project <id> --credentials qa-account.txt \
    --questions questions-v2.json --out scripts/projects-eval/results/v2-<date>-retrieval.jsonl

# in batches: stops by itself when the day's messages run out; rerun the same
# command on the next day (the allowance resets at 00:00 UTC) and it resumes
.venv/bin/python scripts/projects-eval/run_dancho.py --project <id> --credentials qa-account.txt \
    --questions questions-v2.json --out scripts/projects-eval/results/v2-<date>-dancho.jsonl [--max N] [--keep N]

.venv/bin/python scripts/projects-eval/run_claude.py --questions questions-v2.json \
    --out scripts/projects-eval/results/v2-<date>-claude.jsonl
.venv/bin/python scripts/projects-eval/score.py scripts/projects-eval/results/v2-<date>-{dancho,claude}.jsonl \
    --questions questions-v2.json --retrieval scripts/projects-eval/results/v2-<date>-retrieval.jsonl \
    --report scripts/projects-eval/results/v2-RESULTS.md
```

Keep the date of the first batch in the file name for the whole run, so the
later batches append to it. A full Dancho run is 64 messages, more than one
day's 50; `--keep` leaves some of the day for other testing. The Claude
baseline cost $15.23 for all 60 on 2026-11-19 (the corpus is about 692,000
tokens, written once to the one-hour cache).

ChatGPT and Grok follow the protocol below with `questions-v2.json`, all three
files uploaded (`.corpus/calculus-volume-2-ch5-6.pdf` too), and
`results/manual-template-v2.jsonl`; record citations with `"doc": "calc1"`,
`"calc2"` or `"bg"`, and `"kind": "printed"` when the page is the printed
number.

## Corpus (v1)

`corpus.json` lists it, with a hash per file:

- **OpenStax Calculus Volume 1** (873 pages, 41 MB). Downloaded into `.corpus/`
  by `fetch_corpus.py`, not committed. Gold pages are PDF pages; in the body of
  the book the printed page is the PDF page minus 8.
- **Производна**, the Bulgarian Wikipedia article on the derivative (4 pages,
  CC BY-SA 4.0, oldid 12884312). Committed in `corpus/`, because Wikipedia
  renders the PDF from the latest revision and cannot pin one.

## Questions (v1)

`questions.json` holds 40 questions with gold answers and gold pages:

| category | n | what it tests |
|---|---|---|
| exact | 7 | a theorem, definition or worked-example value looked up by name |
| paraphrase | 5 | the same, asked without the book's words |
| cross_language | 7 | Bulgarian questions about the English book |
| synthesis | 5 | answers that need two or more sections, some across chapters |
| figure | 6 | a figure, table or numbered equation; F2 can only be answered from the figure image |
| bg_source | 3 | the Bulgarian article, one asked in English |
| long | 1 | a study guide for all of Chapter 5 |
| unanswerable | 6 | things the documents do not say; the right answer says so |

`verify.py` checks every evidence snippet against its gold page with PyMuPDF,
and that every term an unanswerable is about occurs nowhere in its document.
Run it after editing the set.

## Running (v1)

```sh
python3 -m venv .venv && .venv/bin/pip install anthropic pymupdf
.venv/bin/python scripts/projects-eval/fetch_corpus.py
.venv/bin/python scripts/projects-eval/verify.py

# once: a project holding exactly the corpus, on the account used for the run
.venv/bin/python scripts/projects-eval/setup_project.py --credentials qa-account.txt

.venv/bin/python scripts/projects-eval/run_dancho.py --project <id> --credentials qa-account.txt \
    --out scripts/projects-eval/results/<date>-dancho.jsonl
.venv/bin/python scripts/projects-eval/run_claude.py --out scripts/projects-eval/results/<date>-claude.jsonl
.venv/bin/python scripts/projects-eval/score.py scripts/projects-eval/results/<date>-*.jsonl \
    --report scripts/projects-eval/results/<date>-RESULTS.md
```

`yatr run eval-projects-verify` runs the first two steps. The account comes
from `DANCHO_EVAL_USER` and `DANCHO_EVAL_PASSWORD`, or a file holding
`username password`; it is never printed. Every question is one message of the
account's daily allowance (50 by default), so a full run needs 40 left. Both
runners skip questions already in their output file, so an interrupted run
resumes.

## Scoring

- **Correctness**: Claude Opus 5.5 compares each answer with the gold answer
  under the fixed rubric in `score.py`: correct (1), partial (0.5) or incorrect
  (0). It also records whether the answer refused and whether it is in the
  language of the question. Verdicts are cached next to the answers.
- **Citation hit**: at least one cited page of the right document is a gold
  page. **Precision**: the share of cited pages within one page of a gold page.
  Dancho's citations are the `#page=N` links in its answer, which are PDF
  pages; page numbers written only in its prose are not counted. Claude is
  asked to cite as `[file p. N]` with PDF page numbers.
- **Refusal**: unanswerables score correct only when the answer says the
  documents do not contain it.
- **Latency**: wall-clock seconds from sending the question to the end of the
  reply, and to its first text.
- **Long answer**: words, and how many of the seven section numbers it names.

## How the Claude baseline differs from Claude Projects

It is the same model family with the whole corpus in context, not the Claude
Projects product. The book exceeds the API's 600-page and 32 MB PDF limits, so
it goes in as text extracted by PyMuPDF with a marker per PDF page: Claude sees
no figures from the book (which costs it F2), and gets exact page numbers for
free, which flatters its citation scores. The 4-page article goes in as the PDF.
Claude Projects decides for itself how much of a large project to read, and
cites without page numbers. Effort is the API default (medium).

## ChatGPT and Grok Projects, by hand

These need the owner's accounts. Do each service in one sitting, on the plan
and model you would normally use, and note both.

1. Create a new project named "Projects benchmark". Leave its instructions
   empty. Upload `.corpus/CalculusVolume1-OP.pdf` and
   `corpus/proizvodna-bg-wikipedia.pdf`, and wait until both are processed.
2. Turn web search off for the project if the service allows it, and note
   whether it did.
3. For each question in `questions.json`, in order: start a **new chat** inside
   the project, paste the `question` text exactly, send it, and start a
   stopwatch. Stop it when the answer finishes streaming.
4. Copy the whole answer as text (the copy button, so formulas and links
   survive) into the answer file, with the seconds.
5. Record every page the answer cites, as `{"doc": "calc1" | "bg", "page": N,
   "kind": "pdf" | "printed"}`. Use `printed` when the page is the number
   printed on the book's page and `pdf` when it is the PDF page or a link to
   it. A citation to a file with no page is recorded with `"page": null`. If
   the answer cites nothing, leave the list empty.
6. Do not retry, regenerate or follow up. If a chat fails, record the error
   text in `error` and leave `answer` empty.

Start from `results/manual-template.jsonl`, save it as
`results/<date>-chatgpt.jsonl` or `results/<date>-grok.jsonl`, set `system`
to `chatgpt` or `grok` on every line, and fill in `answer`, `cited`,
`seconds`, `model` and `notes`. Then score all sets together:

```sh
.venv/bin/python scripts/projects-eval/score.py scripts/projects-eval/results/<date>-{dancho,claude,chatgpt,grok}.jsonl \
    --report scripts/projects-eval/results/<date>-RESULTS.md
```

## Cost

Claude baseline: the corpus is about 606,000 tokens; the first question writes
it to the one-hour cache (about $5) and the rest read it (about $0.12 each),
so a full run is roughly $10. Judging is about 2,000 tokens in and 1,000 out
per answer at high effort, under $1.50 per answer set.
