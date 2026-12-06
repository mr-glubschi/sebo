-- Schema of SEBO 2.0. Fresh install, nothing taken over from 1.x.

-- Usernames: only lowercase letters, digits and . _ -, 3 to 32 characters.
-- No uppercase and no Unicode, so names cannot be confused when inviting.
CREATE TABLE users (
    id             INTEGER PRIMARY KEY AUTOINCREMENT,
    username       TEXT    NOT NULL UNIQUE
        CHECK (length(username) BETWEEN 3 AND 32
               AND username NOT GLOB '*[^a-z0-9._-]*'),
    -- argon2 in PHC format
    password_hash  TEXT    NOT NULL,
    totp_secret    TEXT    NOT NULL,
    -- 0 = setup pending (the first login with a valid code confirms it)
    totp_confirmed INTEGER NOT NULL DEFAULT 0,
    -- Last used TOTP step (every code only once)
    totp_last_step INTEGER,
    created_at     INTEGER NOT NULL
) STRICT;

-- Signed-in sessions. Only the SHA-256 hash of the token is stored.
CREATE TABLE sessions (
    token_hash   TEXT    PRIMARY KEY,
    user_id      INTEGER NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    created_at   INTEGER NOT NULL,
    last_seen_at INTEGER NOT NULL
) STRICT;

CREATE INDEX sessions_user ON sessions (user_id);

-- Recovery codes (SHA-256 hash). A used code is deleted.
CREATE TABLE recovery_codes (
    code_hash TEXT    PRIMARY KEY,
    user_id   INTEGER NOT NULL REFERENCES users (id) ON DELETE CASCADE
) STRICT;

CREATE INDEX recovery_codes_user ON recovery_codes (user_id);

-- Groups have no owner. They exist as long as they have members.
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

-- Open invitations. Declined ones are deleted; the inviter sees none of them.
CREATE TABLE group_invites (
    group_id   INTEGER NOT NULL REFERENCES groups (id) ON DELETE CASCADE,
    user_id    INTEGER NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    invited_by INTEGER REFERENCES users (id) ON DELETE SET NULL,
    created_at INTEGER NOT NULL,
    PRIMARY KEY (group_id, user_id)
) STRICT;

CREATE INDEX group_invites_user ON group_invites (user_id);

-- Folders, nested to any depth. parent_id NULL = top level of the space.
-- Ownership: exactly one user (user_id) or one group (group_id).
CREATE TABLE folders (
    id         INTEGER PRIMARY KEY,
    parent_id  INTEGER REFERENCES folders (id) ON DELETE CASCADE,
    user_id    INTEGER REFERENCES users (id) ON DELETE CASCADE,
    group_id   INTEGER REFERENCES groups (id) ON DELETE CASCADE,
    name       TEXT    NOT NULL,
    -- Icon from the fixed selection in the frontend. NULL = default.
    icon       TEXT,
    -- Color from the fixed palette in the frontend. NULL = accent color.
    color      TEXT,
    -- Order within the level; equal values by name.
    position   INTEGER NOT NULL DEFAULT 0,
    created_at INTEGER NOT NULL,
    CHECK ((user_id IS NULL) <> (group_id IS NULL))
) STRICT;

CREATE INDEX folders_parent ON folders (parent_id);
CREATE INDEX folders_user ON folders (user_id);
CREATE INDEX folders_group ON folders (group_id);

-- Bookmarks. folder_id NULL = "Unsorted" of the space.
-- title_auto = 1: the title may be replaced by the fetched page title.
-- has_image / has_icon: file at /data/images/<id>-og.jpg or <id>-icon.png.
CREATE TABLE bookmarks (
    -- AUTOINCREMENT: IDs of deleted bookmarks are never reused
    -- (image files are named after the ID).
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
    -- Aborted fetch attempts since the last result.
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

-- Favorites per user, also for bookmarks in groups.
CREATE TABLE favorites (
    user_id     INTEGER NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    bookmark_id INTEGER NOT NULL REFERENCES bookmarks (id) ON DELETE CASCADE,
    PRIMARY KEY (user_id, bookmark_id)
) STRICT;

CREATE INDEX favorites_bookmark ON favorites (bookmark_id);
