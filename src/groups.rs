//! Groups: shared spaces without an owner. Every member may do everything,
//! including inviting more users. When the last member leaves the group, it
//! is deleted with all its folders and bookmarks.
//!
//! Invitations are silent: the inviter never learns whether the name exists,
//! or whether the invitation is open, accepted or declined.

use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;

use crate::{
    db::now_secs,
    library::{LibraryError, Result, clean_name, invalid, prune_favorites},
    users::normalize_username,
};

/// Maximum number of open invitations per recipient (protects against spam).
/// Further ones are silently dropped.
pub const MAX_PENDING_INVITES: i64 = 20;

#[derive(Debug, Clone, Serialize, PartialEq)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct GroupInfo {
    #[cfg_attr(test, ts(type = "number"))]
    pub id: i64,
    pub name: String,
    /// Usernames of the members, alphabetical.
    pub members: Vec<String>,
    #[cfg_attr(test, ts(type = "number"))]
    pub created_at: i64,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct Invite {
    #[cfg_attr(test, ts(type = "number"))]
    pub group_id: i64,
    pub group_name: String,
    /// Who invited (`None` if that account has since been deleted).
    pub invited_by: Option<String>,
    #[cfg_attr(test, ts(type = "number"))]
    pub created_at: i64,
}

pub fn is_member(conn: &Connection, user: i64, group: i64) -> rusqlite::Result<bool> {
    conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM group_members WHERE group_id = ?1 AND user_id = ?2)",
        params![group, user],
        |row| row.get(0),
    )
}

fn ensure_member(conn: &Connection, user: i64, group: i64) -> Result<()> {
    if is_member(conn, user, group)? {
        Ok(())
    } else {
        Err(LibraryError::NotFound)
    }
}

fn clean_group_name(input: &str) -> Result<String> {
    clean_name(input).ok_or_else(|| invalid("Please enter a group name"))
}

fn members(conn: &Connection, group: i64) -> rusqlite::Result<Vec<String>> {
    conn.prepare(
        "SELECT u.username FROM group_members m JOIN users u ON u.id = m.user_id
         WHERE m.group_id = ?1 ORDER BY u.username",
    )?
    .query_map(params![group], |row| row.get(0))?
    .collect()
}

/// The group, provided `user` is a member.
pub fn get(conn: &Connection, user: i64, group: i64) -> Result<GroupInfo> {
    ensure_member(conn, user, group)?;
    let (name, created_at): (String, i64) = conn
        .query_row(
            "SELECT name, created_at FROM groups WHERE id = ?1",
            params![group],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?
        .ok_or(LibraryError::NotFound)?;
    Ok(GroupInfo {
        id: group,
        name,
        members: members(conn, group)?,
        created_at,
    })
}

/// Groups of the user, sorted by name.
pub fn list(conn: &Connection, user: i64) -> rusqlite::Result<Vec<GroupInfo>> {
    let rows: Vec<(i64, String, i64)> = conn
        .prepare(
            "SELECT g.id, g.name, g.created_at FROM groups g
             JOIN group_members m ON m.group_id = g.id
             WHERE m.user_id = ?1 ORDER BY g.name COLLATE NOCASE, g.id",
        )?
        .query_map(params![user], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        })?
        .collect::<rusqlite::Result<_>>()?;
    rows.into_iter()
        .map(|(id, name, created_at)| {
            Ok(GroupInfo {
                id,
                name,
                members: members(conn, id)?,
                created_at,
            })
        })
        .collect()
}

/// Open invitations to the user.
pub fn invites(conn: &Connection, user: i64) -> rusqlite::Result<Vec<Invite>> {
    conn.prepare(
        "SELECT i.group_id, g.name, u.username, i.created_at FROM group_invites i
         JOIN groups g ON g.id = i.group_id
         LEFT JOIN users u ON u.id = i.invited_by
         WHERE i.user_id = ?1 ORDER BY i.created_at, i.group_id",
    )?
    .query_map(params![user], |row| {
        Ok(Invite {
            group_id: row.get(0)?,
            group_name: row.get(1)?,
            invited_by: row.get(2)?,
            created_at: row.get(3)?,
        })
    })?
    .collect()
}

