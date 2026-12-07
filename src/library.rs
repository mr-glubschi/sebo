//! Folders and bookmarks: data model, input validation, database access.
//!
//! Every folder and every bookmark belongs to exactly one space: a user
//! (`user_id`) or a group (`group_id`). All public functions receive the
//! acting user and check via `folder_space` or `bookmark_space` whether
//! they have access. Foreign entries count as "not found" so nobody learns
//! whether they exist.

use std::path::{Path, PathBuf};

use rusqlite::{Connection, OptionalExtension, Row, named_params, params};
use serde::Serialize;
use url::Url;

use crate::{
    db::now_secs,
    groups::{self, GroupInfo, Invite},
    meta::clean_title,
};

pub const MAX_URL_LENGTH: usize = 2048;
pub const MAX_FOLDER_NAME_CHARS: usize = 200;

#[derive(Debug, Clone, Serialize, PartialEq)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct Folder {
    #[cfg_attr(test, ts(type = "number"))]
    pub id: i64,
    #[cfg_attr(test, ts(type = "number | null"))]
    pub parent_id: Option<i64>,
    /// Group the folder belongs to; `None` = own folder.
    #[cfg_attr(test, ts(type = "number | null"))]
    pub group_id: Option<i64>,
    pub name: String,
    /// Icon from the fixed selection in the frontend, `None` = default folder.
    pub icon: Option<String>,
    /// Color of the icon from the fixed palette in the frontend, `None` = accent color.
    pub color: Option<String>,
    /// Order within the level; for equal values by name.
    #[cfg_attr(test, ts(type = "number"))]
    pub position: i64,
    #[cfg_attr(test, ts(type = "number"))]
    pub created_at: i64,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq)]
#[serde(rename_all = "lowercase")]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub enum MetaStatus {
    Pending,
    Done,
    Failed,
    Skipped,
}

impl MetaStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Done => "done",
            Self::Failed => "failed",
            Self::Skipped => "skipped",
        }
    }

    fn parse(value: &str) -> Self {
        match value {
            "done" => Self::Done,
            "failed" => Self::Failed,
            "skipped" => Self::Skipped,
            _ => Self::Pending,
        }
    }
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct Bookmark {
    #[cfg_attr(test, ts(type = "number"))]
    pub id: i64,
    #[cfg_attr(test, ts(type = "number | null"))]
    pub folder_id: Option<i64>,
    /// Group the bookmark belongs to; `None` = own bookmark.
    #[cfg_attr(test, ts(type = "number | null"))]
    pub group_id: Option<i64>,
    pub url: String,
    pub title: String,
    /// Address of the preview image (on our own server), if any.
    pub image: Option<String>,
    /// Address of the favicon (on our own server), if any.
    pub icon: Option<String>,
    pub meta_status: MetaStatus,
    /// Favorite of the signed-in user (everyone has their own favorites).
    pub favorite: bool,
    #[cfg_attr(test, ts(type = "number"))]
    pub created_at: i64,
    #[cfg_attr(test, ts(type = "number"))]
    pub updated_at: i64,
}

/// Everything the browser needs for display and search.
#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct Library {
    pub folders: Vec<Folder>,
    pub bookmarks: Vec<Bookmark>,
    /// Groups the user is a member of.
    pub groups: Vec<GroupInfo>,
    /// Open invitations to the user.
    pub invites: Vec<Invite>,
}

#[derive(Debug, PartialEq)]
pub enum LibraryError {
    NotFound,
    Invalid(String),
    Db(String),
}

impl std::fmt::Display for LibraryError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotFound => write!(f, "not found"),
            Self::Invalid(message) | Self::Db(message) => write!(f, "{message}"),
        }
    }
}

impl From<rusqlite::Error> for LibraryError {
    fn from(error: rusqlite::Error) -> Self {
        Self::Db(error.to_string())
    }
}

pub type Result<T> = std::result::Result<T, LibraryError>;

pub(crate) fn invalid(message: &str) -> LibraryError {
    LibraryError::Invalid(message.into())
}

// ---------------------------------------------------------------------------
// Spaces and access

/// Who owns a folder or bookmark.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Space {
    User(i64),
    Group(i64),
}

impl Space {
    fn from_columns(user_id: Option<i64>, group_id: Option<i64>) -> Option<Self> {
        match (user_id, group_id) {
            (Some(user), None) => Some(Self::User(user)),
            (None, Some(group)) => Some(Self::Group(group)),
            _ => None,
        }
    }

    /// Values for the columns `user_id` and `group_id`.
    fn columns(self) -> (Option<i64>, Option<i64>) {
        match self {
            Self::User(user) => (Some(user), None),
            Self::Group(group) => (None, Some(group)),
        }
    }

    fn group_id(self) -> Option<i64> {
        self.columns().1
    }
}

/// May `user` access the space?
fn can_access(conn: &Connection, user: i64, space: Space) -> Result<bool> {
    match space {
        Space::User(owner) => Ok(owner == user),
        Space::Group(group) => Ok(groups::is_member(conn, user, group)?),
    }
}

/// Space of a folder if `user` has access; otherwise `NotFound`.
pub fn folder_space(conn: &Connection, user: i64, id: i64) -> Result<Space> {
    owned_space(conn, user, "folders", id)
}

/// Space of a bookmark if `user` has access; otherwise `NotFound`.
pub fn bookmark_space(conn: &Connection, user: i64, id: i64) -> Result<Space> {
    owned_space(conn, user, "bookmarks", id)
}

fn owned_space(conn: &Connection, user: i64, table: &str, id: i64) -> Result<Space> {
    let columns: Option<(Option<i64>, Option<i64>)> = conn
        .query_row(
            &format!("SELECT user_id, group_id FROM {table} WHERE id = ?1"),
            params![id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    let space = columns
        .and_then(|(user_id, group_id)| Space::from_columns(user_id, group_id))
        .ok_or(LibraryError::NotFound)?;
    if can_access(conn, user, space)? {
        Ok(space)
    } else {
        Err(LibraryError::NotFound)
    }
}

/// Where something goes: into a folder (which determines the space) or,
/// without a folder, to the top level or "Unsorted" of the group (`group_id`)
/// or of the own space (both `None`).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Place {
    pub folder_id: Option<i64>,
    pub group_id: Option<i64>,
}

impl Place {
    #[cfg(test)]
    pub fn folder(folder_id: Option<i64>) -> Self {
        Self {
            folder_id,
            group_id: None,
        }
    }
}

/// Checks the target and returns space and folder.
fn resolve(conn: &Connection, user: i64, place: Place) -> Result<(Space, Option<i64>)> {
    if let Some(folder) = place.folder_id {
        let space = folder_space(conn, user, folder).map_err(|error| match error {
            LibraryError::NotFound => invalid("The folder does not exist"),
            other => other,
        })?;
        if place.group_id.is_some() && place.group_id != space.group_id() {
            return Err(invalid("The folder does not belong to this group"));
        }
        return Ok((space, Some(folder)));
    }
    match place.group_id {
        Some(group) if groups::is_member(conn, user, group)? => Ok((Space::Group(group), None)),
        Some(_) => Err(invalid("The group does not exist")),
        None => Ok((Space::User(user), None)),
    }
}

/// Removes favorites on bookmarks the user no longer has access to
/// (after moving between spaces or leaving a group).
pub(crate) fn prune_favorites(conn: &Connection) -> rusqlite::Result<usize> {
    conn.execute(
        "DELETE FROM favorites WHERE NOT EXISTS (
             SELECT 1 FROM bookmarks b
             WHERE b.id = favorites.bookmark_id
               AND (b.user_id = favorites.user_id
                    OR b.group_id IN (SELECT group_id FROM group_members m
                                      WHERE m.user_id = favorites.user_id)))",
        [],
    )
}

// ---------------------------------------------------------------------------
// Input validation

/// Validates and normalizes a URL. Without a scheme `https://` is added.
pub fn parse_url(input: &str) -> Result<Url> {
    let input = input.trim();
    if input.is_empty() {
        return Err(invalid("Please enter a URL"));
    }
    if input.len() > MAX_URL_LENGTH {
        return Err(invalid("The URL is too long"));
    }
    let url = match Url::parse(input) {
        Ok(url) => url,
        Err(url::ParseError::RelativeUrlWithoutBase) => Url::parse(&format!("https://{input}"))
            .map_err(|_| invalid("That is not a valid URL"))?,
        Err(_) => return Err(invalid("That is not a valid URL")),
    };
    if !matches!(url.scheme(), "http" | "https") {
        return Err(invalid("Only http and https addresses are allowed"));
    }
    if url.host_str().is_none_or(str::is_empty) {
        return Err(invalid("The URL needs a host"));
    }
    if url.as_str().len() > MAX_URL_LENGTH {
        return Err(invalid("The URL is too long"));
    }
    Ok(url)
}

/// Cleans up a name (folder, group): collapses whitespace, removes control
/// characters, limits the length. `None` = empty.
pub fn clean_name(input: &str) -> Option<String> {
    let name: String = input
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_FOLDER_NAME_CHARS)
        .collect();
    (!name.is_empty()).then_some(name)
}

pub fn clean_folder_name(input: &str) -> Result<String> {
    clean_name(input).ok_or_else(|| invalid("Please enter a folder name"))
}

pub const MAX_ICON_CHARS: usize = 40;

/// Name of a folder icon or color: only `a-z`, `0-9` and `-`. Which names
/// exist is only known to the frontend; unknown ones are shown as the default.
pub fn clean_icon(input: &str) -> Result<&str> {
    let valid = !input.is_empty()
        && input.len() <= MAX_ICON_CHARS
        && input
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    if valid {
        Ok(input)
    } else {
        Err(invalid("Invalid folder icon or color"))
    }
}

