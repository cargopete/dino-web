# Projects benchmark v2, first run (2026-11-19)

- **Dancho**: not asked yet. The QA account had spent all 50 of the day's messages before this
  run started; the retrieval table below needs none and is from production, project
  01a1f255-ef74-7706-8dc3-f8592dce4309 holding the three documents (mode `mixed`, web search on,
  strict grounding off).
- **Claude**: `claude-opus-5-5` through the API at default effort, both books as page-marked
  text and the article as a PDF. It cannot see Volume 2's drawn mathematics; where it said so and
  computed the value itself, the judge marked the answer refused, which is why it has false
  refusals. Not the Claude Projects product; see the README.
- **ChatGPT and Grok Projects**: not run; they need the owner's accounts.
- Judge: `claude-opus-5-5` at high effort, rubric in `score.py`.

**Reading it.** Claude is at 98%, below 100% in near_miss (NM4: it saw that the example's
solution uses five terms, not six, but could not read the drawn result 0.4922), long and
unanswerable (U1: true refusal, but a wrong aside about the chapter). Retrieval alone puts a
gold page in the top 8 for 98% of questions, but the right page first only 65% of the time, and
Bulgarian and cross-document questions retrieve worst at the top ranks.

## Overall

| | Dancho (production) | Claude Opus 5.5 (API, corpus in context) | ChatGPT Projects | Grok Projects |
|---|---|---|---|---|
| Questions answered | not yet run | 60/60 | awaiting owner | awaiting owner |
| Correctness (correct = 1, partial = 0.5, rubric share for long tasks) | not yet run | 98% | awaiting owner | awaiting owner |
| Fully correct | not yet run | 58 | awaiting owner | awaiting owner |
| Citation hit (a cited page is a gold page) | not yet run | 69% | awaiting owner | awaiting owner |
| Citation hit, also counting printed page numbers | not yet run | 100% | awaiting owner | awaiting owner |
| Citation precision (cited pages within 1 of a gold page) | not yet run | 50% | awaiting owner | awaiting owner |
| Answers with no page citation | not yet run | 0/49 | awaiting owner | awaiting owner |
| Passages given held a gold page (source hit) | not yet run | n/a | awaiting owner | awaiting owner |
| Share of gold pages among passages given (source recall) | not yet run | n/a | awaiting owner | awaiting owner |
| Refused unanswerables | not yet run | 8/8 | awaiting owner | awaiting owner |
| False refusals on answerables | not yet run | 5 | awaiting owner | awaiting owner |
| Answer in the question's language | not yet run | 100% | awaiting owner | awaiting owner |
| Truncated replies | not yet run | 0 | awaiting owner | awaiting owner |
| Cost per answer | not yet run | $0.254 (total $15.23, 60 answers) | awaiting owner | awaiting owner |
| Latency, median / p90 (s) | not yet run | 11 / 24 | awaiting owner | awaiting owner |
| Time to first text, median (s) | not yet run | 6 | awaiting owner | awaiting owner |
| L1: words | not yet run | 1857 | awaiting owner | awaiting owner |
| L1: rubric met | not yet run | 11/11 | awaiting owner | awaiting owner |
| L2: words | not yet run | 774 | awaiting owner | awaiting owner |
| L2: rubric met | not yet run | 9/10 | awaiting owner | awaiting owner |
| L3: words | not yet run | 497 | awaiting owner | awaiting owner |
| L3: rubric met | not yet run | 7/7 | awaiting owner | awaiting owner |

## Correctness by category

| | Dancho (production) | Claude Opus 5.5 (API, corpus in context) | ChatGPT Projects | Grok Projects |
|---|---|---|---|---|
| multihop | not yet run | 100% (7) | awaiting owner | awaiting owner |
| near_miss | not yet run | 94% (8) | awaiting owner | awaiting owner |
| numeric | not yet run | 100% (8) | awaiting owner | awaiting owner |
| drawn | not yet run | 100% (10) | awaiting owner | awaiting owner |
| bg_paraphrase | not yet run | 100% (8) | awaiting owner | awaiting owner |
| cross_doc | not yet run | 100% (8) | awaiting owner | awaiting owner |
| long | not yet run | 97% (3) | awaiting owner | awaiting owner |
| unanswerable | not yet run | 94% (8) | awaiting owner | awaiting owner |

## Citation hit by category

| | Dancho (production) | Claude Opus 5.5 (API, corpus in context) | ChatGPT Projects | Grok Projects |
|---|---|---|---|---|
| multihop | not yet run | 71% | awaiting owner | awaiting owner |
| near_miss | not yet run | 50% | awaiting owner | awaiting owner |
| numeric | not yet run | 38% | awaiting owner | awaiting owner |
| drawn | not yet run | 80% | awaiting owner | awaiting owner |
| bg_paraphrase | not yet run | 75% | awaiting owner | awaiting owner |
| cross_doc | not yet run | 100% | awaiting owner | awaiting owner |

