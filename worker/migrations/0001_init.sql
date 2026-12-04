-- AliExpress Takip: ilk şema

CREATE TABLE IF NOT EXISTS links (
    id              INTEGER PRIMARY KEY AUTOINCREMENT,
    product_id      TEXT    NOT NULL UNIQUE,
    url             TEXT    NOT NULL,
    label           TEXT,
    tag             TEXT,
    rules           TEXT    NOT NULL DEFAULT '{}',
    active          INTEGER NOT NULL DEFAULT 1,
    -- son durumun özeti (liste ekranı için)
    title           TEXT,
    image           TEXT,
    status          TEXT,
    currency        TEXT,
    min_price       REAL,
    max_price       REAL,
    total_stock     INTEGER,
    sku_count       INTEGER,
    ships_to        INTEGER,
    ship_fee        REAL,
    ship_min_days   INTEGER,
    ship_max_days   INTEGER,
    -- zamanlama
    next_check_at   INTEGER NOT NULL DEFAULT 0,
    last_checked_at INTEGER,
    last_change_at  INTEGER,
    last_error      TEXT,
    error_count     INTEGER NOT NULL DEFAULT 0,
    created_at      INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_links_due ON links(active, next_check_at);

CREATE TABLE IF NOT EXISTS snapshots (
    link_id    INTEGER PRIMARY KEY,
    data       TEXT    NOT NULL,
    updated_at INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS changes (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    link_id    INTEGER NOT NULL,
    category   TEXT    NOT NULL,
    kind       TEXT    NOT NULL,
    message    TEXT    NOT NULL,
    important  INTEGER NOT NULL DEFAULT 0,
    created_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_changes_link ON changes(link_id, created_at);
CREATE INDEX IF NOT EXISTS idx_changes_time ON changes(created_at);

CREATE TABLE IF NOT EXISTS price_points (
    link_id   INTEGER NOT NULL,
    ts        INTEGER NOT NULL,
    min_price REAL,
    max_price REAL,
    stock     INTEGER,
    PRIMARY KEY (link_id, ts)
);

CREATE TABLE IF NOT EXISTS settings (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
);

-- Sessiz saatlerde bekletilen Telegram mesajları
CREATE TABLE IF NOT EXISTS outbox (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    text       TEXT    NOT NULL,
    created_at INTEGER NOT NULL
);