/// Placeholder title while the page has not been fetched: the host.
pub fn fallback_title(url: &Url) -> String {
    let host = url.host_str().unwrap_or_default();
    host.strip_prefix("www.").unwrap_or(host).to_string()
}

// ---------------------------------------------------------------------------
// Images

pub fn image_path(images_dir: &Path, id: i64) -> PathBuf {
    images_dir.join(format!("{id}-og.jpg"))
}

pub fn icon_path(images_dir: &Path, id: i64) -> PathBuf {
    images_dir.join(format!("{id}-icon.png"))
}

/// Deletes the image files of the given bookmarks (errors are ignored).
pub fn remove_image_files(images_dir: &Path, ids: &[i64]) {
    for id in ids {
        let _ = std::fs::remove_file(image_path(images_dir, *id));
        let _ = std::fs::remove_file(icon_path(images_dir, *id));
    }
}

/// Deletes image files without a bookmark and leftover temporary files
/// (`*.new`). Only files matching `<id>-…`; everything else is left alone.
/// Returns the number of deleted files.
pub fn remove_orphan_images(conn: &Connection, images_dir: &Path) -> std::io::Result<usize> {
    let mut existing = std::collections::HashSet::new();
    let mut statement = conn
        .prepare("SELECT id FROM bookmarks")
        .map_err(std::io::Error::other)?;
    let ids = statement
        .query_map([], |row| row.get::<_, i64>(0))
        .map_err(std::io::Error::other)?;
    for id in ids {
        existing.insert(id.map_err(std::io::Error::other)?);
    }
    let mut removed = 0;
    for entry in std::fs::read_dir(images_dir)? {
        let entry = entry?;
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        let Some((id, rest)) = name.split_once('-') else {
            continue;
        };
        let Ok(id) = id.parse::<i64>() else { continue };
        let known = ["og.jpg", "icon.png", "og.new", "icon.new"];
        if !known.contains(&rest) {
            continue;
        }
        if (!existing.contains(&id) || rest.ends_with(".new"))
            && std::fs::remove_file(entry.path()).is_ok()
        {
            removed += 1;
        }
    }
    Ok(removed)
}

// ---------------------------------------------------------------------------
// Lesen

/// Columns of a bookmark; `:user` = signed-in user (for the favorite).
const BOOKMARK_COLUMNS: &str = "b.id, b.folder_id, b.url, b.title, b.has_image, b.has_icon, \
     b.meta_status, b.created_at, b.updated_at, \
     EXISTS (SELECT 1 FROM favorites f WHERE f.bookmark_id = b.id AND f.user_id = :user), \
     b.group_id";

const FOLDER_COLUMNS: &str = "id, parent_id, name, created_at, icon, color, position, group_id";

/// Condition "belongs to the user or one of their groups".
const ACCESSIBLE: &str = "(user_id = :user OR group_id IN \
     (SELECT group_id FROM group_members WHERE user_id = :user))";

fn bookmark_from_row(row: &Row) -> rusqlite::Result<Bookmark> {
    let id: i64 = row.get(0)?;
    let updated_at: i64 = row.get(8)?;
    let has_image: bool = row.get(4)?;
    let has_icon: bool = row.get(5)?;
    let status: String = row.get(6)?;
    Ok(Bookmark {
        id,
        folder_id: row.get(1)?,
        group_id: row.get(10)?,
        url: row.get(2)?,
        title: row.get(3)?,
        // ?v= makes the browser load new images even though it may cache
        // images forever.
        image: has_image.then(|| format!("/api/images/{id}-og.jpg?v={updated_at}")),
        icon: has_icon.then(|| format!("/api/images/{id}-icon.png?v={updated_at}")),
        meta_status: MetaStatus::parse(&status),
        favorite: row.get(9)?,
        created_at: row.get(7)?,
        updated_at,
    })
}

fn folder_from_row(row: &Row) -> rusqlite::Result<Folder> {
    Ok(Folder {
        id: row.get(0)?,
        parent_id: row.get(1)?,
        name: row.get(2)?,
        created_at: row.get(3)?,
        icon: row.get(4)?,
        color: row.get(5)?,
        position: row.get(6)?,
        group_id: row.get(7)?,
    })
}

/// Everything the user has access to: own data and that of their groups.
pub fn load(conn: &Connection, user: i64) -> Result<Library> {
    let folders = conn
        .prepare(&format!(
            "SELECT {FOLDER_COLUMNS} FROM folders WHERE {ACCESSIBLE}
             ORDER BY position, name COLLATE NOCASE, id"
        ))?
        .query_map(named_params! { ":user": user }, folder_from_row)?
        .collect::<rusqlite::Result<_>>()?;
    let bookmarks = conn
        .prepare(&format!(
            "SELECT {BOOKMARK_COLUMNS} FROM bookmarks b WHERE {ACCESSIBLE}
             ORDER BY b.created_at DESC, b.id DESC"
        ))?
        .query_map(named_params! { ":user": user }, bookmark_from_row)?
        .collect::<rusqlite::Result<_>>()?;
    Ok(Library {
        folders,
        bookmarks,
        groups: groups::list(conn, user)?,
        invites: groups::invites(conn, user)?,
    })
}

pub fn get_bookmark(conn: &Connection, user: i64, id: i64) -> Result<Bookmark> {
    bookmark_space(conn, user, id)?;
    conn.query_row(
        &format!("SELECT {BOOKMARK_COLUMNS} FROM bookmarks b WHERE b.id = :id"),
        named_params! { ":user": user, ":id": id },
        bookmark_from_row,
    )
    .optional()?
    .ok_or(LibraryError::NotFound)
}

pub fn get_folder(conn: &Connection, user: i64, id: i64) -> Result<Folder> {
    folder_space(conn, user, id)?;
    conn.query_row(
        &format!("SELECT {FOLDER_COLUMNS} FROM folders WHERE id = ?1"),
        params![id],
        folder_from_row,
    )
    .optional()?
    .ok_or(LibraryError::NotFound)
}

/// IDs of the folder and all its subfolders.
fn subtree(conn: &Connection, id: i64) -> Result<Vec<i64>> {
    Ok(conn
        .prepare(
            "WITH RECURSIVE tree(id) AS (
                 SELECT ?1
                 UNION ALL
                 SELECT folders.id FROM folders JOIN tree ON folders.parent_id = tree.id
             )
             SELECT id FROM tree",
        )?
        .query_map(params![id], |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?)
}

/// Maximum number of folder levels, as for the import. Also limits the
/// recursion when merging and keeps the export complete.
pub const MAX_FOLDER_LEVELS: usize = crate::netscape::MAX_DEPTH;

/// Levels below the folder (0 = no subfolders).
fn height(conn: &Connection, id: i64) -> Result<usize> {
    let height: i64 = conn.query_row(
        "WITH RECURSIVE down(id, n) AS (
             SELECT ?1, 0
             UNION ALL
             SELECT folders.id, down.n + 1 FROM folders JOIN down ON folders.parent_id = down.id
             WHERE down.n < 1000
         )
         SELECT MAX(n) FROM down",
        params![id],
        |row| row.get(0),
    )?;
    Ok(usize::try_from(height).unwrap_or(0))
}

/// Does a folder with `below` levels underneath fit into `parent_id`?
fn check_levels(conn: &Connection, parent_id: Option<i64>, below: usize) -> Result<()> {
    let level = match parent_id {
        Some(parent) => depth(conn, parent)? + 1,
        None => 0,
    };
    if level + below >= MAX_FOLDER_LEVELS {
        return Err(invalid(&format!(
            "Folders can be nested at most {MAX_FOLDER_LEVELS} levels deep"
        )));
    }
    Ok(())
}

/// Position at the end of a level (parent folder in the space, `None` = top level).
fn end_position(conn: &Connection, space: Space, parent_id: Option<i64>) -> Result<i64> {
    let (user_id, group_id) = space.columns();
    Ok(conn.query_row(
        "SELECT COALESCE(MAX(position), 0) + 1 FROM folders
         WHERE parent_id IS ?1 AND user_id IS ?2 AND group_id IS ?3",
        params![parent_id, user_id, group_id],
        |row| row.get(0),
    )?)
}

// ---------------------------------------------------------------------------
// Changing folders

/// Creates a folder. `place.folder_id` = parent folder.
pub fn create_folder(conn: &Connection, user: i64, name: &str, place: Place) -> Result<Folder> {
    let name = clean_folder_name(name)?;
    let (space, parent_id) = resolve(conn, user, place)?;
    check_levels(conn, parent_id, 0)?;
    let (user_id, group_id) = space.columns();
    let position = end_position(conn, space, parent_id)?;
    conn.execute(
        "INSERT INTO folders (parent_id, name, created_at, position, user_id, group_id)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![parent_id, name, now_secs(), position, user_id, group_id],
    )?;
    get_folder(conn, user, conn.last_insert_rowid())
}

/// Changes to a folder; `None` = unchanged, `Some(None)` = reset.
#[derive(Debug, Default)]
pub struct FolderUpdate<'a> {
    pub name: Option<&'a str>,
    /// New location (parent folder or top level of a space).
    pub parent: Option<Place>,
    pub icon: Option<Option<&'a str>>,
    pub color: Option<Option<&'a str>>,
}

pub fn update_folder(
    conn: &Connection,
    user: i64,
    id: i64,
    change: FolderUpdate,
) -> Result<Folder> {
    get_folder(conn, user, id)?;
    if let Some(icon) = change.icon {
        let icon = icon.map(clean_icon).transpose()?;
        conn.execute(
            "UPDATE folders SET icon = ?2 WHERE id = ?1",
            params![id, icon],
        )?;
    }
    if let Some(color) = change.color {
        let color = color.map(clean_icon).transpose()?;
        conn.execute(
            "UPDATE folders SET color = ?2 WHERE id = ?1",
            params![id, color],
        )?;
    }
    if let Some(name) = change.name {
        let name = clean_folder_name(name)?;
        conn.execute(
            "UPDATE folders SET name = ?2 WHERE id = ?1",
            params![id, name],
        )?;
    }
    if let Some(place) = change.parent {
        move_folder(conn, user, id, place, false)?;
    }
    get_folder(conn, user, id)
}

