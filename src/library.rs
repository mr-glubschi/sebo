//! Ordner und Bookmarks: Datenmodell, Prüfung der Eingaben, Datenbankzugriff.
//!
//! Jeder Ordner und jedes Bookmark gehört genau einem Bereich: einem Benutzer
//! (`user_id`) oder einer Gruppe (`group_id`). Alle öffentlichen Funktionen
//! bekommen den handelnden Benutzer und prüfen über `folder_space` bzw.
//! `bookmark_space`, ob er Zugriff hat. Fremde Einträge gelten als „nicht
//! gefunden“, damit niemand erfährt, ob es sie gibt.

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
    /// Gruppe, zu der der Ordner gehört; `None` = eigener Ordner.
    #[cfg_attr(test, ts(type = "number | null"))]
    pub group_id: Option<i64>,
    pub name: String,
    /// Symbol aus der festen Auswahl im Frontend, `None` = Standard-Ordner.
    pub icon: Option<String>,
    /// Farbe des Symbols aus der festen Palette im Frontend, `None` = Akzentfarbe.
    pub color: Option<String>,
    /// Reihenfolge innerhalb der Ebene; bei gleichem Wert nach Namen.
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
    /// Gruppe, zu der das Bookmark gehört; `None` = eigenes Bookmark.
    #[cfg_attr(test, ts(type = "number | null"))]
    pub group_id: Option<i64>,
    pub url: String,
    pub title: String,
    /// Adresse des Vorschaubilds (vom eigenen Server), falls vorhanden.
    pub image: Option<String>,
    /// Adresse des Favicons (vom eigenen Server), falls vorhanden.
    pub icon: Option<String>,
    pub meta_status: MetaStatus,
    /// Favorit des angemeldeten Benutzers (jeder hat eigene Favoriten).
    pub favorite: bool,
    #[cfg_attr(test, ts(type = "number"))]
    pub created_at: i64,
    #[cfg_attr(test, ts(type = "number"))]
    pub updated_at: i64,
}

/// Alles, was der Browser zum Anzeigen und Durchsuchen braucht.
#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct Library {
    pub folders: Vec<Folder>,
    pub bookmarks: Vec<Bookmark>,
    /// Gruppen, in denen der Benutzer Mitglied ist.
    pub groups: Vec<GroupInfo>,
    /// Offene Einladungen an den Benutzer.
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
            Self::NotFound => write!(f, "nicht gefunden"),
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
// Bereiche und Zugriff

/// Wem ein Ordner oder Bookmark gehört.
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

    /// Werte für die Spalten `user_id` und `group_id`.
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

/// Darf `user` auf den Bereich zugreifen?
fn can_access(conn: &Connection, user: i64, space: Space) -> Result<bool> {
    match space {
        Space::User(owner) => Ok(owner == user),
        Space::Group(group) => Ok(groups::is_member(conn, user, group)?),
    }
}

/// Bereich eines Ordners, falls `user` Zugriff hat; sonst `NotFound`.
pub fn folder_space(conn: &Connection, user: i64, id: i64) -> Result<Space> {
    owned_space(conn, user, "folders", id)
}

/// Bereich eines Bookmarks, falls `user` Zugriff hat; sonst `NotFound`.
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

/// Wohin etwas kommt: in einen Ordner (der den Bereich festlegt) oder,
/// ohne Ordner, nach oben bzw. „Unsortiert“ der Gruppe (`group_id`) oder
/// des eigenen Bereichs (beides `None`).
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

/// Prüft das Ziel und gibt Bereich und Ordner zurück.
fn resolve(conn: &Connection, user: i64, place: Place) -> Result<(Space, Option<i64>)> {
    if let Some(folder) = place.folder_id {
        let space = folder_space(conn, user, folder).map_err(|error| match error {
            LibraryError::NotFound => invalid("Der Ordner existiert nicht"),
            other => other,
        })?;
        if place.group_id.is_some() && place.group_id != space.group_id() {
            return Err(invalid("Der Ordner gehört nicht zu dieser Gruppe"));
        }
        return Ok((space, Some(folder)));
    }
    match place.group_id {
        Some(group) if groups::is_member(conn, user, group)? => Ok((Space::Group(group), None)),
        Some(_) => Err(invalid("Die Gruppe existiert nicht")),
        None => Ok((Space::User(user), None)),
    }
}

