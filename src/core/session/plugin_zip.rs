//! Adding plugins from a ZIP file in Settings › Plugins, on a computer or a phone: unpacked into the app's plugins folder, for every library.

use std::path::PathBuf;

use parking_lot::Mutex;
use serde_json::{json, Value};

use crate::core::api::ApiError;
use crate::core::plugins::manifest::Source;
use crate::core::plugins::packed::Packed;
use crate::core::plugins::pages::own_folder;
use crate::core::said::Said;
use crate::core::session::{plugins, Session};

/// The ZIP file the person is choosing plugins from.
static PICKED: Mutex<Option<Zip>> = Mutex::new(None);

pub(crate) struct Zip {
    pub(crate) file: PathBuf,
    /// A copy made for this, which goes with the last use of it.
    pub(crate) copy: bool,
}

impl Drop for Zip {
    fn drop(&mut self) {
        if self.copy {
            let _ = std::fs::remove_file(&self.file);
        }
    }
}

/// Adds the plugin in the ZIP file just `picked`. Answers it as `{added: [{id, name, updated}]}`, null when there is no file, or `{choose: […]}` when the file has several: then this is called again with the `ids` to add, or with none to let the file go.
pub(crate) fn add(s: &Session, picked: Option<Zip>, ids: Option<Vec<String>>) -> Result<Value, ApiError> {
    let before = PICKED.lock().take();
    let Some(zip) = picked.or(before) else { return Ok(Value::Null) };
    let unread = |e: String| ApiError::said("failed", Said::new("errors.plugins.zip", json!({"error": e}), format!("The ZIP file can't be read: {e}")));
    let mut packed = Packed::open(&zip.file).map_err(unread)?;
    let here = s.with_lib(|l| Ok(l.plugins()))?;
    let there = |id: &str| here.iter().find(|p| p.manifest.id == id && p.source == Source::Native);
    let ids = match (ids, packed.found.as_slice()) {
        (Some(ids), _) => ids,
        (None, []) => return Err(ApiError::said("failed", Said::new("errors.plugins.noneInZip", Value::Null, "There is no plugin in this ZIP file"))),
        (None, [one]) => match &one.problem {
            Some(why) => return Err(format!("{}: {why}", one.manifest.name).into()),
            None => vec![one.manifest.id.clone()],
        },
        (None, all) => {
            let choose: Vec<Value> = all.iter().map(|f| json!({"id": f.manifest.id, "name": f.manifest.name, "icon": f.manifest.icon, "description": f.manifest.description, "version": f.manifest.version, "here": there(&f.manifest.id).map(|p| &p.manifest.version), "problem": f.problem})).collect();
            *PICKED.lock() = Some(zip);
            return Ok(json!({"choose": choose}));
        }
    };
    let mut added = vec![];
    for id in ids {
        packed.unpack(&id, &plugins::unpacked())?;
        // of two folders with one plugin the first runs, and a linked one comes before what was just unpacked
        for old in here.iter().filter(|p| p.manifest.id == id && p.source == Source::Native && p.dir != plugins::unpacked().join(own_folder(&id))) {
            plugins::take_away(&old.dir)?;
        }
        plugins::added(s, &id, there(&id))?;
        let name = packed.found.iter().find(|f| f.manifest.id == id).map(|f| &f.manifest.name);
        added.push(json!({"id": id, "name": name, "updated": there(&id).is_some()}));
    }
    Ok(json!({"added": added}))
}