/// Appends a folder to the end of another level, also in another space:
/// then the whole subtree with all bookmarks moves there.
/// If it is already there, nothing happens (unless `force`).
fn move_folder(conn: &Connection, user: i64, id: i64, place: Place, force: bool) -> Result<()> {
    let current = get_folder(conn, user, id)?;
    let current_space = folder_space(conn, user, id)?;
    let (space, parent_id) = resolve(conn, user, place)?;
    if !force && space == current_space && parent_id == current.parent_id {
        return Ok(());
    }
    if let Some(parent) = parent_id
        && subtree(conn, id)?.contains(&parent)
    {
        return Err(invalid(
            "A folder cannot be moved into itself or one of its subfolders",
        ));
    }
    check_levels(conn, parent_id, height(conn, id)?)?;
    let position = end_position(conn, space, parent_id)?;
    conn.execute(
        "UPDATE folders SET parent_id = ?1, position = ?2 WHERE id = ?3",
        params![parent_id, position, id],
    )?;
    if space != current_space {
        let (user_id, group_id) = space.columns();
        for folder in subtree(conn, id)? {
            conn.execute(
                "UPDATE folders SET user_id = ?2, group_id = ?3 WHERE id = ?1",
                params![folder, user_id, group_id],
            )?;
            conn.execute(
                "UPDATE bookmarks SET user_id = ?2, group_id = ?3 WHERE folder_id = ?1",
                params![folder, user_id, group_id],
            )?;
        }
        prune_favorites(conn)?;
    }
    Ok(())
}

/// Maximum number of folders per level when sorting (as many as the import allows in total).
pub const MAX_ORDER_IDS: usize = 10_000;

/// Sets the order of a level. Folders from other levels (also from other
/// spaces) are moved here (dragging onto a position). Folders of the level
/// missing from `ids` (stale view) follow afterwards in their previous
/// order.
pub fn order_folders(conn: &mut Connection, user: i64, place: Place, ids: &[i64]) -> Result<()> {
    if ids.is_empty() || ids.len() > MAX_ORDER_IDS {
        return Err(invalid("Invalid folder list"));
    }
    let unique: std::collections::HashSet<i64> = ids.iter().copied().collect();
    if unique.len() != ids.len() {
        return Err(invalid("A folder appears twice"));
    }
    let tx = conn.transaction()?;
    let (space, parent_id) = resolve(&tx, user, place)?;
    for &id in ids {
        move_folder(&tx, user, id, place, false)?;
    }
    // First push all to the back, then the listed ones to the front: missing
    // ones end up behind and keep their order.
    let (user_id, group_id) = space.columns();
    tx.execute(
        "UPDATE folders SET position = position + ?2
         WHERE parent_id IS ?1 AND user_id IS ?3 AND group_id IS ?4",
        params![parent_id, ids.len() as i64, user_id, group_id],
    )?;
    let mut set = tx.prepare("UPDATE folders SET position = ?2 WHERE id = ?1")?;
    for (index, id) in ids.iter().enumerate() {
        set.execute(params![id, index as i64])?;
    }
    drop(set);
    tx.commit()?;
    Ok(())
}

/// What happens to the content of a deleted folder.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum DeleteContents {
    /// Delete subfolders and bookmarks too.
    Delete,
    /// Move subfolders and bookmarks into the parent folder.
    MoveUp,
}

/// Deletes a folder. Returns the IDs of deleted bookmarks so their
/// images can be removed.
pub fn delete_folder(
    conn: &mut Connection,
    user: i64,
    id: i64,
    contents: DeleteContents,
) -> Result<Vec<i64>> {
    let tx = conn.transaction()?;
    let deleted = delete_folder_in(&tx, user, id, contents)?;
    tx.commit()?;
    Ok(deleted)
}

/// Maximum number of IDs per bulk request (as many bookmarks as the import allows).
pub const MAX_BULK_IDS: usize = 50_000;

fn check_bulk(ids: &[i64]) -> Result<()> {
    if ids.is_empty() {
        return Err(invalid("Nothing selected"));
    }
    if ids.len() > MAX_BULK_IDS {
        return Err(invalid("Too many entries at once"));
    }
    Ok(())
}

/// Number of parent folders.
fn depth(conn: &Connection, id: i64) -> Result<usize> {
    let depth: i64 = conn.query_row(
        "WITH RECURSIVE up(id, n) AS (
             SELECT parent_id, 0 FROM folders WHERE id = ?1
             UNION ALL
             SELECT folders.parent_id, up.n + 1 FROM folders JOIN up ON folders.id = up.id
         )
         SELECT COALESCE(MAX(n), 0) FROM up",
        params![id],
        |row| row.get(0),
    )?;
    Ok(usize::try_from(depth).unwrap_or(0))
}

/// Accessible folders from `ids`, without duplicates, deepest first.
fn deepest_first(conn: &Connection, user: i64, ids: &[i64]) -> Result<Vec<i64>> {
    let mut found = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for &id in ids {
        if seen.insert(id) && folder_space(conn, user, id).is_ok() {
            found.push((depth(conn, id)?, id));
        }
    }
    found.sort_by(|a, b| b.cmp(a));
    Ok(found.into_iter().map(|(_, id)| id).collect())
}

/// Deletes several folders in one transaction. Deepest first, so with
/// "move up" the content ends up above the topmost deleted folder.
/// Returns the IDs of deleted bookmarks.
pub fn delete_folders(
    conn: &mut Connection,
    user: i64,
    ids: &[i64],
    contents: DeleteContents,
) -> Result<Vec<i64>> {
    check_bulk(ids)?;
    let tx = conn.transaction()?;
    let mut deleted = Vec::new();
    for id in deepest_first(&tx, user, ids)? {
        match delete_folder_in(&tx, user, id, contents) {
            Ok(ids) => deleted.extend(ids),
            // Already deleted together with another one.
            Err(LibraryError::NotFound) => {}
            Err(error) => return Err(error),
        }
    }
    tx.commit()?;
    Ok(deleted)
}

/// Merges folders into `target`: bookmarks and subfolders move into it,
/// subfolders with the same name are merged as well (as in the import).
/// The sources are deleted afterwards. Only within one space.
pub fn merge_folders(
    conn: &mut Connection,
    user: i64,
    target: i64,
    sources: &[i64],
) -> Result<Folder> {
    check_bulk(sources)?;
    let tx = conn.transaction()?;
    let target_space = folder_space(&tx, user, target)?;
    if sources.contains(&target) {
        return Err(invalid("The target folder cannot also be a source"));
    }
    let sources = deepest_first(&tx, user, sources)?;
    for &source in &sources {
        if folder_space(&tx, user, source)? != target_space {
            return Err(invalid("Folders from different spaces cannot be merged"));
        }
        if subtree(&tx, source)?.contains(&target) {
            return Err(invalid(
                "A folder cannot be merged into one of its subfolders",
            ));
        }
        // The subfolders of the source end up one level below the target.
        if let Some(below) = height(&tx, source)?.checked_sub(1) {
            check_levels(&tx, Some(target), below)?;
        }
    }
    for source in sources {
        // Deeper sources first: a source inside another source still exists
        // when its turn comes.
        if folder_space(&tx, user, source).is_ok() {
            merge_into(&tx, source, target)?;
        }
    }
    let folder = get_folder(&tx, user, target)?;
    tx.commit()?;
    Ok(folder)
}

fn merge_into(tx: &Connection, source: i64, target: i64) -> Result<()> {
    tx.execute(
        "UPDATE bookmarks SET folder_id = ?2 WHERE folder_id = ?1",
        params![source, target],
    )?;
    let children: Vec<(i64, String)> = tx
        .prepare("SELECT id, name FROM folders WHERE parent_id = ?1")?
        .query_map(params![source], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    for (child, name) in children {
        let same: Option<i64> = tx
            .query_row(
                "SELECT id FROM folders WHERE parent_id = ?1 AND name = ?2 ORDER BY id LIMIT 1",
                params![target, name],
                |row| row.get(0),
            )
            .optional()?;
        match same {
            Some(same) => merge_into(tx, child, same)?,
            None => {
                tx.execute(
                    "UPDATE folders SET parent_id = ?2 WHERE id = ?1",
                    params![child, target],
                )?;
            }
        }
    }
    tx.execute("DELETE FROM folders WHERE id = ?1", params![source])?;
    Ok(())
}

fn delete_folder_in(
    tx: &Connection,
    user: i64,
    id: i64,
    contents: DeleteContents,
) -> Result<Vec<i64>> {
    let folder = get_folder(tx, user, id)?;
    let deleted = match contents {
        DeleteContents::MoveUp => {
            tx.execute(
                "UPDATE folders SET parent_id = ?2 WHERE parent_id = ?1",
                params![id, folder.parent_id],
            )?;
            tx.execute(
                "UPDATE bookmarks SET folder_id = ?2 WHERE folder_id = ?1",
                params![id, folder.parent_id],
            )?;
            Vec::new()
        }
        DeleteContents::Delete => {
            let folders = subtree(tx, id)?;
            let mut ids = Vec::new();
            for folder_id in &folders {
                let mut stmt = tx.prepare("SELECT id FROM bookmarks WHERE folder_id = ?1")?;
                let found: Vec<i64> = stmt
                    .query_map(params![folder_id], |row| row.get(0))?
                    .collect::<rusqlite::Result<_>>()?;
                ids.extend(found);
            }
            ids
        }
    };
    // ON DELETE CASCADE removes subfolders and their bookmarks.
    tx.execute("DELETE FROM folders WHERE id = ?1", params![id])?;
    Ok(deleted)
}

// ---------------------------------------------------------------------------
// Changing bookmarks

pub fn create_bookmark(
    conn: &Connection,
    user: i64,
    url: &str,
    title: Option<&str>,
    place: Place,
) -> Result<Bookmark> {
    let url = parse_url(url)?;
    let (space, folder_id) = resolve(conn, user, place)?;
    let title = title.and_then(clean_title);
    let title_auto = title.is_none();
    let title = title.unwrap_or_else(|| fallback_title(&url));
    let now = now_secs();
    let (user_id, group_id) = space.columns();
    conn.execute(
        "INSERT INTO bookmarks (folder_id, url, title, title_auto, created_at, updated_at, user_id, group_id)
         VALUES (?1, ?2, ?3, ?4, ?5, ?5, ?6, ?7)",
        params![folder_id, url.as_str(), title, title_auto, now, user_id, group_id],
    )?;
    get_bookmark(conn, user, conn.last_insert_rowid())
}

#[derive(Default)]
pub struct BookmarkUpdate<'a> {
    pub url: Option<&'a str>,
    /// Empty title = take it from the page automatically again.
    pub title: Option<&'a str>,
    /// New location (folder or "Unsorted" of a space).
    pub place: Option<Place>,
    pub favorite: Option<bool>,
}

