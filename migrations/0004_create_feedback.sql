-- Migration: create feedback table

CREATE TABLE IF NOT EXISTS feedback (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    description TEXT    NOT NULL,
    created_at  INTEGER NOT NULL DEFAULT (CAST(strftime('%s','now') AS INTEGER) * 1000),
    CONSTRAINT feedback_description_len CHECK (length(description) BETWEEN 1 AND 2000)
);

CREATE INDEX IF NOT EXISTS idx_feedback_created
    ON feedback (created_at DESC, id DESC);
