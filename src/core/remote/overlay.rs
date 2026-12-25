//! What a window shows of a library that can't be reached once something was edited here: a database of this device's own, made of the copy (`replica`) with the edits that wait in the outbox. The copy itself is never written.
//! It is made when it is needed and thrown away once a copy has the edits, so nothing is lost with it.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use rusqlite::{params, OptionalExtension};
use serde_json::Value;

use crate::core::db::{row_ids, CopyFiles, Db};
use crate::core::library::changes::Changed;
use crate::core::library::offline::{self, Edit, FIELD, VALUES};
use crate::core::library::{reading, Openings};
use crate::core::model::AssetId;
use crate::core::remote::network::Place;
use crate::core::remote::outbox::{self, Edited};
use crate::core::remote::replica::{Opened, Replica, SPARE_SPACE};
use crate::core::system::{filesystem, logging};

type R<T> = Result<T, String>;

const NAMED: &str = "overlay-";
const NO_SPACE: &str = "This device doesn't have enough free space to change the copy.";

pub(super) struct Overlay {
    /// The database of the copy it was made of.
    pub(super) base: PathBuf,
    pub(super) path: PathBuf,
    pub(super) files: Arc<CopyFiles>,
    /// How far that copy had come.
    opened: String,
    /// The edits it has (`outbox::mark`).
    mark: (i64, i64),
    db: Db,
    // last, as Windows doesn't remove a file that is open
    _file: Made,
}

struct Made(PathBuf);

impl Drop for Made {
    fn drop(&mut self) {
        // what still reads it keeps it until the next one is made
        remove(&self.0);
    }
}

fn remove(db: &Path) {
    for side in ["", "-wal", "-shm"] {
        let mut name = db.as_os_str().to_os_string();
        name.push(side);
        let _ = std::fs::remove_file(name);
    }
}

impl Overlay {
    /// Makes it of the copy as it is now, with the edits that one from `current` lacks.
    pub(super) fn of(copy: &Replica, now: &Opened, current: i64) -> R<Overlay> {
        let folder = copy.dir.parent().unwrap_or(&copy.dir);
        // of a process that ended without a word
        for e in std::fs::read_dir(folder).into_iter().flatten().flatten().filter(|e| e.file_name().to_string_lossy().starts_with(NAMED) && e.file_name().to_string_lossy().ends_with(".db")) {
            remove(&e.path());
        }
        let size = std::fs::metadata(&now.db).map_err(|e| e.to_string())?.len();
        if filesystem::free_space(folder).is_some_and(|free| free < size + SPARE_SPACE) {
            return Err(NO_SPACE.into());
        }
        let path = folder.join(format!("{NAMED}{:016x}.db", fastrand::u64(..)));
        let made = Made(path.clone());
        std::fs::copy(&now.db, &path).map_err(|e| e.to_string())?;
        let files = Arc::new(CopyFiles { dir: copy.files(), _reading: None, edited: true });
        let db = Db::open_overlay(&path, files.clone())?;
        let opened = Openings::noted(&db).seen(&db).unwrap_or_default();
        let mut overlay = Overlay { base: now.db.clone(), path, files, opened, mark: outbox::mark(&copy.place, current)?, db, _file: made };
        for (item, edit) in outbox::missing(&copy.place, current)? {
            let Some(id) = overlay.db.asset_by_uid(&item) else { continue };
            // the library decides about it
            if let Err(e) = overlay.db.in_tx(|db| made_in(db, id, &edit)) {
                logging::warn(&format!("a change made offline can't be shown: {e}"));
            }
        }
        Ok(overlay)
    }

    /// Whether it still shows what waits to be sent: the library may have taken some of it, or refused it, without the copy changing.
    pub(super) fn holds(&self, place: &Place, current: i64) -> bool {
        outbox::mark(place, current).is_ok_and(|m| m == self.mark)
    }