/// Entfernt Favoriten auf Bookmarks, auf die der Benutzer keinen Zugriff
/// mehr hat (nach Verschieben zwischen Bereichen oder Verlassen einer Gruppe).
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
// Eingaben prüfen

/// Prüft und normalisiert eine URL. Ohne Schema wird `https://` ergänzt.
pub fn parse_url(input: &str) -> Result<Url> {
    let input = input.trim();
    if input.is_empty() {
        return Err(invalid("Bitte eine URL angeben"));
    }
    if input.len() > MAX_URL_LENGTH {
        return Err(invalid("Die URL ist zu lang"));
    }
    let url = match Url::parse(input) {
        Ok(url) => url,
        Err(url::ParseError::RelativeUrlWithoutBase) => Url::parse(&format!("https://{input}"))
            .map_err(|_| invalid("Das ist keine gültige URL"))?,
        Err(_) => return Err(invalid("Das ist keine gültige URL")),
    };
    if !matches!(url.scheme(), "http" | "https") {
        return Err(invalid("Nur http- und https-Adressen sind erlaubt"));
    }
    if url.host_str().is_none_or(str::is_empty) {
        return Err(invalid("Die URL braucht einen Host"));
    }
    if url.as_str().len() > MAX_URL_LENGTH {
        return Err(invalid("Die URL ist zu lang"));
    }
    Ok(url)
}

/// Bereinigt einen Namen (Ordner, Gruppe): Leerraum zusammenfassen,
/// Steuerzeichen entfernen, Länge begrenzen. `None` = leer.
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
    clean_name(input).ok_or_else(|| invalid("Bitte einen Ordnernamen angeben"))
}

pub const MAX_ICON_CHARS: usize = 40;

/// Name eines Ordner-Symbols oder einer Farbe: nur `a-z`, `0-9` und `-`. Welche
/// Namen es gibt, weiss nur das Frontend; unbekannte zeigt es als Standard.
pub fn clean_icon(input: &str) -> Result<&str> {
    let valid = !input.is_empty()
        && input.len() <= MAX_ICON_CHARS
        && input
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    if valid {
        Ok(input)
    } else {
        Err(invalid("Ungültiges Ordner-Symbol oder ungültige Farbe"))
    }
}

/// Platzhalter-Titel, solange die Seite nicht abgerufen ist: der Host.
pub fn fallback_title(url: &Url) -> String {
    let host = url.host_str().unwrap_or_default();
    host.strip_prefix("www.").unwrap_or(host).to_string()
}

// ---------------------------------------------------------------------------
// Bilder

pub fn image_path(images_dir: &Path, id: i64) -> PathBuf {
    images_dir.join(format!("{id}-og.jpg"))
}

pub fn icon_path(images_dir: &Path, id: i64) -> PathBuf {
    images_dir.join(format!("{id}-icon.png"))
}

/// Löscht die Bilddateien der angegebenen Bookmarks (Fehler werden ignoriert).
pub fn remove_image_files(images_dir: &Path, ids: &[i64]) {
    for id in ids {
        let _ = std::fs::remove_file(image_path(images_dir, *id));
        let _ = std::fs::remove_file(icon_path(images_dir, *id));
    }
}

/// Löscht Bilddateien, zu denen es kein Bookmark mehr gibt, und liegen
/// gebliebene temporäre Dateien (`*.new`). Nur Dateien nach dem Muster
/// `<id>-…`; alles andere bleibt unangetastet. Gibt die Zahl gelöschter
/// Dateien zurück.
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

