-- Migration: create posts table (avisos)

CREATE TABLE IF NOT EXISTS posts (
    id              INTEGER PRIMARY KEY AUTOINCREMENT,
    kind            TEXT    NOT NULL CHECK (kind IN ('need', 'offer', 'stray')),
    category        TEXT    NOT NULL CHECK (category IN (
                        'rescate', 'movil', 'transito', 'galpon', 'alimentos',
                        'materiales', 'veterinaria', 'voluntarios', 'perdidos', 'otra'
                    )),
    title           TEXT    NOT NULL,
    details         TEXT    NOT NULL DEFAULT '',
    name            TEXT    NOT NULL,
    zone            TEXT    NOT NULL CHECK (zone IN (
                        'Resistencia', 'Fontana', 'Barranqueras', 'Corrientes capital', 'Otra zona'
                    )),
    lat             REAL    NOT NULL,
    lng             REAL    NOT NULL,
    contact_phone   TEXT    NOT NULL DEFAULT '',
    urgent          INTEGER NOT NULL DEFAULT 0 CHECK (urgent IN (0, 1)),

    -- Propiedad sin cuentas: se devuelve el token en texto plano SOLO al crear;
    -- en DB se guarda únicamente el hash.
    owner_token_hash TEXT   NOT NULL,

    -- Epoch milliseconds (consistente con el front: createdAt en ms)
    created_at      INTEGER NOT NULL DEFAULT (CAST(strftime('%s','now') AS INTEGER) * 1000),
    removed_at      INTEGER, -- NULL = vigente (visible)
    removal_reason  TEXT    CHECK (removal_reason IN ('resolved', 'deleted_by_owner', 'moderation')),
    purged_at       INTEGER, -- marca de purga definitiva (opcional)

    CONSTRAINT posts_title_len    CHECK (length(title) BETWEEN 1 AND 80),
    CONSTRAINT posts_details_len  CHECK (length(details) <= 600),
    CONSTRAINT posts_name_len     CHECK (length(name) BETWEEN 1 AND 40),
    CONSTRAINT posts_contact_len  CHECK (length(contact_phone) <= 30),
    CONSTRAINT posts_lat_range    CHECK (lat BETWEEN -90 AND 90),
    CONSTRAINT posts_lng_range    CHECK (lng BETWEEN -180 AND 180),
    CONSTRAINT posts_removed_consistent CHECK (
        (removed_at IS NULL AND removal_reason IS NULL)
        OR (removed_at IS NOT NULL AND removal_reason IS NOT NULL)
    )
);

-- Feed principal: GET /api/posts (solo vigentes), ordenado urgente + reciente.
CREATE INDEX IF NOT EXISTS posts_feed_idx
    ON posts (urgent DESC, created_at DESC, id DESC)
    WHERE removed_at IS NULL;

-- Job de purga (24 h): seleccionar bajas viejas no purgadas.
CREATE INDEX IF NOT EXISTS posts_purge_idx
    ON posts (removed_at)
    WHERE removed_at IS NOT NULL AND purged_at IS NULL;

-- Verificación de dueño por token.
CREATE INDEX IF NOT EXISTS posts_owner_token_idx ON posts (owner_token_hash);