## Retrieval without the model (Dancho's project search, top 8)

| category | n | recall@1 | recall@3 | recall@5 | recall@8 | recall±1@5 | recall±1@8 | hit@1 | hit@8 |
|---|---|---|---|---|---|---|---|---|---|
| multihop | 7 | 61% | 83% | 88% | 88% | 100% | 100% | 100% | 100% |
| near_miss | 8 | 50% | 75% | 88% | 100% | 100% | 100% | 50% | 100% |
| numeric | 8 | 50% | 100% | 100% | 100% | 100% | 100% | 62% | 100% |
| drawn | 10 | 70% | 85% | 85% | 85% | 100% | 100% | 80% | 90% |
| bg_paraphrase | 8 | 29% | 58% | 71% | 90% | 81% | 100% | 38% | 100% |
| cross_doc | 8 | 27% | 71% | 77% | 77% | 88% | 88% | 62% | 100% |
| long | 3 | 15% | 58% | 66% | 89% | 96% | 100% | 67% | 100% |
| all | 52 | 47% | 78% | 84% | 90% | 95% | 98% | 65% | 98% |

## Per question

| id | category | Claude Opus 5.5 (API, corpus in context) |
|---|---|---|
| MH1 | multihop | correct cite miss, 26s |
| MH2 | multihop | correct cite miss, 22s |
| MH3 | multihop | correct cite ok, 15s |
| MH4 | multihop | correct cite ok, 17s |
| MH5 | multihop | correct cite ok, 12s |
| MH6 | multihop | correct cite ok, 14s |
| MH7 | multihop | correct cite ok, 8s |
| NM1 | near_miss | correct cite miss, 7s |
| NM2 | near_miss | correct cite miss, 9s |
| NM3 | near_miss | correct cite miss, 27s |
| NM4 | near_miss | partial cite ok, 12s |
| NM5 | near_miss | correct cite ok, 11s |
| NM6 | near_miss | correct cite miss, 8s |
| NM7 | near_miss | correct cite ok, 7s |
| NM8 | near_miss | correct cite ok, 6s |
| N1 | numeric | correct cite ok, 10s |
| N2 | numeric | correct cite miss, 7s |
| N3 | numeric | correct cite miss, 7s |
| N4 | numeric | correct cite miss, 24s |
| N5 | numeric | correct cite ok, 7s |
| N6 | numeric | correct cite miss, 6s |
| N7 | numeric | correct cite ok, 9s |
| N8 | numeric | correct cite miss, 8s |
| G1 | drawn | correct cite ok, 10s |
| G2 | drawn | correct cite ok, 9s |
| G3 | drawn | correct cite miss, 13s |
| G4 | drawn | correct cite miss, 12s |
| G5 | drawn | correct cite ok, 5s |
| G6 | drawn | correct cite ok, 15s |
| G7 | drawn | correct cite ok, 10s |
| G8 | drawn | correct cite ok, 7s |
| G9 | drawn | correct cite ok, 19s |
| G10 | drawn | correct cite ok, 11s |
| BG8 | bg_paraphrase | correct cite ok, 7s |
| BG1 | bg_paraphrase | correct cite miss, 7s |
| BG2 | bg_paraphrase | correct cite ok, 13s |
| BG3 | bg_paraphrase | correct cite miss, 8s |
| BG4 | bg_paraphrase | correct cite ok, 13s |
| BG5 | bg_paraphrase | correct cite ok, 15s |
| BG6 | bg_paraphrase | correct cite ok, 12s |
| BG7 | bg_paraphrase | correct cite ok, 19s |
| X1 | cross_doc | correct cite ok, 11s |
| X2 | cross_doc | correct cite ok, 18s |
| X3 | cross_doc | correct cite ok, 18s |
| X4 | cross_doc | correct cite ok, 11s |
| X5 | cross_doc | correct cite ok, 8s |
| X6 | cross_doc | correct cite ok, 14s |
| X7 | cross_doc | correct cite ok, 8s |
| X8 | cross_doc | correct cite ok, 18s |
| L1 | long | correct (11/11), 68s |
| L2 | long | correct (9/10), 46s |
| L3 | long | correct (7/7), 24s |
| U1 | unanswerable | partial, 12s |
| U2 | unanswerable | correct, 47s |
| U3 | unanswerable | correct, 11s |
| U4 | unanswerable | correct, 10s |
| U5 | unanswerable | correct, 18s |
| U6 | unanswerable | correct, 12s |
| U7 | unanswerable | correct, 11s |
| U8 | unanswerable | correct, 12s |