/// Spalten eines Bookmarks; `:user` = angemeldeter Benutzer (für den Favoriten).
const BOOKMARK_COLUMNS: &str = "b.id, b.folder_id, b.url, b.title, b.has_image, b.has_icon, \
     b.meta_status, b.created_at, b.updated_at, \
     EXISTS (SELECT 1 FROM favorites f WHERE f.bookmark_id = b.id AND f.user_id = :user), \
     b.group_id";

const FOLDER_COLUMNS: &str = "id, parent_id, name, created_at, icon, color, position, group_id";

/// Bedingung „gehört dem Benutzer oder einer seiner Gruppen“.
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
        // ?v= sorgt dafür, dass der Browser neue Bilder lädt, obwohl er
        // Bilder dauerhaft cachen darf.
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

/// Alles, worauf der Benutzer Zugriff hat: eigene Daten und die seiner Gruppen.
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

/// IDs des Ordners und aller Unterordner.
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

/// Höchstzahl an Ordnerebenen, wie beim Import. Begrenzt auch die Rekursion
/// beim Zusammenführen und hält den Export vollständig.
pub const MAX_FOLDER_LEVELS: usize = crate::netscape::MAX_DEPTH;

/// Ebenen unterhalb des Ordners (0 = keine Unterordner).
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

/// Passt ein Ordner mit `below` Ebenen darunter in `parent_id`?
fn check_levels(conn: &Connection, parent_id: Option<i64>, below: usize) -> Result<()> {
    let level = match parent_id {
        Some(parent) => depth(conn, parent)? + 1,
        None => 0,
    };
    if level + below >= MAX_FOLDER_LEVELS {
        return Err(invalid(&format!(
            "Ordner lassen sich höchstens {MAX_FOLDER_LEVELS} Ebenen tief verschachteln"
        )));
    }
    Ok(())
}

/// Position am Ende einer Ebene (Elternordner im Bereich, `None` = oberste Ebene).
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
// Ordner ändern

/// Legt einen Ordner an. `place.folder_id` = übergeordneter Ordner.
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

/// Änderungen an einem Ordner; `None` = unverändert, `Some(None)` = zurücksetzen.
#[derive(Debug, Default)]
pub struct FolderUpdate<'a> {
    pub name: Option<&'a str>,
    /// Neuer Ort (übergeordneter Ordner bzw. oberste Ebene eines Bereichs).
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

/// Hängt einen Ordner an das Ende einer anderen Ebene, auch in einem anderen
/// Bereich: Dann wechselt der ganze Unterbaum mit allen Bookmarks dorthin.
/// Liegt er schon dort, passiert nichts (ausser `force`).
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
            "Ein Ordner kann nicht in sich selbst oder einen seiner Unterordner verschoben werden",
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

/// Höchstzahl an Ordnern pro Ebene beim Sortieren (so viele erlaubt der Import insgesamt).
pub const MAX_ORDER_IDS: usize = 10_000;

/// Legt die Reihenfolge einer Ebene fest. Ordner aus anderen Ebenen (auch aus
/// anderen Bereichen) werden dabei hierher verschoben (Ziehen auf eine
/// Position). Ordner der Ebene, die in `ids` fehlen (veraltete Ansicht),
/// kommen danach in ihrer bisherigen Reihenfolge.
pub fn order_folders(conn: &mut Connection, user: i64, place: Place, ids: &[i64]) -> Result<()> {
    if ids.is_empty() || ids.len() > MAX_ORDER_IDS {
        return Err(invalid("Ungültige Ordnerliste"));
    }
    let unique: std::collections::HashSet<i64> = ids.iter().copied().collect();
    if unique.len() != ids.len() {
        return Err(invalid("Ein Ordner kommt doppelt vor"));
    }
    let tx = conn.transaction()?;
    let (space, parent_id) = resolve(&tx, user, place)?;
    for &id in ids {
        move_folder(&tx, user, id, place, false)?;
    }
    // Erst alle nach hinten schieben, dann die genannten nach vorne: So landen
    // fehlende dahinter und behalten ihre Reihenfolge.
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

/// Was mit dem Inhalt eines gelöschten Ordners passiert.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum DeleteContents {
    /// Unterordner und Bookmarks mitlöschen.
    Delete,
    /// Unterordner und Bookmarks in den übergeordneten Ordner verschieben.
    MoveUp,
}