/// Creates a group; the user is its first member.
pub fn create(conn: &Connection, user: i64, name: &str) -> Result<GroupInfo> {
    let name = clean_group_name(name)?;
    let now = now_secs();
    conn.execute(
        "INSERT INTO groups (name, created_at) VALUES (?1, ?2)",
        params![name, now],
    )?;
    let id = conn.last_insert_rowid();
    conn.execute(
        "INSERT INTO group_members (group_id, user_id, joined_at) VALUES (?1, ?2, ?3)",
        params![id, user, now],
    )?;
    get(conn, user, id)
}

/// Renames a group (every member may do this).
pub fn rename(conn: &Connection, user: i64, group: i64, name: &str) -> Result<GroupInfo> {
    ensure_member(conn, user, group)?;
    let name = clean_group_name(name)?;
    conn.execute(
        "UPDATE groups SET name = ?2 WHERE id = ?1",
        params![group, name],
    )?;
    get(conn, user, group)
}

/// Invites a user. From the caller's point of view this always succeeds (as
/// long as they are a member): unknown names, members, duplicate invitations
/// and invitations above the limit are silently skipped.
pub fn invite(conn: &Connection, user: i64, group: i64, username: &str) -> Result<()> {
    ensure_member(conn, user, group)?;
    let username = normalize_username(username);
    if username.is_empty() || username.len() > crate::users::MAX_USERNAME {
        return Err(invalid("Please enter a username"));
    }
    let Some(target) = crate::users::find_id(conn, &username)? else {
        return Ok(());
    };
    if is_member(conn, target, group)? {
        return Ok(());
    }
    let pending: i64 = conn.query_row(
        "SELECT COUNT(*) FROM group_invites WHERE user_id = ?1",
        params![target],
        |row| row.get(0),
    )?;
    if pending >= MAX_PENDING_INVITES {
        return Ok(());
    }
    conn.execute(
        "INSERT OR IGNORE INTO group_invites (group_id, user_id, invited_by, created_at)
         VALUES (?1, ?2, ?3, ?4)",
        params![group, target, user, now_secs()],
    )?;
    Ok(())
}

/// Accepts an invitation. Without an invitation: `NotFound`.
pub fn accept(conn: &Connection, user: i64, group: i64) -> Result<GroupInfo> {
    let removed = conn.execute(
        "DELETE FROM group_invites WHERE group_id = ?1 AND user_id = ?2",
        params![group, user],
    )?;
    if removed == 0 {
        return Err(LibraryError::NotFound);
    }
    conn.execute(
        "INSERT OR IGNORE INTO group_members (group_id, user_id, joined_at) VALUES (?1, ?2, ?3)",
        params![group, user, now_secs()],
    )?;
    get(conn, user, group)
}

/// Declines an invitation. Silent: no trace remains, and the response is
/// always the same, even without an invitation.
pub fn decline(conn: &Connection, user: i64, group: i64) -> Result<()> {
    conn.execute(
        "DELETE FROM group_invites WHERE group_id = ?1 AND user_id = ?2",
        params![group, user],
    )?;
    Ok(())
}

#[derive(Debug, Default, PartialEq)]
pub struct LeaveOutcome {
    /// The group had no members left and was deleted.
    pub group_deleted: bool,
    /// Deleted bookmarks (for the image files).
    pub deleted_bookmarks: Vec<i64>,
}

/// Leaves a group in a transaction.
pub fn leave(conn: &mut Connection, user: i64, group: i64) -> Result<LeaveOutcome> {
    let tx = conn.transaction()?;
    let outcome = leave_in(&tx, user, group)?;
    tx.commit()?;
    Ok(outcome)
}

