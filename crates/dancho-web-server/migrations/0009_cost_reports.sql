-- One row per day the daily cost report covered, claimed before it is posted,
-- so a restart does not post the same day twice.
CREATE TABLE cost_reports (
    day TEXT PRIMARY KEY,
    sent_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
);