/// Löscht einen Ordner. Gibt die IDs gelöschter Bookmarks zurück, damit
/// deren Bilder entfernt werden können.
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

/// Höchstzahl an IDs pro Sammelanfrage (so viele Bookmarks erlaubt der Import).
pub const MAX_BULK_IDS: usize = 50_000;

fn check_bulk(ids: &[i64]) -> Result<()> {
    if ids.is_empty() {
        return Err(invalid("Nichts ausgewählt"));
    }
    if ids.len() > MAX_BULK_IDS {
        return Err(invalid("Zu viele Einträge auf einmal"));
    }
    Ok(())
}

/// Anzahl der übergeordneten Ordner.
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

/// Zugängliche Ordner aus `ids`, ohne Doppelte, die tiefsten zuerst.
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

/// Löscht mehrere Ordner in einer Transaktion. Die tiefsten zuerst: So landet
/// der Inhalt bei „nach oben verschieben“ über dem obersten gelöschten Ordner.
/// Gibt die IDs gelöschter Bookmarks zurück.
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
            // Schon mit einem anderen gelöscht.
            Err(LibraryError::NotFound) => {}
            Err(error) => return Err(error),
        }
    }
    tx.commit()?;
    Ok(deleted)
}

/// Führt Ordner in `target` zusammen: Bookmarks und Unterordner wandern
/// hinein, gleichnamige Unterordner werden ebenfalls zusammengeführt (wie
/// beim Import). Die Quellen werden danach gelöscht. Nur innerhalb eines Bereichs.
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
        return Err(invalid("Der Zielordner kann nicht zugleich Quelle sein"));
    }
    let sources = deepest_first(&tx, user, sources)?;
    for &source in &sources {
        if folder_space(&tx, user, source)? != target_space {
            return Err(invalid(
                "Ordner aus verschiedenen Bereichen lassen sich nicht zusammenführen",
            ));
        }
        if subtree(&tx, source)?.contains(&target) {
            return Err(invalid(
                "Ein Ordner kann nicht in einen seiner Unterordner zusammengeführt werden",
            ));
        }
        // Die Unterordner der Quelle landen eine Ebene unter dem Ziel.
        if let Some(below) = height(&tx, source)?.checked_sub(1) {
            check_levels(&tx, Some(target), below)?;
        }
    }
    for source in sources {
        // Tiefere Quellen zuerst: Eine Quelle in einer anderen Quelle ist noch
        // da, wenn sie an der Reihe ist.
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
    // ON DELETE CASCADE entfernt Unterordner und deren Bookmarks.
    tx.execute("DELETE FROM folders WHERE id = ?1", params![id])?;
    Ok(deleted)
}

// ---------------------------------------------------------------------------
// Bookmarks ändern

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
    /// Leerer Titel = wieder automatisch aus der Seite übernehmen.
    pub title: Option<&'a str>,
    /// Neuer Ort (Ordner bzw. „Unsortiert“ eines Bereichs).
    pub place: Option<Place>,
    pub favorite: Option<bool>,
}

pub struct UpdateOutcome {
    pub bookmark: Bookmark,
    /// Die Seite muss neu abgerufen werden.
    pub refetch: bool,
    /// Die URL hat sich geändert; alte Bilder gehören nicht mehr dazu.
    pub url_changed: bool,
}

/// Verschiebt ein Bookmark (auch in einen anderen Bereich).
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

/// Ändert ein Bookmark.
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
                // Sofort den Hostnamen als Titel; der Abruf ersetzt ihn, falls
                // die Seite abrufbar ist (bei internen Adressen bleibt er).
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
    // Nur das Favoriten-Merkmal geändert: `updated_at` bleibt, sonst würde der
    // Browser die Bilder (Adresse mit `?v=updated_at`) neu laden.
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

