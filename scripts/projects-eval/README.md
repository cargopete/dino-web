# Projects benchmark

Measures how well a project answers questions about its files: correctness
against gold answers, whether the cited pages hold the support, whether it
says so when the files do not, latency, and the length of a long answer. The
same questions go to Dancho in production and, as a baseline, to Claude through
the Anthropic API. ChatGPT and Grok Projects have no API for projects, so they
are run by hand with the protocol below.

## Corpus

`corpus.json` lists it, with a hash per file:

- **OpenStax Calculus Volume 1** (873 pages, 41 MB). Downloaded into `.corpus/`
  by `fetch_corpus.py`, not committed. Gold pages are PDF pages; in the body of
  the book the printed page is the PDF page minus 8.
- **Производна**, the Bulgarian Wikipedia article on the derivative (4 pages,
  CC BY-SA 4.0, oldid 12884312). Committed in `corpus/`, because Wikipedia
  renders the PDF from the latest revision and cannot pin one.

## Questions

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

## Running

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