pub struct UpdateOutcome {
    pub bookmark: Bookmark,
    /// The page has to be fetched again.
    pub refetch: bool,
    /// The URL has changed; old images no longer belong to it.
    pub url_changed: bool,
}

/// Moves a bookmark (also into another space).
fn place_bookmark(conn: &Connection, id: i64, space: Space, folder_id: Option<i64>) -> Result<()> {
    let (user_id, group_id) = space.columns();
    conn.execute(
        "UPDATE bookmarks SET folder_id = ?2, user_id = ?3, group_id = ?4 WHERE id = ?1",
        params![id, folder_id, user_id, group_id],
    )?;
    Ok(())
}

fn set_favorite(conn: &Connection, user: i64, id: i64, favorite: bool) -> Result<()> {
    if favorite {
        conn.execute(
            "INSERT OR IGNORE INTO favorites (user_id, bookmark_id) VALUES (?1, ?2)",
            params![user, id],
        )?;
    } else {
        conn.execute(
            "DELETE FROM favorites WHERE user_id = ?1 AND bookmark_id = ?2",
            params![user, id],
        )?;
    }
    Ok(())
}

/// Changes a bookmark.
pub fn update_bookmark(
    conn: &Connection,
    user: i64,
    id: i64,
    update: BookmarkUpdate,
) -> Result<UpdateOutcome> {
    let current = get_bookmark(conn, user, id)?;
    let current_space = bookmark_space(conn, user, id)?;
    let mut refetch = false;
    let mut url_changed = false;

    if let Some(url) = update.url {
        let url = parse_url(url)?;
        if url.as_str() != current.url {
            conn.execute(
                "UPDATE bookmarks SET url = ?2, meta_status = 'pending', fetch_attempts = 0,
                     has_image = 0, has_icon = 0
                 WHERE id = ?1",
                params![id, url.as_str()],
            )?;
            refetch = true;
            url_changed = true;
        }
    }
    if let Some(title) = update.title {
        match clean_title(title) {
            Some(title) => conn.execute(
                "UPDATE bookmarks SET title = ?2, title_auto = 0 WHERE id = ?1",
                params![id, title],
            )?,
            None => {
                // Use the host name as the title right away; the fetch replaces it
                // if the page can be fetched (for internal addresses it stays).
                let url: String =
                    conn.query_row("SELECT url FROM bookmarks WHERE id = ?1", [id], |row| {
                        row.get(0)
                    })?;
                let fallback = Url::parse(&url)
                    .map(|url| fallback_title(&url))
                    .unwrap_or(url);
                refetch = true;
                conn.execute(
                    "UPDATE bookmarks SET title = ?2, title_auto = 1, meta_status = 'pending',
                         fetch_attempts = 0
                     WHERE id = ?1",
                    params![id, fallback],
                )?
            }
        };
    }
    if let Some(place) = update.place {
        let (space, folder_id) = resolve(conn, user, place)?;
        place_bookmark(conn, id, space, folder_id)?;
        if space != current_space {
            prune_favorites(conn)?;
        }
    }
    if let Some(favorite) = update.favorite {
        set_favorite(conn, user, id, favorite)?;
    }
    // Only the favorite flag changed: `updated_at` stays, otherwise the
    // browser would reload the images (address with `?v=updated_at`).
    if update.url.is_some() || update.title.is_some() || update.place.is_some() {
        conn.execute(
            "UPDATE bookmarks SET updated_at = ?2 WHERE id = ?1",
            params![id, now_secs()],
        )?;
    }
    Ok(UpdateOutcome {
        bookmark: get_bookmark(conn, user, id)?,
        refetch,
        url_changed,
    })
}

pub fn delete_bookmark(conn: &Connection, user: i64, id: i64) -> Result<()> {
    bookmark_space(conn, user, id)?;
    match conn.execute("DELETE FROM bookmarks WHERE id = ?1", params![id])? {
        0 => Err(LibraryError::NotFound),
        _ => Ok(()),
    }
}

/// What happens to several selected bookmarks.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum BulkAction {
    Move(Place),
    Delete,
    Favorite(bool),
}

/// Changes several bookmarks in one transaction. Unknown and foreign IDs
/// are skipped. Returns the number of changed ones and the IDs of the
/// deleted ones.
pub fn bulk_bookmarks(
    conn: &mut Connection,
    user: i64,
    ids: &[i64],
    action: BulkAction,
) -> Result<(usize, Vec<i64>)> {
    check_bulk(ids)?;
    let tx = conn.transaction()?;
    let target = match action {
        BulkAction::Move(place) => Some(resolve(&tx, user, place)?),
        _ => None,
    };
    let mut changed = 0;
    let mut deleted = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for &id in ids {
        if !seen.insert(id) || bookmark_space(&tx, user, id).is_err() {
            continue;
        }
        // updated_at stays when moving and marking: otherwise all images reload.
        match (action, target) {
            (BulkAction::Move(_), Some((space, folder_id))) => {
                place_bookmark(&tx, id, space, folder_id)?;
            }
            (BulkAction::Favorite(favorite), _) => set_favorite(&tx, user, id, favorite)?,
            (BulkAction::Delete, _) => {
                tx.execute("DELETE FROM bookmarks WHERE id = ?1", params![id])?;
                deleted.push(id);
            }
            _ => continue,
        }
        changed += 1;
    }
    if matches!(action, BulkAction::Move(_)) {
        prune_favorites(&tx)?;
    }
    tx.commit()?;
    Ok((changed, deleted))
}

pub fn mark_for_refresh(conn: &Connection, user: i64, id: i64) -> Result<Bookmark> {
    bookmark_space(conn, user, id)?;
    conn.execute(
        "UPDATE bookmarks SET meta_status = 'pending', fetch_attempts = 0 WHERE id = ?1",
        params![id],
    )?;
    get_bookmark(conn, user, id)
}

pub fn remove_image(conn: &Connection, user: i64, id: i64) -> Result<Bookmark> {
    bookmark_space(conn, user, id)?;
    conn.execute(
        "UPDATE bookmarks SET has_image = 0, updated_at = ?2 WHERE id = ?1",
        params![id, now_secs()],
    )?;
    get_bookmark(conn, user, id)
}

// ---------------------------------------------------------------------------
// For the background fetch (not tied to a user)

/// After this many aborted attempts a bookmark counts as failed.
pub const MAX_FETCH_ATTEMPTS: i64 = 3;

/// Newest first: a large refresh or import must not hold up bookmarks that
/// were just saved.
pub fn pending_ids(conn: &Connection, limit: usize) -> rusqlite::Result<Vec<i64>> {
    conn.prepare(
        "SELECT id FROM bookmarks WHERE meta_status = 'pending' AND fetch_attempts < ?2
         ORDER BY id DESC LIMIT ?1",
    )?
    .query_map(params![limit as i64, MAX_FETCH_ATTEMPTS], |row| row.get(0))?
    .collect()
}

/// Queues bookmarks of all users for a new fetch (command `refresh-images`):
/// all of them, or only those without a preview image or icon. Bookmarks
/// already waiting keep their attempt count. Internal addresses (`skipped`)
/// only with `all`: without it nothing would change for them. Returns how many were queued.
pub fn queue_refresh(conn: &Connection, all: bool) -> rusqlite::Result<usize> {
    conn.execute(
        "UPDATE bookmarks SET meta_status = 'pending', fetch_attempts = 0
         WHERE meta_status <> 'pending'
           AND (?1 OR (meta_status <> 'skipped' AND (has_image = 0 OR has_icon = 0)))",
        params![all],
    )
}

/// Bookmarks whose fetch was aborted several times (e.g. a crash while
/// processing an image) are not retried endlessly.
pub fn fail_exhausted(conn: &Connection) -> rusqlite::Result<usize> {
    conn.execute(
        "UPDATE bookmarks SET meta_status = 'failed'
         WHERE meta_status = 'pending' AND fetch_attempts >= ?1",
        params![MAX_FETCH_ATTEMPTS],
    )
}

/// Counts a fetch attempt and returns the URL if the bookmark should still
/// be fetched.
pub fn begin_fetch(conn: &Connection, id: i64) -> rusqlite::Result<Option<String>> {
    conn.query_row(
        "UPDATE bookmarks SET fetch_attempts = fetch_attempts + 1
         WHERE id = ?1 AND meta_status = 'pending'
         RETURNING url",
        params![id],
        |row| row.get(0),
    )
    .optional()
}