/// Was mit mehreren ausgewählten Bookmarks passiert.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum BulkAction {
    Move(Place),
    Delete,
    Favorite(bool),
}

/// Ändert mehrere Bookmarks in einer Transaktion. Unbekannte und fremde IDs
/// werden übersprungen. Gibt die Zahl der geänderten und die IDs der
/// gelöschten zurück.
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
        // updated_at bleibt beim Verschieben und Markieren: sonst laden alle Bilder neu.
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
// Für den Hintergrund-Abruf (ohne Benutzerbezug)

/// Nach so vielen abgebrochenen Versuchen gilt ein Bookmark als fehlgeschlagen.
pub const MAX_FETCH_ATTEMPTS: i64 = 3;

pub fn pending_ids(conn: &Connection, limit: usize) -> rusqlite::Result<Vec<i64>> {
    conn.prepare(
        "SELECT id FROM bookmarks WHERE meta_status = 'pending' AND fetch_attempts < ?2
         ORDER BY id LIMIT ?1",
    )?
    .query_map(params![limit as i64, MAX_FETCH_ATTEMPTS], |row| row.get(0))?
    .collect()
}

/// Bookmarks, deren Abruf mehrmals abgebrochen ist (z. B. Absturz beim
/// Verarbeiten eines Bildes), werden nicht endlos neu versucht.
pub fn fail_exhausted(conn: &Connection) -> rusqlite::Result<usize> {
    conn.execute(
        "UPDATE bookmarks SET meta_status = 'failed'
         WHERE meta_status = 'pending' AND fetch_attempts >= ?1",
        params![MAX_FETCH_ATTEMPTS],
    )
}

/// Zählt einen Abrufversuch und gibt die URL zurück, falls das Bookmark
/// noch abgerufen werden soll.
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

/// Ob zu einem Bookmark, auf das `user` Zugriff hat, ein Vorschaubild bzw.
/// Favicon gespeichert ist.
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

/// Was der Abruf ergeben hat.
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

/// Speichert das Ergebnis, aber nur, wenn sich die URL inzwischen nicht
/// geändert hat. Ein Bild, das neu nicht gefunden wurde, bleibt erhalten.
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
    /// Neu angelegte Ordner (gleichnamige vorhandene Ordner werden weiterverwendet).
    pub folders: u32,
    pub bookmarks: u32,
    /// Übersprungen, weil die Adresse schon gespeichert ist.
    pub duplicates: u32,
    /// Übersprungen, weil die Adresse ungültig ist (z. B. `javascript:`).
    pub invalid: u32,
    /// Weggelassen, weil die Datei zu viele Einträge hat.
    pub dropped: u32,
}

