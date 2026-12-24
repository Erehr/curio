//! Edits made of items while their library couldn't be reached. The device makes them in a database of its own (`remote::overlay`) with `make`, and the library takes them over with `arrive` once it is there again.
//! A value of an item is changed only where the library still has what the person saw; tags and folders come and go without asking. What was read of an item has rules of its own (`library::reading`).

use rusqlite::OptionalExtension;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::core::db::Db;
use crate::core::library::changes::Changed;
use crate::core::library::edits::{self, FolderArgs};
use crate::core::library::reading;
use crate::core::model::AssetId;

type R<T> = Result<T, String>;

/// Begins the keys of values that are fields.
pub(crate) const FIELD: &str = "fields.";
/// The other values, as `item.update` calls them.
pub(crate) const VALUES: [&str; 6] = ["name", "annotation", "url", "rating", "favorite", "explicit"];

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "what", rename_all = "camelCase")]
pub(crate) enum Edit {
    /// One of `VALUES` or a field. `made` is what it was once it was set, and `seen` what it may be in the library: what it was before on the device, and each one sent since, whose answer may have got lost. `field` is the stable id of a field somebody made: another may have its key by now.
    Set { key: String, value: Value, made: Value, seen: Vec<Value>, #[serde(default, skip_serializing_if = "Option::is_none")] field: Option<String> },
    /// `uid` is that of a tag the library had: it may have another name by now, and another tag this one.
    Tag { name: String, on: bool, #[serde(default, skip_serializing_if = "Option::is_none")] uid: Option<String> },
    Folder { uid: String, name: String, on: bool },
}

impl Edit {
    /// Two edits of an item with the same name are about the same thing, so only the later one counts.
    pub(crate) fn name(&self) -> String {
        match self {
            Edit::Set { key, .. } => key.clone(),
            Edit::Tag { name, uid, .. } => format!("tag {}", uid.clone().unwrap_or_else(|| name.to_lowercase())),
            Edit::Folder { uid, .. } => format!("folder {uid}"),
        }
    }

    /// This edit where `before`, one of the same name, hasn't been taken over for certain. `sent`: it may have been.
    pub(crate) fn after(self, before: Edit, sent: bool) -> Edit {
        match (self, before) {
            (Edit::Set { key, value, made, field, .. }, Edit::Set { made: was, mut seen, .. }) => {
                if sent && !seen.contains(&was) {
                    seen.push(was);
                }
                Edit::Set { key, value, made, seen, field }
            }
            (edit, _) => edit,
        }
    }
}

/// What came of an edit in the library.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "camelCase")]
pub(crate) enum Outcome {
    /// It is as the person wanted it, now or already.
    Made,
    /// It was changed there too.
    Changed { theirs: Value },
    /// There is no such item any more.
    Gone,
    /// There is no such folder any more.
    NoFolder,
    /// There is no such field any more, though another may have its key.
    NoField,
    /// It belongs to another item now, whose values aren't what the person saw.
    Grouped { name: String },
    /// The library can't do it.
    Refused { why: String },
}

/// A value of an item, in the one form it is compared in.
pub(crate) fn value_of(db: &Db, id: AssetId, key: &str) -> R<Value> {
    if let Some(field) = key.strip_prefix(FIELD) {
        let mut all = reading::values(db, id, field)?;
        all.sort();
        return Ok(json!(all));
    }
    let column = match key {
        "url" => "source_url",
        key if VALUES.contains(&key) => key,
        other => return Err(format!("unknown property {other}")),
    };
    let value = db.conn.query_row(&format!("SELECT {column} FROM assets WHERE id = ?"), [id], |r| {
        Ok(match key {
            "rating" => json!(r.get::<_, i64>(0)?),
            "favorite" | "explicit" => json!(r.get::<_, bool>(0)?),
            _ => json!(r.get::<_, String>(0)?),
        })
    });
    value.map_err(|e| e.to_string())
}

fn folder_named(db: &Db, uid: &str) -> R<Option<i64>> {
    db.conn.query_row("SELECT id FROM folders WHERE uid = uid_bytes(?)", [uid], |r| r.get(0)).optional().map_err(|e| e.to_string())
}

/// The row and the name of a tag by its stable id.
fn tag_known(db: &Db, uid: &str) -> R<Option<(i64, String)>> {
    db.conn.query_row("SELECT id, name FROM tags WHERE uid = uid_bytes(?)", [uid], |r| Ok((r.get(0)?, r.get(1)?))).optional().map_err(|e| e.to_string())
}

/// The stable id of the field `key`, for one a person made. One of a plugin or a reader is known by its key, whenever it was made anew.
pub(crate) fn field_known(db: &Db, key: &str) -> R<Option<String>> {
    db.conn.query_row("SELECT uid_text(uid) FROM fields WHERE key = ? AND owner = 'user'", [key], |r| r.get(0)).optional().map_err(|e| e.to_string())
}

/// Makes an edit, whatever is there.
pub(crate) fn make(db: &Db, id: AssetId, edit: &Edit) -> R<Changed> {
    let ids = [id];
    match edit {
        Edit::Set { key, value, .. } => match (key.as_str(), value) {
            ("rating", v) => edits::set_rating(db, &ids, v.as_i64().ok_or("rating")?),
            ("favorite", v) => edits::set_favorite(db, &ids, v.as_bool().ok_or("favorite")?),
            ("explicit", v) => edits::set_explicit(db, &ids, v.as_bool().ok_or("explicit")?),
            (key, v) => match key.strip_prefix(FIELD) {
                Some(field) => edits::set_field(db, &ids, field, v),
                None => edits::set_text(db, &ids, key, v.as_str().ok_or("text")?),
            },
        },
        Edit::Tag { name, on: true, uid } => {
            let now = uid.as_deref().map(|uid| tag_known(db, uid)).transpose()?.flatten().map(|t| t.1);
            edits::add_tags(db, &ids, &[now.unwrap_or_else(|| name.clone())])
        }
        Edit::Tag { name, on: false, uid } => {
            let tag = match uid {
                Some(uid) => tag_known(db, uid)?.map(|t| t.0),
                None => db.tag_id(name),
            };
            tag.map_or(Ok(Changed::default()), |tag| edits::remove_tags(db, &ids, &[tag]))
        }
        Edit::Folder { uid, on, .. } => {
            let folder = folder_named(db, uid)?.ok_or("This folder no longer exists")?;
            edits::folder_op(db, if *on { "add" } else { "unadd" }, FolderArgs { id: Some(folder), ids: ids.to_vec(), ..Default::default() })
        }
    }
}

/// Takes over an edit another device made of the item `uid`.
pub(crate) fn arrive(db: &mut Db, uid: &str, edit: &Edit) -> R<(Outcome, Changed)> {
    let Some(id) = db.asset_by_uid(uid) else { return Ok((Outcome::Gone, Changed::default())) };
    let nothing = |outcome| Ok((outcome, Changed::default()));
    // an edit of a grouped file is one of its item, which isn't the one the person edited
    let item = db.conn.query_row("SELECT i.name FROM assets a JOIN assets i ON i.id = a.part_of WHERE a.id = ?", [id], |r| r.get(0)).optional().map_err(|e| e.to_string())?;
    if let Some(name) = item {
        return nothing(Outcome::Grouped { name });
    }
    match edit {
        Edit::Set { key, field: Some(uid), .. } if key.strip_prefix(FIELD).map(|k| field_known(db, k)).transpose()?.flatten().as_ref() != Some(uid) => return nothing(Outcome::NoField),
        Edit::Set { key, made, seen, .. } => {
            let now = value_of(db, id, key)?;
            if now == *made {
                return nothing(Outcome::Made);
            }
            if !seen.contains(&now) {
                return nothing(Outcome::Changed { theirs: now });
            }
        }
        Edit::Folder { uid, on, .. } if folder_named(db, uid)?.is_none() => return nothing(if *on { Outcome::NoFolder } else { Outcome::Made }),
        _ => {}
    }
    // half an edit is none
    match db.in_tx(|db| make(db, id, edit)) {
        Ok(changed) => Ok((Outcome::Made, changed)),
        Err(why) => nothing(Outcome::Refused { why }),
    }
}