/// Whether a preview image or favicon is stored for a bookmark `user` has
/// access to.
pub fn has_file(conn: &Connection, user: i64, id: i64, icon: bool) -> Result<bool> {
    if bookmark_space(conn, user, id).is_err() {
        return Ok(false);
    }
    let column = if icon { "has_icon" } else { "has_image" };
    Ok(conn
        .query_row(
            &format!("SELECT {column} FROM bookmarks WHERE id = ?1"),
            params![id],
            |row| row.get::<_, bool>(0),
        )
        .optional()?
        .unwrap_or(false))
}

/// What the fetch returned.
pub struct FetchResult {
    pub status: MetaStatus,
    pub title: Option<String>,
    pub has_image: bool,
    pub has_icon: bool,
}

impl FetchResult {
    pub fn failed() -> Self {
        Self {
            status: MetaStatus::Failed,
            title: None,
            has_image: false,
            has_icon: false,
        }
    }
}

/// Stores the result, but only if the URL has not changed in the meantime.
/// An image that was not found again is kept.
pub fn store_fetch_result(
    conn: &Connection,
    id: i64,
    url: &str,
    result: &FetchResult,
) -> rusqlite::Result<bool> {
    let changed = conn.execute(
        "UPDATE bookmarks SET
             meta_status = ?3,
             title = CASE WHEN title_auto = 1 AND ?4 IS NOT NULL THEN ?4 ELSE title END,
             has_image = CASE WHEN ?5 THEN 1 ELSE has_image END,
             has_icon = CASE WHEN ?6 THEN 1 ELSE has_icon END,
             fetch_attempts = 0,
             updated_at = ?7
         WHERE id = ?1 AND url = ?2",
        params![
            id,
            url,
            result.status.as_str(),
            result.title,
            result.has_image,
            result.has_icon,
            now_secs()
        ],
    )?;
    Ok(changed > 0)
}

/// Ergebnis eines Imports.
#[derive(Debug, Default, Serialize, PartialEq)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct ImportResult {
    /// Newly created folders (existing folders with the same name are reused).
    pub folders: u32,
    pub bookmarks: u32,
    /// Skipped because the address is already stored.
    pub duplicates: u32,
    /// Skipped because the address is invalid (e.g. `javascript:`).
    pub invalid: u32,
    /// Left out because the file has too many entries.
    pub dropped: u32,
}