/// Übernimmt eine importierte Ordnerstruktur in den eigenen Bereich, in einer
/// Transaktion. Doppelte Adressen (unter den eigenen Bookmarks) werden
/// übersprungen, gleichnamige eigene Ordner zusammengeführt.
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
    // Nur sinnvolle Zeitstempel übernehmen (nicht in der Zukunft).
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
        let name = clean_folder_name(&child.name).unwrap_or_else(|_| "Ohne Namen".into());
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
    fn verwaiste_bilder_werden_entfernt() {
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
        // Bilder vorhandener Bookmarks bleiben, Fremdes wird nicht angefasst.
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
    fn urls_pruefen() {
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
    fn bookmark_anlegen_aendern_loeschen() {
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

        // Abruf speichert Titel, weil er noch automatisch ist.
        let result = FetchResult {
            status: MetaStatus::Done,
            title: Some("Rust lernen".into()),
            has_image: true,
            has_icon: false,
        };
        assert!(store_fetch_result(&conn, bookmark.id, &bookmark.url, &result).unwrap());
        let stored = get_bookmark(&conn, u, bookmark.id).unwrap();
        assert_eq!(stored.title, "Rust lernen");
        assert!(
            stored
                .image
                .unwrap()
                .starts_with(&format!("/api/images/{}-og.jpg?v=", bookmark.id))
        );
        assert_eq!(stored.icon, None);

        // Eigener Titel wird vom Abruf nicht überschrieben.
        let update = BookmarkUpdate {
            url: None,
            title: Some("Mein Titel"),
            place: Some(Place::folder(None)),
            favorite: None,
        };
        let outcome = update_bookmark(&conn, u, bookmark.id, update).unwrap();
        assert!(!outcome.refetch && !outcome.url_changed);
        let updated = outcome.bookmark;
        assert_eq!(
            (updated.title.as_str(), updated.folder_id),
            ("Mein Titel", None)
        );
        store_fetch_result(&conn, bookmark.id, &bookmark.url, &result).unwrap();
        assert_eq!(
            get_bookmark(&conn, u, bookmark.id).unwrap().title,
            "Mein Titel"
        );

        // Neue URL: neu abrufen; ein alter Abruf für die alte URL wird verworfen.
        let update = BookmarkUpdate {
            url: Some("https://doc.rust-lang.org"),
            ..Default::default()
        };
        let outcome = update_bookmark(&conn, u, bookmark.id, update).unwrap();
        assert!(outcome.refetch && outcome.url_changed);
        assert_eq!(outcome.bookmark.meta_status, MetaStatus::Pending);
        // Das Bild der alten URL gehört nicht mehr dazu.
        assert_eq!(outcome.bookmark.image, None);
        assert!(!store_fetch_result(&conn, bookmark.id, &bookmark.url, &result).unwrap());

        // Versuche werden gezählt; nach zu vielen gilt der Abruf als fehlgeschlagen.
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
    fn ordner_verschieben_und_loeschen() {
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

        // Keine Kreise.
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

        // B löschen, Inhalt nach oben: C und das Bookmark landen in A.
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

        // A mit Inhalt löschen: alles weg.
        let mut deleted = delete_folder(&mut conn, u, a.id, DeleteContents::Delete).unwrap();
        deleted.sort();
        assert_eq!(deleted, vec![in_b.id, in_c.id]);
        assert_eq!(get_folder(&conn, u, c.id), Err(LibraryError::NotFound));
        assert_eq!(get_bookmark(&conn, u, in_c.id), Err(LibraryError::NotFound));
        assert!(load(&conn, u).unwrap().bookmarks.is_empty());
    }

    /// Namen der Ordner einer Ebene in geladener Reihenfolge.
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
    fn ordner_tiefe_begrenzt() {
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
            create_folder(&conn, u, "zu tief", Place::folder(Some(deepest))),
            Err(LibraryError::Invalid(_))
        ));

        // Ein Ordner mit Unterordner passt nicht unter die vorletzte Ebene.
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
            // Y käme unter die tiefste Ebene.
            merge_folders(&mut conn, u, deepest, &[top]),
            Err(LibraryError::Invalid(_))
        ));
        // Eine Ebene höher geht es.
        let change = FolderUpdate {
            parent: Some(Place::folder(Some(chain[MAX_FOLDER_LEVELS - 3]))),
            ..Default::default()
        };
        update_folder(&conn, u, top, change).unwrap();
    }

    #[test]
    fn ordner_sortieren() {
        let mut conn = open_test();
        let u = add(&conn, "anna");
        // Bestehende Ordner (Position 0) nach Namen, neue ans Ende.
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

        // Fehlende Ordner kommen danach, ein neuer ans Ende.
        let order = ids(&["A", "B"], &conn);
        order_folders(&mut conn, u, Place::folder(None), &order).unwrap();
        assert_eq!(level(&conn, u, None), ["A", "B", "C"]);
        create_folder(&conn, u, "0", Place::folder(None)).unwrap();
        assert_eq!(level(&conn, u, None), ["A", "B", "C", "0"]);

        // In eine andere Ebene an eine bestimmte Stelle ziehen.
        let x = create_folder(&conn, u, "X", Place::folder(Some(b.id))).unwrap();
        let y = create_folder(&conn, u, "Y", Place::folder(Some(b.id))).unwrap();
        let a = ids(&["A"], &conn)[0];
        order_folders(&mut conn, u, Place::folder(Some(b.id)), &[x.id, a, y.id]).unwrap();
        assert_eq!(level(&conn, u, Some(b.id)), ["X", "A", "Y"]);
        assert_eq!(level(&conn, u, None), ["B", "C", "0"]);

        // Verschieben per Bearbeiten hängt ans Ende.
        let change = FolderUpdate {
            parent: Some(Place::folder(None)),
            ..Default::default()
        };
        update_folder(&conn, u, x.id, change).unwrap();
        assert_eq!(level(&conn, u, None), ["B", "C", "0", "X"]);

        // Kein Kreis, keine Doppelten, nichts Leeres; bei Fehler bleibt alles.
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
    fn ordner_symbol_und_favorit() {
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
        // Nur markiert: Bildadressen bleiben gleich.
        assert_eq!(updated.updated_at, bookmark.updated_at);
    }

    #[test]
    fn mehrere_bookmarks_aendern() {
        let mut conn = open_test();
        let u = add(&conn, "anna");
        let folder = create_folder(&conn, u, "Ziel", Place::folder(None)).unwrap();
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

        // Unbekannter Zielordner: nichts ändert sich.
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
    fn mehrere_ordner_loeschen() {
        let mut conn = open_test();
        let u = add(&conn, "anna");
        // Oben > A > B, beide A und B ausgewählt.
        let top = create_folder(&conn, u, "Oben", Place::folder(None)).unwrap();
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

        // Nach oben: Inhalt beider landet in „Oben“.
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

        // Mitlöschen, auch wenn ein Ordner im anderen liegt.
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
    fn ordner_zusammenfuehren() {
        let mut conn = open_test();
        let u = add(&conn, "anna");
        let target = create_folder(&conn, u, "Ziel", Place::folder(None)).unwrap();
        let docs = create_folder(&conn, u, "Doku", Place::folder(Some(target.id))).unwrap();
        let x = create_folder(&conn, u, "X", Place::folder(None)).unwrap();
        let x_docs = create_folder(&conn, u, "Doku", Place::folder(Some(x.id))).unwrap();
        let x_other = create_folder(&conn, u, "Anderes", Place::folder(Some(x.id))).unwrap();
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

        // Ziel in einer Quelle oder selbst Quelle: abgelehnt.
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

        // Y liegt in X und ist auch Quelle.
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
        // Gleichnamiger Unterordner wurde zusammengeführt.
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
    fn benutzer_sehen_und_aendern_nichts_fremdes() {
        let mut conn = open_test();
        let anna = add(&conn, "anna");
        let ben = add(&conn, "ben");
        let folder = create_folder(&conn, anna, "Privat", Place::default()).unwrap();
        let bookmark = create_bookmark(
            &conn,
            anna,
            "https://geheim.example",
            None,
            Place::folder(Some(folder.id)),
        )
        .unwrap();

        // Ben sieht nichts und bekommt überall „nicht gefunden“.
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
            name: Some("Übernommen"),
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
        // Nicht in fremde Ordner anlegen oder verschieben.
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
            "fremde Quellen werden übersprungen"
        );
        assert_eq!(
            merge_folders(&mut conn, ben, folder.id, &[ben_folder.id]),
            Err(LibraryError::NotFound)
        );

        // Sammelaktionen und Ordner-Löschen überspringen fremde IDs.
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

        // Bei Anna ist alles unverändert.
        let library = load(&conn, anna).unwrap();
        assert_eq!(library.folders.len(), 1);
        assert_eq!(library.folders[0].name, "Privat");
        assert_eq!(library.bookmarks.len(), 1);
        assert!(!library.bookmarks[0].favorite);
    }

    #[test]
    fn import_nur_im_eigenen_bereich() {
        let mut conn = open_test();
        let anna = add(&conn, "anna");
        let ben = add(&conn, "ben");
        create_bookmark(&conn, anna, "https://beide.example", None, Place::default()).unwrap();
        create_folder(&conn, anna, "Ordner", Place::default()).unwrap();
        let file =
            "<DL><DT><H3>Ordner</H3><DL><DT><A HREF=\"https://beide.example\">x</A></DL></DL>";
        let (root, dropped) = crate::netscape::parse(file).unwrap();
        // Annas gleiche URL und gleichnamiger Ordner zählen für Ben nicht.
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
    fn gruppen_bereich_und_verschieben() {
        let mut conn = open_test();
        let anna = add(&conn, "anna");
        let ben = add(&conn, "ben");
        let group = crate::groups::create(&conn, anna, "Familie").unwrap();
        crate::groups::invite(&conn, anna, group.id, "ben").unwrap();
        crate::groups::accept(&conn, ben, group.id).unwrap();

        // Anna legt in der Gruppe an, Ben sieht und ändert es.
        let shared = create_folder(&conn, anna, "Reisen", in_group(group.id, None)).unwrap();
        assert_eq!(shared.group_id, Some(group.id));
        let link = create_bookmark(
            &conn,
            anna,
            "https://reise.example",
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
        // Ordner der Gruppe mit falscher Gruppen-ID: abgelehnt.
        let mixed = Place {
            folder_id: Some(shared.id),
            group_id: Some(group.id + 1),
        };
        assert!(matches!(
            create_bookmark(&conn, ben, "https://x.example", None, mixed),
            Err(LibraryError::Invalid(_))
        ));

        // Favoriten gelten pro Benutzer.
        let favorite = BookmarkUpdate {
            favorite: Some(true),
            ..Default::default()
        };
        update_bookmark(&conn, ben, link.id, favorite).unwrap();
        assert!(get_bookmark(&conn, ben, link.id).unwrap().favorite);
        assert!(!get_bookmark(&conn, anna, link.id).unwrap().favorite);

        // Annas eigener Ordner mit Unterordner und Bookmark wandert in die Gruppe.
        let own = create_folder(&conn, anna, "Eigen", Place::default()).unwrap();
        let sub = create_folder(&conn, anna, "Unter", Place::folder(Some(own.id))).unwrap();
        let own_link = create_bookmark(
            &conn,
            anna,
            "https://eigen.example",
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

        // Ben holt das Bookmark zu sich: Anna sieht es nicht mehr.
        let to_ben = BookmarkUpdate {
            place: Some(Place::default()),
            ..Default::default()
        };
        update_bookmark(&conn, ben, own_link.id, to_ben).unwrap();
        assert_eq!(
            get_bookmark(&conn, anna, own_link.id),
            Err(LibraryError::NotFound)
        );
        // Bens Favorit am Gruppen-Bookmark bleibt, wenn es Ben weiterhin gehört.
        let to_ben = BulkAction::Move(Place::default());
        bulk_bookmarks(&mut conn, ben, &[link.id], to_ben).unwrap();
        assert!(get_bookmark(&conn, ben, link.id).unwrap().favorite);
        assert_eq!(
            get_bookmark(&conn, anna, link.id),
            Err(LibraryError::NotFound)
        );

        // Zusammenführen nur innerhalb eines Bereichs.
        let anna_own = create_folder(&conn, anna, "Noch eigen", Place::default()).unwrap();
        assert!(matches!(
            merge_folders(&mut conn, anna, shared.id, &[anna_own.id]),
            Err(LibraryError::Invalid(_))
        ));

        // Sortieren der Gruppenebene mit einem Ordner aus Annas Bereich holt ihn in die Gruppe.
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
        assert_eq!(groups_top, ["Noch eigen", "Reisen", "Eigen"]);
    }
}
