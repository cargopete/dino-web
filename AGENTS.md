# AGENTS.md

Notes for coding agents working in this repository.

## Lessons

Notes from finished jobs, one line each, oldest first. Agents add one line at the end of a job and never repeat an existing line. At most 15 lines: when full, merge or replace the oldest. Format: `- YYYY-MM-DD: what went wrong, what was corrected, or what was faster.`

- 2026-12-02: scripts/bg-eval/check.py hung for 40 minutes on a thinking model at default effort (72 s a reply); run new proofreaders with NO_THINKING=1 and a small limit first.
- 2026-12-20: Ultra provider defaults live in models::ultra_settings; test both absent and blank settings and an explicit standard-model override.
- 2027-01-01: Product feedback shares the ratings table; preserve message_id uniqueness and legacy insert defaults when extending its schema.
- 2027-01-02: a 12-topic save stopped at the 8-round tool cap, not the research deadline; count a rehearsal trace's calls against Limits before blaming a timer.