/// Takes over an imported folder structure into the own space, in one
/// transaction. Duplicate addresses (among the own bookmarks) are skipped,
/// own folders with the same name are merged.
pub fn import(
    conn: &mut Connection,
    user: i64,
    root: &crate::netscape::ImportFolder,
    dropped: usize,
) -> Result<ImportResult> {
    let tx = conn.transaction()?;
    let mut existing: std::collections::HashSet<String> = tx
        .prepare("SELECT url FROM bookmarks WHERE user_id = ?1")?
        .query_map(params![user], |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    let mut result = ImportResult {
        dropped: u32::try_from(dropped).unwrap_or(u32::MAX),
        ..Default::default()
    };
    import_level(
        &tx,
        user,
        root,
        None,
        &mut existing,
        &mut result,
        now_secs(),
    )?;
    tx.commit()?;
    Ok(result)
}

fn import_level(
    tx: &Connection,
    user: i64,
    folder: &crate::netscape::ImportFolder,
    parent: Option<i64>,
    existing: &mut std::collections::HashSet<String>,
    result: &mut ImportResult,
    now: i64,
) -> Result<()> {
    // Only take over sensible timestamps (not in the future).
    let date = |value: Option<i64>| value.filter(|&v| v <= now + 86_400).unwrap_or(now);

    let mut insert = tx.prepare_cached(
        "INSERT INTO bookmarks (folder_id, url, title, title_auto, created_at, updated_at, user_id)
         VALUES (?1, ?2, ?3, ?4, ?5, ?5, ?6)",
    )?;
    for bookmark in &folder.bookmarks {
        let Ok(url) = parse_url(&bookmark.url) else {
            result.invalid += 1;
            continue;
        };
        if !existing.insert(url.as_str().to_string()) {
            result.duplicates += 1;
            continue;
        }
        let title = clean_title(&bookmark.title);
        let title_auto = title.is_none();
        let title = title.unwrap_or_else(|| fallback_title(&url));
        insert.execute(params![
            parent,
            url.as_str(),
            title,
            title_auto,
            date(bookmark.add_date),
            user
        ])?;
        result.bookmarks += 1;
    }
    drop(insert);

    for child in &folder.folders {
        let name = clean_folder_name(&child.name).unwrap_or_else(|_| "Untitled".into());
        let found: Option<i64> = tx
            .query_row(
                "SELECT id FROM folders
                 WHERE parent_id IS ?1 AND name = ?2 AND user_id = ?3 ORDER BY id LIMIT 1",
                params![parent, name, user],
                |row| row.get(0),
            )
            .optional()?;
        let id = match found {
            Some(id) => id,
            None => {
                let position = end_position(tx, Space::User(user), parent)?;
                tx.execute(
                    "INSERT INTO folders (parent_id, name, created_at, position, user_id)
                     VALUES (?1, ?2, ?3, ?4, ?5)",
                    params![parent, name, date(child.add_date), position, user],
                )?;
                result.folders += 1;
                tx.last_insert_rowid()
            }
        };
        import_level(tx, user, child, Some(id), existing, result, now)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{db::open_test, users::tests::add};

    #[test]
    fn orphan_images_are_removed() {
        let conn = open_test();
        let anna = add(&conn, "anna");
        let kept = create_bookmark(&conn, anna, "https://a.example", None, Place::default())
            .unwrap()
            .id;
        let dir = tempfile::tempdir().unwrap();
        let file = |name: &str| dir.path().join(name);
        for name in [
            format!("{kept}-og.jpg"),
            format!("{kept}-icon.png"),
            format!("{kept}-og.new"),
            "999-og.jpg".into(),
            "999-icon.png".into(),
            "notiz.txt".into(),
            "abc-og.jpg".into(),
            "999-anders.bin".into(),
        ] {
            std::fs::write(file(&name), b"x").unwrap();
        }

        assert_eq!(remove_orphan_images(&conn, dir.path()).unwrap(), 3);
        // Images of existing bookmarks stay, foreign files are not touched.
        assert!(file(&format!("{kept}-og.jpg")).exists());
        assert!(file(&format!("{kept}-icon.png")).exists());
        assert!(!file(&format!("{kept}-og.new")).exists());
        assert!(!file("999-og.jpg").exists());
        assert!(!file("999-icon.png").exists());
        assert!(file("notiz.txt").exists());
        assert!(file("abc-og.jpg").exists());
        assert!(file("999-anders.bin").exists());
        assert_eq!(remove_orphan_images(&conn, dir.path()).unwrap(), 0);
    }

    #[test]
    fn validate_urls() {
        assert_eq!(
            parse_url("example.com/a").unwrap().as_str(),
            "https://example.com/a"
        );
        assert_eq!(
            parse_url(" https://Example.com ").unwrap().as_str(),
            "https://example.com/"
        );
        assert_eq!(
            parse_url("http://192.168.1.10:8123").unwrap().as_str(),
            "http://192.168.1.10:8123/"
        );
        assert!(parse_url("javascript:alert(1)").is_err());
        assert!(parse_url("file:///etc/passwd").is_err());
        assert!(parse_url("").is_err());
        assert!(parse_url(&format!("https://example.com/{}", "a".repeat(3000))).is_err());
    }

    #[test]
    fn queue_refresh_for_missing_or_all_images() {
        let conn = open_test();
        let u = add(&conn, "anna");
        let mut ids = Vec::new();
        for (url, has_image, has_icon) in [
            ("https://complete.example/", true, true),
            ("https://no-image.example/", false, true),
            ("https://no-icon.example/", true, false),
        ] {
            let bookmark = create_bookmark(&conn, u, url, None, Place::folder(None)).unwrap();
            let result = FetchResult {
                status: MetaStatus::Done,
                title: None,
                has_image,
                has_icon,
            };
            store_fetch_result(&conn, bookmark.id, &bookmark.url, &result).unwrap();
            ids.push(bookmark.id);
        }
        let waiting = create_bookmark(
            &conn,
            u,
            "https://waiting.example/",
            None,
            Place::folder(None),
        )
        .unwrap();
        begin_fetch(&conn, waiting.id).unwrap();
        let status = |id| get_bookmark(&conn, u, id).unwrap().meta_status;

        assert_eq!(queue_refresh(&conn, false).unwrap(), 2);
        assert_eq!(status(ids[0]), MetaStatus::Done);
        assert_eq!(status(ids[1]), MetaStatus::Pending);
        assert_eq!(status(ids[2]), MetaStatus::Pending);
        // A bookmark already waiting keeps its counted attempt.
        let attempts: i64 = conn
            .query_row(
                "SELECT fetch_attempts FROM bookmarks WHERE id = ?1",
                params![waiting.id],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(attempts, 1);

        // Internal addresses only with --all (nothing changes otherwise).
        conn.execute(
            "UPDATE bookmarks SET meta_status = 'skipped' WHERE id = ?1",
            params![ids[1]],
        )
        .unwrap();
        assert_eq!(queue_refresh(&conn, false).unwrap(), 0);

        assert_eq!(queue_refresh(&conn, true).unwrap(), 2);
        assert_eq!(status(ids[0]), MetaStatus::Pending);
        assert_eq!(pending_ids(&conn, 10).unwrap().len(), 4);
    }

    #[test]
    fn newest_bookmarks_are_fetched_first() {
        // A large refresh must not hold up bookmarks that were just saved.
        let conn = open_test();
        let u = add(&conn, "anna");
        let ids: Vec<i64> = (0..3)
            .map(|i| {
                create_bookmark(
                    &conn,
                    u,
                    &format!("https://{i}.example/"),
                    None,
                    Place::folder(None),
                )
                .unwrap()
                .id
            })
            .collect();
        assert_eq!(pending_ids(&conn, 2).unwrap(), [ids[2], ids[1]]);
    }

    #[test]
    fn create_change_delete_bookmark() {
        let conn = open_test();
        let u = add(&conn, "anna");
        let folder = create_folder(&conn, u, "  Rust  ", Place::folder(None)).unwrap();
        assert_eq!(folder.name, "Rust");

        let bookmark = create_bookmark(
            &conn,
            u,
            "https://www.rust-lang.org/learn",
            None,
            Place::folder(Some(folder.id)),
        )
        .unwrap();
        assert_eq!(bookmark.title, "rust-lang.org");
        assert_eq!(bookmark.meta_status, MetaStatus::Pending);
        assert_eq!(bookmark.folder_id, Some(folder.id));

        // The fetch stores the title because it is still automatic.
        let result = FetchResult {
            status: MetaStatus::Done,
            title: Some("Learn Rust".into()),
            has_image: true,
            has_icon: false,
        };
        assert!(store_fetch_result(&conn, bookmark.id, &bookmark.url, &result).unwrap());
        let stored = get_bookmark(&conn, u, bookmark.id).unwrap();
        assert_eq!(stored.title, "Learn Rust");
        assert!(
            stored
                .image
                .unwrap()
                .starts_with(&format!("/api/images/{}-og.jpg?v=", bookmark.id))
        );
        assert_eq!(stored.icon, None);

        // A custom title is not overwritten by the fetch.
        let update = BookmarkUpdate {
            url: None,
            title: Some("My title"),
            place: Some(Place::folder(None)),
            favorite: None,
        };
        let outcome = update_bookmark(&conn, u, bookmark.id, update).unwrap();
        assert!(!outcome.refetch && !outcome.url_changed);
        let updated = outcome.bookmark;
        assert_eq!(
            (updated.title.as_str(), updated.folder_id),
            ("My title", None)
        );
        store_fetch_result(&conn, bookmark.id, &bookmark.url, &result).unwrap();
        assert_eq!(
            get_bookmark(&conn, u, bookmark.id).unwrap().title,
            "My title"
        );

        // New URL: fetch again; an old fetch for the old URL is discarded.
        let update = BookmarkUpdate {
            url: Some("https://doc.rust-lang.org"),
            ..Default::default()
        };
        let outcome = update_bookmark(&conn, u, bookmark.id, update).unwrap();
        assert!(outcome.refetch && outcome.url_changed);
        assert_eq!(outcome.bookmark.meta_status, MetaStatus::Pending);
        // The image of the old URL no longer belongs to it.
        assert_eq!(outcome.bookmark.image, None);
        assert!(!store_fetch_result(&conn, bookmark.id, &bookmark.url, &result).unwrap());

        // Attempts are counted; after too many the fetch counts as failed.
        for _ in 0..MAX_FETCH_ATTEMPTS {
            assert!(begin_fetch(&conn, bookmark.id).unwrap().is_some());
        }
        assert!(pending_ids(&conn, 10).unwrap().is_empty());
        fail_exhausted(&conn).unwrap();
        assert_eq!(
            get_bookmark(&conn, u, bookmark.id).unwrap().meta_status,
            MetaStatus::Failed
        );
        assert_eq!(begin_fetch(&conn, bookmark.id).unwrap(), None);
        mark_for_refresh(&conn, u, bookmark.id).unwrap();
        assert_eq!(pending_ids(&conn, 10).unwrap(), vec![bookmark.id]);

        delete_bookmark(&conn, u, bookmark.id).unwrap();
        assert_eq!(
            delete_bookmark(&conn, u, bookmark.id),
            Err(LibraryError::NotFound)
        );
    }

    #[test]
    fn move_and_delete_folders() {
        let mut conn = open_test();
        let u = add(&conn, "anna");
        let a = create_folder(&conn, u, "A", Place::folder(None)).unwrap();
        let b = create_folder(&conn, u, "B", Place::folder(Some(a.id))).unwrap();
        let c = create_folder(&conn, u, "C", Place::folder(Some(b.id))).unwrap();
        let in_b = create_bookmark(
            &conn,
            u,
            "https://b.example",
            None,
            Place::folder(Some(b.id)),
        )
        .unwrap();
        let in_c = create_bookmark(
            &conn,
            u,
            "https://c.example",
            None,
            Place::folder(Some(c.id)),
        )
        .unwrap();

        // No cycles.
        assert!(matches!(
            update_folder(
                &conn,
                u,
                a.id,
                FolderUpdate {
                    parent: Some(Place::folder(Some(c.id))),
                    ..Default::default()
                }
            ),
            Err(LibraryError::Invalid(_))
        ));
        assert!(matches!(
            update_folder(
                &conn,
                u,
                a.id,
                FolderUpdate {
                    parent: Some(Place::folder(Some(a.id))),
                    ..Default::default()
                }
            ),
            Err(LibraryError::Invalid(_))
        ));
        assert!(matches!(
            create_folder(&conn, u, "X", Place::folder(Some(999))),
            Err(LibraryError::Invalid(_))
        ));
        assert!(matches!(
            create_folder(&conn, u, "   ", Place::folder(None)),
            Err(LibraryError::Invalid(_))
        ));

        // Delete B, content up: C and the bookmark end up in A.
        assert!(
            delete_folder(&mut conn, u, b.id, DeleteContents::MoveUp)
                .unwrap()
                .is_empty()
        );
        assert_eq!(get_folder(&conn, u, c.id).unwrap().parent_id, Some(a.id));
        assert_eq!(
            get_bookmark(&conn, u, in_b.id).unwrap().folder_id,
            Some(a.id)
        );

        // Delete A with content: everything is gone.
        let mut deleted = delete_folder(&mut conn, u, a.id, DeleteContents::Delete).unwrap();
        deleted.sort();
        assert_eq!(deleted, vec![in_b.id, in_c.id]);
        assert_eq!(get_folder(&conn, u, c.id), Err(LibraryError::NotFound));
        assert_eq!(get_bookmark(&conn, u, in_c.id), Err(LibraryError::NotFound));
        assert!(load(&conn, u).unwrap().bookmarks.is_empty());
    }

    /// Names of the folders of a level in loaded order.
    fn level(conn: &Connection, u: i64, parent: Option<i64>) -> Vec<String> {
        load(conn, u)
            .unwrap()
            .folders
            .into_iter()
            .filter(|f| f.parent_id == parent)
            .map(|f| f.name)
            .collect()
    }

    #[test]
    fn folder_depth_limited() {
        let mut conn = open_test();
        let u = add(&conn, "anna");
        let mut chain = vec![
            create_folder(&conn, u, "0", Place::folder(None))
                .unwrap()
                .id,
        ];
        for level in 1..MAX_FOLDER_LEVELS {
            let parent = *chain.last().unwrap();
            chain.push(
                create_folder(&conn, u, &level.to_string(), Place::folder(Some(parent)))
                    .unwrap()
                    .id,
            );
        }
        let deepest = *chain.last().unwrap();
        assert!(matches!(
            create_folder(&conn, u, "too deep", Place::folder(Some(deepest))),
            Err(LibraryError::Invalid(_))
        ));

        // A folder with a subfolder does not fit below the second-to-last level.
        let top = create_folder(&conn, u, "X", Place::folder(None))
            .unwrap()
            .id;
        create_folder(&conn, u, "Y", Place::folder(Some(top))).unwrap();
        let second_last = chain[MAX_FOLDER_LEVELS - 2];
        let change = FolderUpdate {
            parent: Some(Place::folder(Some(second_last))),
            ..Default::default()
        };
        assert!(matches!(
            update_folder(&conn, u, top, change),
            Err(LibraryError::Invalid(_))
        ));
        assert!(matches!(
            order_folders(&mut conn, u, Place::folder(Some(second_last)), &[top]),
            Err(LibraryError::Invalid(_))
        ));
        assert!(matches!(
            // Y would end up below the deepest level.
            merge_folders(&mut conn, u, deepest, &[top]),
            Err(LibraryError::Invalid(_))
        ));
        // One level higher works.
        let change = FolderUpdate {
            parent: Some(Place::folder(Some(chain[MAX_FOLDER_LEVELS - 3]))),
            ..Default::default()
        };
        update_folder(&conn, u, top, change).unwrap();
    }

    #[test]
    fn sorting_folders() {
        let mut conn = open_test();
        let u = add(&conn, "anna");
        // Existing folders (position 0) by name, new ones at the end.
        for name in ["C", "A"] {
            let id = create_folder(&conn, u, name, Place::folder(None))
                .unwrap()
                .id;
            conn.execute("UPDATE folders SET position = 0 WHERE id = ?1", [id])
                .unwrap();
        }
        let b = create_folder(&conn, u, "B", Place::folder(None)).unwrap();
        assert_eq!(level(&conn, u, None), ["A", "C", "B"]);

        let ids = |names: &[&str], conn: &Connection| -> Vec<i64> {
            let folders = load(conn, u).unwrap().folders;
            names
                .iter()
                .map(|n| folders.iter().find(|f| f.name == *n).unwrap().id)
                .collect()
        };
        let order = ids(&["B", "C", "A"], &conn);
        order_folders(&mut conn, u, Place::folder(None), &order).unwrap();
        assert_eq!(level(&conn, u, None), ["B", "C", "A"]);

        // Missing folders come afterwards, a new one at the end.
        let order = ids(&["A", "B"], &conn);
        order_folders(&mut conn, u, Place::folder(None), &order).unwrap();
        assert_eq!(level(&conn, u, None), ["A", "B", "C"]);
        create_folder(&conn, u, "0", Place::folder(None)).unwrap();
        assert_eq!(level(&conn, u, None), ["A", "B", "C", "0"]);

        // Drag into another level at a specific position.
        let x = create_folder(&conn, u, "X", Place::folder(Some(b.id))).unwrap();
        let y = create_folder(&conn, u, "Y", Place::folder(Some(b.id))).unwrap();
        let a = ids(&["A"], &conn)[0];
        order_folders(&mut conn, u, Place::folder(Some(b.id)), &[x.id, a, y.id]).unwrap();
        assert_eq!(level(&conn, u, Some(b.id)), ["X", "A", "Y"]);
        assert_eq!(level(&conn, u, None), ["B", "C", "0"]);

        // Moving via edit appends at the end.
        let change = FolderUpdate {
            parent: Some(Place::folder(None)),
            ..Default::default()
        };
        update_folder(&conn, u, x.id, change).unwrap();
        assert_eq!(level(&conn, u, None), ["B", "C", "0", "X"]);

        // No cycle, no duplicates, nothing empty; on error everything stays.
        assert!(matches!(
            order_folders(&mut conn, u, Place::folder(Some(a)), &[b.id]),
            Err(LibraryError::Invalid(_))
        ));
        assert!(matches!(
            order_folders(&mut conn, u, Place::folder(None), &[b.id, b.id]),
            Err(LibraryError::Invalid(_))
        ));
        assert!(matches!(
            order_folders(&mut conn, u, Place::folder(None), &[]),
            Err(LibraryError::Invalid(_))
        ));
        assert!(matches!(
            order_folders(&mut conn, u, Place::folder(None), &[b.id, 999]),
            Err(LibraryError::NotFound)
        ));
        assert_eq!(level(&conn, u, None), ["B", "C", "0", "X"]);
    }

    #[test]
    fn folder_icon_and_favorite() {
        let conn = open_test();
        let u = add(&conn, "anna");
        let folder = create_folder(&conn, u, "A", Place::folder(None)).unwrap();
        let set = |icon| {
            let change = FolderUpdate {
                icon: Some(icon),
                ..Default::default()
            };
            update_folder(&conn, u, folder.id, change)
        };
        assert_eq!(
            set(Some("gamepad-2")).unwrap().icon.as_deref(),
            Some("gamepad-2")
        );
        assert!(matches!(set(Some("<svg>")), Err(LibraryError::Invalid(_))));
        assert!(matches!(set(Some("")), Err(LibraryError::Invalid(_))));
        assert_eq!(set(None).unwrap().icon, None);

        let color = |color| {
            let change = FolderUpdate {
                color: Some(color),
                ..Default::default()
            };
            update_folder(&conn, u, folder.id, change)
        };
        assert_eq!(color(Some("blue")).unwrap().color.as_deref(), Some("blue"));
        assert!(matches!(color(Some("#fff")), Err(LibraryError::Invalid(_))));
        assert_eq!(color(None).unwrap().color, None);

        let bookmark =
            create_bookmark(&conn, u, "https://a.example", None, Place::folder(None)).unwrap();
        assert!(!bookmark.favorite);
        let update = BookmarkUpdate {
            favorite: Some(true),
            ..Default::default()
        };
        let updated = update_bookmark(&conn, u, bookmark.id, update)
            .unwrap()
            .bookmark;
        assert!(updated.favorite);
        // Only marked: image addresses stay the same.
        assert_eq!(updated.updated_at, bookmark.updated_at);
    }

    #[test]
    fn change_several_bookmarks() {
        let mut conn = open_test();
        let u = add(&conn, "anna");
        let folder = create_folder(&conn, u, "Target", Place::folder(None)).unwrap();
        let ids: Vec<i64> = (0..3)
            .map(|i| {
                create_bookmark(
                    &conn,
                    u,
                    &format!("https://{i}.example"),
                    None,
                    Place::folder(None),
                )
                .unwrap()
                .id
            })
            .collect();

        let (changed, _) = bulk_bookmarks(
            &mut conn,
            u,
            &[ids[0], ids[1], 999],
            BulkAction::Favorite(true),
        )
        .unwrap();
        assert_eq!(changed, 2);
        let (changed, _) = bulk_bookmarks(
            &mut conn,
            u,
            &ids,
            BulkAction::Move(Place::folder(Some(folder.id))),
        )
        .unwrap();
        assert_eq!(changed, 3);
        let library = load(&conn, u).unwrap();
        assert!(
            library
                .bookmarks
                .iter()
                .all(|b| b.folder_id == Some(folder.id))
        );
        assert_eq!(library.bookmarks.iter().filter(|b| b.favorite).count(), 2);

        // Unknown target folder: nothing changes.
        assert!(matches!(
            bulk_bookmarks(
                &mut conn,
                u,
                &ids,
                BulkAction::Move(Place::folder(Some(999)))
            ),
            Err(LibraryError::Invalid(_))
        ));
        assert!(matches!(
            bulk_bookmarks(&mut conn, u, &[], BulkAction::Delete),
            Err(LibraryError::Invalid(_))
        ));

        let (changed, mut deleted) =
            bulk_bookmarks(&mut conn, u, &[ids[2], ids[0], ids[0]], BulkAction::Delete).unwrap();
        deleted.sort();
        assert_eq!((changed, deleted), (2, vec![ids[0], ids[2]]));
        assert_eq!(load(&conn, u).unwrap().bookmarks.len(), 1);
    }

    #[test]
    fn delete_several_folders() {
        let mut conn = open_test();
        let u = add(&conn, "anna");
        // Top > A > B, both A and B selected.
        let top = create_folder(&conn, u, "Top", Place::folder(None)).unwrap();
        let a = create_folder(&conn, u, "A", Place::folder(Some(top.id))).unwrap();
        let b = create_folder(&conn, u, "B", Place::folder(Some(a.id))).unwrap();
        let c = create_folder(&conn, u, "C", Place::folder(Some(b.id))).unwrap();
        let in_a = create_bookmark(
            &conn,
            u,
            "https://a.example",
            None,
            Place::folder(Some(a.id)),
        )
        .unwrap();
        let in_b = create_bookmark(
            &conn,
            u,
            "https://b.example",
            None,
            Place::folder(Some(b.id)),
        )
        .unwrap();

        // Up: the content of both ends up in "Top".
        delete_folders(&mut conn, u, &[a.id, b.id], DeleteContents::MoveUp).unwrap();
        assert_eq!(get_folder(&conn, u, c.id).unwrap().parent_id, Some(top.id));
        assert_eq!(
            get_bookmark(&conn, u, in_a.id).unwrap().folder_id,
            Some(top.id)
        );
        assert_eq!(
            get_bookmark(&conn, u, in_b.id).unwrap().folder_id,
            Some(top.id)
        );

        // Delete with content, even if one folder is inside the other.
        let d = create_folder(&conn, u, "D", Place::folder(Some(c.id))).unwrap();
        let in_d = create_bookmark(
            &conn,
            u,
            "https://d.example",
            None,
            Place::folder(Some(d.id)),
        )
        .unwrap();
        let mut deleted =
            delete_folders(&mut conn, u, &[d.id, top.id, 999], DeleteContents::Delete).unwrap();
        deleted.sort();
        assert_eq!(deleted, vec![in_a.id, in_b.id, in_d.id]);
        assert!(load(&conn, u).unwrap().folders.is_empty());
    }

    #[test]
    fn merging_folders() {
        let mut conn = open_test();
        let u = add(&conn, "anna");
        let target = create_folder(&conn, u, "Target", Place::folder(None)).unwrap();
        let docs = create_folder(&conn, u, "Docs", Place::folder(Some(target.id))).unwrap();
        let x = create_folder(&conn, u, "X", Place::folder(None)).unwrap();
        let x_docs = create_folder(&conn, u, "Docs", Place::folder(Some(x.id))).unwrap();
        let x_other = create_folder(&conn, u, "Other", Place::folder(Some(x.id))).unwrap();
        let y = create_folder(&conn, u, "Y", Place::folder(Some(x.id))).unwrap();
        let in_x = create_bookmark(
            &conn,
            u,
            "https://x.example",
            None,
            Place::folder(Some(x.id)),
        )
        .unwrap();
        let in_docs = create_bookmark(
            &conn,
            u,
            "https://d.example",
            None,
            Place::folder(Some(x_docs.id)),
        )
        .unwrap();
        let in_y = create_bookmark(
            &conn,
            u,
            "https://y.example",
            None,
            Place::folder(Some(y.id)),
        )
        .unwrap();

        // Target inside a source or itself a source: rejected.
        assert!(matches!(
            merge_folders(&mut conn, u, x_docs.id, &[x.id]),
            Err(LibraryError::Invalid(_))
        ));
        assert!(matches!(
            merge_folders(&mut conn, u, target.id, &[target.id]),
            Err(LibraryError::Invalid(_))
        ));
        assert!(matches!(
            merge_folders(&mut conn, u, 999, &[x.id]),
            Err(LibraryError::NotFound)
        ));

        // Y is inside X and is also a source.
        merge_folders(&mut conn, u, target.id, &[x.id, y.id]).unwrap();
        let library = load(&conn, u).unwrap();
        let ids: Vec<i64> = library.folders.iter().map(|f| f.id).collect();
        let mut expected = vec![target.id, docs.id, x_other.id];
        expected.sort();
        let mut ids = ids;
        ids.sort();
        assert_eq!(ids, expected);
        assert_eq!(
            get_folder(&conn, u, x_other.id).unwrap().parent_id,
            Some(target.id)
        );
        assert_eq!(
            get_bookmark(&conn, u, in_x.id).unwrap().folder_id,
            Some(target.id)
        );
        assert_eq!(
            get_bookmark(&conn, u, in_y.id).unwrap().folder_id,
            Some(target.id)
        );
        // The subfolder with the same name was merged.
        assert_eq!(
            get_bookmark(&conn, u, in_docs.id).unwrap().folder_id,
            Some(docs.id)
        );
    }

    fn in_group(group: i64, folder: Option<i64>) -> Place {
        Place {
            folder_id: folder,
            group_id: Some(group),
        }
    }

    #[test]
    fn users_cannot_see_or_change_foreign_data() {
        let mut conn = open_test();
        let anna = add(&conn, "anna");
        let ben = add(&conn, "ben");
        let folder = create_folder(&conn, anna, "Private", Place::default()).unwrap();
        let bookmark = create_bookmark(
            &conn,
            anna,
            "https://secret.example",
            None,
            Place::folder(Some(folder.id)),
        )
        .unwrap();

        // Ben sees nothing and gets "not found" everywhere.
        let library = load(&conn, ben).unwrap();
        assert!(library.folders.is_empty() && library.bookmarks.is_empty());
        assert_eq!(
            get_bookmark(&conn, ben, bookmark.id),
            Err(LibraryError::NotFound)
        );
        assert_eq!(
            get_folder(&conn, ben, folder.id),
            Err(LibraryError::NotFound)
        );
        let rename = FolderUpdate {
            name: Some("Taken over"),
            ..Default::default()
        };
        assert_eq!(
            update_folder(&conn, ben, folder.id, rename),
            Err(LibraryError::NotFound)
        );
        let edit = BookmarkUpdate {
            title: Some("x"),
            ..Default::default()
        };
        assert!(matches!(
            update_bookmark(&conn, ben, bookmark.id, edit),
            Err(LibraryError::NotFound)
        ));
        assert_eq!(
            delete_bookmark(&conn, ben, bookmark.id),
            Err(LibraryError::NotFound)
        );
        assert_eq!(
            mark_for_refresh(&conn, ben, bookmark.id),
            Err(LibraryError::NotFound)
        );
        assert_eq!(
            remove_image(&conn, ben, bookmark.id),
            Err(LibraryError::NotFound)
        );
        assert!(!has_file(&conn, ben, bookmark.id, false).unwrap());
        assert_eq!(
            delete_folder(&mut conn, ben, folder.id, DeleteContents::Delete),
            Err(LibraryError::NotFound)
        );
        // No creating or moving into foreign folders.
        assert!(matches!(
            create_bookmark(
                &conn,
                ben,
                "https://x.example",
                None,
                Place::folder(Some(folder.id))
            ),
            Err(LibraryError::Invalid(_))
        ));
        assert!(matches!(
            create_folder(&conn, ben, "x", Place::folder(Some(folder.id))),
            Err(LibraryError::Invalid(_))
        ));
        let own =
            create_bookmark(&conn, ben, "https://ben.example", None, Place::default()).unwrap();
        let steal = BookmarkUpdate {
            place: Some(Place::folder(Some(folder.id))),
            ..Default::default()
        };
        assert!(matches!(
            update_bookmark(&conn, ben, own.id, steal),
            Err(LibraryError::Invalid(_))
        ));
        let ben_folder = create_folder(&conn, ben, "Ben", Place::default()).unwrap();
        assert_eq!(
            order_folders(
                &mut conn,
                ben,
                Place::default(),
                &[folder.id, ben_folder.id]
            ),
            Err(LibraryError::NotFound)
        );
        assert_eq!(
            merge_folders(&mut conn, ben, ben_folder.id, &[folder.id]).map(|f| f.id),
            Ok(ben_folder.id),
            "foreign sources are skipped"
        );
        assert_eq!(
            merge_folders(&mut conn, ben, folder.id, &[ben_folder.id]),
            Err(LibraryError::NotFound)
        );

        // Bulk actions and folder deletion skip foreign IDs.
        let (changed, deleted) =
            bulk_bookmarks(&mut conn, ben, &[bookmark.id, own.id], BulkAction::Delete).unwrap();
        assert_eq!((changed, deleted), (1, vec![own.id]));
        let (changed, _) =
            bulk_bookmarks(&mut conn, ben, &[bookmark.id], BulkAction::Favorite(true)).unwrap();
        assert_eq!(changed, 0);
        assert!(
            delete_folders(&mut conn, ben, &[folder.id], DeleteContents::Delete)
                .unwrap()
                .is_empty()
        );

        // For Anna everything is unchanged.
        let library = load(&conn, anna).unwrap();
        assert_eq!(library.folders.len(), 1);
        assert_eq!(library.folders[0].name, "Private");
        assert_eq!(library.bookmarks.len(), 1);
        assert!(!library.bookmarks[0].favorite);
    }

    #[test]
    fn import_only_into_own_space() {
        let mut conn = open_test();
        let anna = add(&conn, "anna");
        let ben = add(&conn, "ben");
        create_bookmark(&conn, anna, "https://both.example", None, Place::default()).unwrap();
        create_folder(&conn, anna, "Folder", Place::default()).unwrap();
        let file =
            "<DL><DT><H3>Folder</H3><DL><DT><A HREF=\"https://both.example\">x</A></DL></DL>";
        let (root, dropped) = crate::netscape::parse(file).unwrap();
        // Anna's identical URL and folder with the same name do not count for Ben.
        let result = import(&mut conn, ben, &root, dropped).unwrap();
        assert_eq!(
            (result.folders, result.bookmarks, result.duplicates),
            (1, 1, 0)
        );
        let library = load(&conn, ben).unwrap();
        assert_eq!(library.folders.len(), 1);
        assert_eq!(library.bookmarks.len(), 1);
        assert_eq!(load(&conn, anna).unwrap().bookmarks.len(), 1);
    }

    #[test]
    fn group_space_and_moving() {
        let mut conn = open_test();
        let anna = add(&conn, "anna");
        let ben = add(&conn, "ben");
        let group = crate::groups::create(&conn, anna, "Family").unwrap();
        crate::groups::invite(&conn, anna, group.id, "ben").unwrap();
        crate::groups::accept(&conn, ben, group.id).unwrap();

        // Anna creates in the group, Ben sees and changes it.
        let shared = create_folder(&conn, anna, "Travel", in_group(group.id, None)).unwrap();
        assert_eq!(shared.group_id, Some(group.id));
        let link = create_bookmark(
            &conn,
            anna,
            "https://trip.example",
            None,
            in_group(group.id, None),
        )
        .unwrap();
        assert_eq!((link.folder_id, link.group_id), (None, Some(group.id)));
        let move_in = BookmarkUpdate {
            place: Some(Place::folder(Some(shared.id))),
            ..Default::default()
        };
        update_bookmark(&conn, ben, link.id, move_in).unwrap();
        assert_eq!(
            load(&conn, anna).unwrap().bookmarks[0].folder_id,
            Some(shared.id)
        );
        // Group folder with a wrong group ID: rejected.
        let mixed = Place {
            folder_id: Some(shared.id),
            group_id: Some(group.id + 1),
        };
        assert!(matches!(
            create_bookmark(&conn, ben, "https://x.example", None, mixed),
            Err(LibraryError::Invalid(_))
        ));

        // Favorites are per user.
        let favorite = BookmarkUpdate {
            favorite: Some(true),
            ..Default::default()
        };
        update_bookmark(&conn, ben, link.id, favorite).unwrap();
        assert!(get_bookmark(&conn, ben, link.id).unwrap().favorite);
        assert!(!get_bookmark(&conn, anna, link.id).unwrap().favorite);

        // Anna's own folder with subfolder and bookmark moves into the group.
        let own = create_folder(&conn, anna, "Own", Place::default()).unwrap();
        let sub = create_folder(&conn, anna, "Sub", Place::folder(Some(own.id))).unwrap();
        let own_link = create_bookmark(
            &conn,
            anna,
            "https://own.example",
            None,
            Place::folder(Some(sub.id)),
        )
        .unwrap();
        assert_eq!(get_folder(&conn, ben, own.id), Err(LibraryError::NotFound));
        let to_group = FolderUpdate {
            parent: Some(in_group(group.id, None)),
            ..Default::default()
        };
        update_folder(&conn, anna, own.id, to_group).unwrap();
        assert_eq!(
            get_folder(&conn, ben, sub.id).unwrap().group_id,
            Some(group.id)
        );
        assert_eq!(
            get_bookmark(&conn, ben, own_link.id).unwrap().group_id,
            Some(group.id)
        );

        // Ben takes the bookmark to himself: Anna no longer sees it.
        let to_ben = BookmarkUpdate {
            place: Some(Place::default()),
            ..Default::default()
        };
        update_bookmark(&conn, ben, own_link.id, to_ben).unwrap();
        assert_eq!(
            get_bookmark(&conn, anna, own_link.id),
            Err(LibraryError::NotFound)
        );
        // Ben's favorite on the group bookmark stays if it still belongs to Ben.
        let to_ben = BulkAction::Move(Place::default());
        bulk_bookmarks(&mut conn, ben, &[link.id], to_ben).unwrap();
        assert!(get_bookmark(&conn, ben, link.id).unwrap().favorite);
        assert_eq!(
            get_bookmark(&conn, anna, link.id),
            Err(LibraryError::NotFound)
        );

        // Merging only within one space.
        let anna_own = create_folder(&conn, anna, "Still own", Place::default()).unwrap();
        assert!(matches!(
            merge_folders(&mut conn, anna, shared.id, &[anna_own.id]),
            Err(LibraryError::Invalid(_))
        ));

        // Sorting the group level with a folder from Anna's space pulls it into the group.
        order_folders(
            &mut conn,
            anna,
            in_group(group.id, None),
            &[anna_own.id, shared.id],
        )
        .unwrap();
        let groups_top: Vec<String> = load(&conn, ben)
            .unwrap()
            .folders
            .into_iter()
            .filter(|f| f.group_id == Some(group.id) && f.parent_id.is_none())
            .map(|f| f.name)
            .collect();
        assert_eq!(groups_top, ["Still own", "Travel", "Own"]);
    }
}
