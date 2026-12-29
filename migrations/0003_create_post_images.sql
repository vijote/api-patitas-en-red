-- Migration: create post_images table (R2 metadata)

CREATE TABLE IF NOT EXISTS post_images (
    id           TEXT    PRIMARY KEY,
    post_id      INTEGER NOT NULL,
    r2_key       TEXT    NOT NULL UNIQUE,
    content_type TEXT    NOT NULL,
    size_bytes   INTEGER NOT NULL,
    created_at   INTEGER NOT NULL DEFAULT (CAST(strftime('%s','now') AS INTEGER) * 1000),
    FOREIGN KEY (post_id) REFERENCES posts(id) ON DELETE CASCADE
);

CREATE INDEX IF NOT EXISTS idx_post_images_post_created
    ON post_images (post_id, created_at DESC);