    /// Makes these edits here and notes them for the library.
    pub(super) fn edit(&mut self, place: &Place, current: i64, ids: &[AssetId], wanted: &[Wanted]) -> R<Changed> {
        let opened = self.opened.clone();
        let changed = self.db.in_tx(|db| {
            let mut all = Changed::default();
            let mut noted = vec![];
            // a file grouped into an item stands for its item
            let ids = db.items_of(ids)?;
            for (id, uid) in db.uids(&ids)? {
                for w in wanted {
                    let before = if let Wanted::Set(key, _) = w { Some(offline::value_of(db, id, key)?) } else { None };
                    let mut edit = w.as_edit(db, before)?;
                    all = all.and(made_in(db, id, &edit)?);
                    if let Edit::Set { key, made, .. } = &mut edit {
                        *made = offline::value_of(db, id, key)?;
                    }
                    let label = db.conn.query_row("SELECT name FROM assets WHERE id = ?", [id], |r| r.get(0)).map_err(|e| e.to_string())?;
                    noted.push(Edited { item: uid.clone(), label, edit });
                }
            }
            // last, so what can't be made here isn't sent either
            outbox::keep(place, &opened, noted)?;
            Ok(all)
        })?;
        self.mark = outbox::mark(place, current)?;
        Ok(changed)
    }
}

/// Makes an edit in an overlay. A tag that is new, also one a folder gives, gets an id of its own range, as the library may give the next one to another tag.
fn made_in(db: &Db, id: AssetId, edit: &Edit) -> R<Changed> {
    let given: Vec<String> = match edit {
        Edit::Tag { name, on: true, .. } => vec![name.clone()],
        Edit::Folder { uid, on: true, .. } => {
            let tags: Option<String> = db.conn.query_row("SELECT auto_tags FROM folders WHERE uid_text(uid) = ?", [uid], |r| r.get(0)).optional().map_err(|e| e.to_string())?.flatten();
            tags.and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
        }
        _ => vec![],
    };
    if given.iter().any(|name| db.tag_id(name).is_none()) {
        row_ids::begin_apart(&db.conn).map_err(|e| e.to_string())?;
    }
    offline::make(db, id, edit)
}

/// What a window asks to be changed of items.
pub(super) enum Wanted {
    Set(String, Value),
    Tag(String, bool),
    /// By its row in the copy.
    Folder(i64, bool),
}

impl Wanted {
    fn as_edit(&self, db: &Db, before: Option<Value>) -> R<Edit> {
        Ok(match self {
            Wanted::Set(key, value) => Edit::Set { key: key.clone(), value: value.clone(), made: Value::Null, seen: before.into_iter().collect(), field: key.strip_prefix(FIELD).map(|k| offline::field_known(db, k)).transpose()?.flatten() },
            Wanted::Tag(name, on) => {
                // one made here is new to the library
                let uid = db.conn.query_row("SELECT uid_text(uid) FROM tags WHERE name = ? AND id < ?", params![name.trim(), row_ids::APART], |r| r.get(0)).optional().map_err(|e| e.to_string())?;
                Edit::Tag { name: name.trim().into(), on: *on, uid }
            }
            Wanted::Folder(id, on) => {
                let (uid, name) = db.conn.query_row("SELECT uid_text(uid), name FROM folders WHERE id = ?", [id], |r| Ok((r.get(0)?, r.get(1)?))).map_err(|_| format!("There is no folder {id}"))?;
                Edit::Folder { uid, name, on: *on }
            }
        })
    }

    /// What `item.update` asks for; none when something among it can't be done here.
    pub(super) fn of_update(args: &serde_json::Map<String, Value>) -> Option<Vec<Wanted>> {
        let mut all = vec![];
        for (key, value) in args.iter().filter(|(k, _)| !matches!(k.as_str(), "id" | "ids")) {
            match value {
                // reading is noted by itself (`Away::reading`)
                Value::Object(fields) if key == "fields" && fields.keys().any(|k| [reading::STATUS, reading::PROGRESS, reading::DATES].contains(&k.as_str())) => return None,
                Value::Object(fields) if key == "fields" => all.extend(fields.iter().map(|(k, v)| Wanted::Set(format!("{FIELD}{k}"), v.clone()))),
                v if VALUES.contains(&key.as_str()) => all.push(Wanted::Set(key.clone(), v.clone())),
                _ => return None,
            }
        }
        Some(all).filter(|a| !a.is_empty())
    }
}
