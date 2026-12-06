-- Schema von SEBO 2.0. Neuinstallation, keine Übernahme aus 1.x.

-- Benutzernamen: nur Kleinbuchstaben, Ziffern und . _ -, 3 bis 32 Zeichen.
-- Keine Grossbuchstaben und kein Unicode, damit sich Namen bei Einladungen
-- nicht verwechseln lassen.
CREATE TABLE users (
    id             INTEGER PRIMARY KEY AUTOINCREMENT,
    username       TEXT    NOT NULL UNIQUE
        CHECK (length(username) BETWEEN 3 AND 32
               AND username NOT GLOB '*[^a-z0-9._-]*'),
    -- argon2 im PHC-Format
    password_hash  TEXT    NOT NULL,
    totp_secret    TEXT    NOT NULL,
    -- 0 = Einrichtung offen (der erste Login mit gültigem Code bestätigt sie)
    totp_confirmed INTEGER NOT NULL DEFAULT 0,
    -- Zuletzt verwendeter TOTP-Schritt (jeder Code nur einmal)
    totp_last_step INTEGER,
    created_at     INTEGER NOT NULL
) STRICT;

-- Angemeldete Sitzungen. Gespeichert wird nur der SHA-256-Hash des Tokens.
CREATE TABLE sessions (
    token_hash   TEXT    PRIMARY KEY,
    user_id      INTEGER NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    created_at   INTEGER NOT NULL,
    last_seen_at INTEGER NOT NULL
) STRICT;

CREATE INDEX sessions_user ON sessions (user_id);

-- Wiederherstellungscodes (SHA-256-Hash). Ein benutzter Code wird gelöscht.
CREATE TABLE recovery_codes (
    code_hash TEXT    PRIMARY KEY,
    user_id   INTEGER NOT NULL REFERENCES users (id) ON DELETE CASCADE
) STRICT;

CREATE INDEX recovery_codes_user ON recovery_codes (user_id);

-- Gruppen haben keinen Besitzer. Sie bestehen, solange sie Mitglieder haben.
CREATE TABLE groups (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    name       TEXT    NOT NULL,
    created_at INTEGER NOT NULL
) STRICT;

CREATE TABLE group_members (
    group_id  INTEGER NOT NULL REFERENCES groups (id) ON DELETE CASCADE,
    user_id   INTEGER NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    joined_at INTEGER NOT NULL,
    PRIMARY KEY (group_id, user_id)
) STRICT;

CREATE INDEX group_members_user ON group_members (user_id);

-- Offene Einladungen. Abgelehnte werden gelöscht; der Einladende sieht keine davon.
CREATE TABLE group_invites (
    group_id   INTEGER NOT NULL REFERENCES groups (id) ON DELETE CASCADE,
    user_id    INTEGER NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    invited_by INTEGER REFERENCES users (id) ON DELETE SET NULL,
    created_at INTEGER NOT NULL,
    PRIMARY KEY (group_id, user_id)
) STRICT;

CREATE INDEX group_invites_user ON group_invites (user_id);

-- Ordner, beliebig tief verschachtelt. parent_id NULL = oberste Ebene des Bereichs.
-- Besitz: genau ein Benutzer (user_id) oder eine Gruppe (group_id).
CREATE TABLE folders (
    id         INTEGER PRIMARY KEY,
    parent_id  INTEGER REFERENCES folders (id) ON DELETE CASCADE,
    user_id    INTEGER REFERENCES users (id) ON DELETE CASCADE,
    group_id   INTEGER REFERENCES groups (id) ON DELETE CASCADE,
    name       TEXT    NOT NULL,
    -- Symbol aus der festen Auswahl im Frontend. NULL = Standard.
    icon       TEXT,
    -- Farbe aus der festen Palette im Frontend. NULL = Akzentfarbe.
    color      TEXT,
    -- Reihenfolge innerhalb der Ebene; gleiche Werte nach Namen.
    position   INTEGER NOT NULL DEFAULT 0,
    created_at INTEGER NOT NULL,
    CHECK ((user_id IS NULL) <> (group_id IS NULL))
) STRICT;

CREATE INDEX folders_parent ON folders (parent_id);
CREATE INDEX folders_user ON folders (user_id);
CREATE INDEX folders_group ON folders (group_id);

-- Bookmarks. folder_id NULL = „Unsortiert“ des Bereichs.
-- title_auto = 1: Titel darf durch den abgerufenen Seitentitel ersetzt werden.
-- has_image / has_icon: Datei liegt unter /data/images/<id>-og.jpg bzw. <id>-icon.png.
CREATE TABLE bookmarks (
    -- AUTOINCREMENT: IDs gelöschter Bookmarks werden nie wiederverwendet
    -- (Bilddateien sind nach der ID benannt).
    id             INTEGER PRIMARY KEY AUTOINCREMENT,
    folder_id      INTEGER REFERENCES folders (id) ON DELETE CASCADE,
    user_id        INTEGER REFERENCES users (id) ON DELETE CASCADE,
    group_id       INTEGER REFERENCES groups (id) ON DELETE CASCADE,
    url            TEXT    NOT NULL,
    title          TEXT    NOT NULL,
    title_auto     INTEGER NOT NULL DEFAULT 1,
    has_image      INTEGER NOT NULL DEFAULT 0,
    has_icon       INTEGER NOT NULL DEFAULT 0,
    meta_status    TEXT    NOT NULL DEFAULT 'pending'
        CHECK (meta_status IN ('pending', 'done', 'failed', 'skipped')),
    -- Abgebrochene Abrufversuche seit dem letzten Ergebnis.
    fetch_attempts INTEGER NOT NULL DEFAULT 0,
    created_at     INTEGER NOT NULL,
    updated_at     INTEGER NOT NULL,
    CHECK ((user_id IS NULL) <> (group_id IS NULL))
) STRICT;

CREATE INDEX bookmarks_folder ON bookmarks (folder_id);
CREATE INDEX bookmarks_user ON bookmarks (user_id);
CREATE INDEX bookmarks_group ON bookmarks (group_id);
CREATE INDEX bookmarks_url ON bookmarks (url);
CREATE INDEX bookmarks_pending ON bookmarks (id) WHERE meta_status = 'pending';

-- Favoriten pro Benutzer, auch für Bookmarks in Gruppen.
CREATE TABLE favorites (
    user_id     INTEGER NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    bookmark_id INTEGER NOT NULL REFERENCES bookmarks (id) ON DELETE CASCADE,
    PRIMARY KEY (user_id, bookmark_id)
) STRICT;

CREATE INDEX favorites_bookmark ON favorites (bookmark_id);