/// Leaves a group (inside a running transaction). If the user was the
/// last member, the group is deleted with all its content.
pub(crate) fn leave_in(tx: &Connection, user: i64, group: i64) -> Result<LeaveOutcome> {
    ensure_member(tx, user, group)?;
    tx.execute(
        "DELETE FROM group_members WHERE group_id = ?1 AND user_id = ?2",
        params![group, user],
    )?;
    let remaining: i64 = tx.query_row(
        "SELECT COUNT(*) FROM group_members WHERE group_id = ?1",
        params![group],
        |row| row.get(0),
    )?;
    if remaining > 0 {
        // Favorites on bookmarks of the group no longer apply.
        prune_favorites(tx)?;
        return Ok(LeaveOutcome::default());
    }
    let deleted_bookmarks: Vec<i64> = tx
        .prepare("SELECT id FROM bookmarks WHERE group_id = ?1")?
        .query_map(params![group], |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    // ON DELETE CASCADE: folders, bookmarks, favorites on them, invitations.
    tx.execute("DELETE FROM groups WHERE id = ?1", params![group])?;
    Ok(LeaveOutcome {
        group_deleted: true,
        deleted_bookmarks,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        db::open_test,
        library::{self, BookmarkUpdate, Place},
        users::tests::add,
    };

    fn in_group(group: i64) -> Place {
        Place {
            folder_id: None,
            group_id: Some(group),
        }
    }

    #[test]
    fn create_invite_accept() {
        let conn = open_test();
        let anna = add(&conn, "anna");
        let ben = add(&conn, "ben");
        let group = create(&conn, anna, "  Family ").unwrap();
        assert_eq!(group.name, "Family");
        assert_eq!(group.members, vec!["anna".to_string()]);
        assert!(matches!(
            create(&conn, anna, "  "),
            Err(LibraryError::Invalid(_))
        ));

        // Ben does not see the group before accepting.
        assert_eq!(get(&conn, ben, group.id), Err(LibraryError::NotFound));
        assert!(list(&conn, ben).unwrap().is_empty());

        // An uppercase name hits the same user.
        invite(&conn, anna, group.id, " BEN ").unwrap();
        let open = invites(&conn, ben).unwrap();
        assert_eq!(open.len(), 1);
        assert_eq!(open[0].group_name, "Family");
        assert_eq!(open[0].invited_by.as_deref(), Some("anna"));

        let joined = accept(&conn, ben, group.id).unwrap();
        assert_eq!(joined.members, vec!["anna".to_string(), "ben".to_string()]);
        assert!(invites(&conn, ben).unwrap().is_empty());
        // No joining without a (further) invitation.
        assert_eq!(accept(&conn, ben, group.id), Err(LibraryError::NotFound));

        // Every member may rename and invite.
        assert_eq!(
            rename(&conn, ben, group.id, "Family B").unwrap().name,
            "Family B"
        );
        let carla = add(&conn, "carla");
        invite(&conn, ben, group.id, "carla").unwrap();
        assert_eq!(invites(&conn, carla).unwrap().len(), 1);
    }

    #[test]
    fn non_members_may_do_nothing() {
        let conn = open_test();
        let anna = add(&conn, "anna");
        let mallory = add(&conn, "mallory");
        let group = create(&conn, anna, "Private").unwrap();
        assert_eq!(
            invite(&conn, mallory, group.id, "mallory"),
            Err(LibraryError::NotFound)
        );
        assert_eq!(
            rename(&conn, mallory, group.id, "x"),
            Err(LibraryError::NotFound)
        );
        assert_eq!(
            accept(&conn, mallory, group.id),
            Err(LibraryError::NotFound)
        );
        let mut conn = conn;
        assert_eq!(
            leave(&mut conn, mallory, group.id),
            Err(LibraryError::NotFound)
        );
        // Also through the library: no creating in foreign groups.
        assert!(matches!(
            library::create_bookmark(
                &conn,
                mallory,
                "https://x.example",
                None,
                in_group(group.id)
            ),
            Err(LibraryError::Invalid(_))
        ));
        assert!(matches!(
            library::create_folder(&conn, mallory, "x", in_group(group.id)),
            Err(LibraryError::Invalid(_))
        ));
    }

    #[test]
    fn invitations_are_silent() {
        let conn = open_test();
        let anna = add(&conn, "anna");
        let ben = add(&conn, "ben");
        let group = create(&conn, anna, "G").unwrap();
        // Unknown name, the member themself, duplicate: always the same response.
        assert_eq!(invite(&conn, anna, group.id, "does-not-exist"), Ok(()));
        assert_eq!(invite(&conn, anna, group.id, "anna"), Ok(()));
        assert_eq!(invite(&conn, anna, group.id, "ben"), Ok(()));
        assert_eq!(invite(&conn, anna, group.id, "ben"), Ok(()));
        assert_eq!(invites(&conn, ben).unwrap().len(), 1);
        assert!(invites(&conn, anna).unwrap().is_empty());

        // Declining leaves no trace; Anna only sees the members.
        decline(&conn, ben, group.id).unwrap();
        decline(&conn, ben, group.id).unwrap();
        assert!(invites(&conn, ben).unwrap().is_empty());
        let count: i64 = conn
            .query_row("SELECT COUNT(*) FROM group_invites", [], |r| r.get(0))
            .unwrap();
        assert_eq!(count, 0);
        assert_eq!(
            get(&conn, anna, group.id).unwrap().members,
            vec!["anna".to_string()]
        );
        // After declining, the user can be invited again.
        invite(&conn, anna, group.id, "ben").unwrap();
        assert_eq!(invites(&conn, ben).unwrap().len(), 1);
    }

    #[test]
    fn limit_of_open_invitations() {
        let conn = open_test();
        let ben = add(&conn, "ben");
        let anna = add(&conn, "anna");
        for i in 0..MAX_PENDING_INVITES + 5 {
            let group = create(&conn, anna, &format!("G{i}")).unwrap();
            assert_eq!(invite(&conn, anna, group.id, "ben"), Ok(()));
        }
        assert_eq!(
            invites(&conn, ben).unwrap().len() as i64,
            MAX_PENDING_INVITES
        );
    }

    #[test]
    fn leaving_and_last_member_deletes_everything() {
        let mut conn = open_test();
        let anna = add(&conn, "anna");
        let ben = add(&conn, "ben");
        let carla = add(&conn, "carla");
        let group = create(&conn, anna, "G").unwrap();
        invite(&conn, anna, group.id, "ben").unwrap();
        accept(&conn, ben, group.id).unwrap();
        invite(&conn, anna, group.id, "carla").unwrap();

        let folder = library::create_folder(&conn, ben, "Folder", in_group(group.id)).unwrap();
        let bookmark = library::create_bookmark(
            &conn,
            ben,
            "https://g.example",
            None,
            Place::folder(Some(folder.id)),
        )
        .unwrap();
        // Ben marks the group bookmark as a favorite.
        let favorite = BookmarkUpdate {
            favorite: Some(true),
            ..Default::default()
        };
        library::update_bookmark(&conn, ben, bookmark.id, favorite).unwrap();

        // Ben leaves: the group stays, Anna's view is unchanged, Ben's favorite is gone.
        let outcome = leave(&mut conn, ben, group.id).unwrap();
        assert_eq!(outcome, LeaveOutcome::default());
        assert!(library::load(&conn, ben).unwrap().bookmarks.is_empty());
        assert_eq!(
            library::get_bookmark(&conn, ben, bookmark.id),
            Err(LibraryError::NotFound)
        );
        let favorites: i64 = conn
            .query_row("SELECT COUNT(*) FROM favorites", [], |r| r.get(0))
            .unwrap();
        assert_eq!(favorites, 0);
        assert_eq!(library::load(&conn, anna).unwrap().bookmarks.len(), 1);

        // Anna leaves last: everything is gone, including Carla's open invitation.
        let outcome = leave(&mut conn, anna, group.id).unwrap();
        assert!(outcome.group_deleted);
        assert_eq!(outcome.deleted_bookmarks, vec![bookmark.id]);
        let one = |sql: &str| -> i64 { conn.query_row(sql, [], |r| r.get(0)).unwrap() };
        assert_eq!(one("SELECT COUNT(*) FROM groups"), 0);
        assert_eq!(one("SELECT COUNT(*) FROM folders"), 0);
        assert_eq!(one("SELECT COUNT(*) FROM bookmarks"), 0);
        assert!(invites(&conn, carla).unwrap().is_empty());
        assert_eq!(accept(&conn, carla, group.id), Err(LibraryError::NotFound));
    }
}
