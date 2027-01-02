//! The commands every front end of a library offers, by the names the window calls them: its reads, its edits to folders, tags, favorites and viewer state, and its downloads.
//! A front end hands over the name and the arguments as the window writes them, in camelCase, and passes the answer on; the Tauri shell does so in `desktop/calls.rs`.

use std::collections::HashMap;
use std::ops::Deref;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::core::api;
use crate::core::import::downloads::Queue;
use crate::core::import::uploads;
use crate::core::library::changes::{Changed, Parts};
use crate::core::library::edits::{self, FolderArgs, SmartArgs, TagArgs};
use crate::core::library::reading;
use crate::core::session::{downloaders, media, reads, Session};
use crate::core::session::reads::{Place, SearchReq};

type R<T> = Result<T, String>;

pub(crate) enum Answer {
    /// Serialized JSON.
    Json(String),
    /// Packed numbers or a file, in the layout its reader in `web/src/platform/ipc.js` knows.
    Bytes(Vec<u8>),
}

/// Where a front end does a command's work.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Runs {
    /// At once, in the order the calls came: it only queues work.
    Now,
    /// Beside other calls: it reads.
    Beside,
    /// Where a thread may stand still: it decodes a file or sees to downloads.
    Waiting,
    /// The same, until the writer has made its edit.
    Writing,
}

/// The library shown, and the program around it.
pub(crate) struct Front<'a> {
    pub(crate) session: &'a Session,
    pub(crate) host: &'a dyn api::Host,
}

impl Deref for Front<'_> {
    type Target = Session;

    fn deref(&self) -> &Session {
        self.session
    }
}

impl Front<'_> {
    pub(super) fn downloads(&self) -> R<Arc<Queue>> {
        self.with_lib(|l| Ok(l.downloads(&self.host.data_dir(), self.host.events())))
    }
}

/// A command, which fails with an `E`.
pub(crate) struct Call<E = String> {
    pub(crate) name: &'static str,
    pub(crate) runs: Runs,
    pub(super) run: fn(&Front, &Value) -> Result<Answer, E>,
}

impl<E> Call<E> {
    pub(crate) fn run(&self, front: &Front, args: &Value) -> Result<Answer, E> {
        (self.run)(front, args)
    }
}

pub(crate) fn find(name: &str) -> Option<&'static Call> {
    CALLS.iter().find(|c| c.name == name)
}

pub(super) fn json(v: impl Serialize) -> R<Answer> {
    serde_json::to_string(&v).map(Answer::Json).map_err(|e| e.to_string())
}

fn bytes(v: Vec<u8>) -> R<Answer> {
    Ok(Answer::Bytes(v))
}

/// Each command as `name(front, its arguments) runs => its answer`; an argument that may be left out is an `Option`. `owner` has a list of its own.
macro_rules! calls {
    ($($name:ident($front:ident $(, $arg:ident: $of:ty)*) $runs:ident => $answer:expr;)*) => {
        const CALLS: &[Call] = &[$(Call {
            name: stringify!($name),
            runs: Runs::$runs,
            run: |$front, args| {
                #[derive(Deserialize)]
                #[serde(rename_all = "camelCase")]
                struct Args {
                    $($arg: $of,)*
                }
                let Args { $($arg),* } = Args::deserialize(args).map_err(|e| format!("invalid arguments for {}: {e}", stringify!($name)))?;
                $answer
            },
        }),*];
    };
}

/// Viewer state kept per item, under the namespace the 3D viewer had as a plugin, so existing libraries keep theirs.
const MODEL_STATE: &str = "curio.models";
/// Holds the bookmarks one book may have with their labels at their longest, and as many taken away (`MARKS_MAX` and `LABEL_MAX` in `web/src/reader/places.js`).
const READER_STATE_MOST: usize = 384 << 10;

fn set_item_state(front: &Front, namespace: &'static str, id: i64, value: Value) -> R<Answer> {
    json(front.write_answered(move |db| edits::set_item_state(db, namespace, id, &value))?)
}

calls! {
    search(f, req: SearchReq) Beside => bytes(reads::search(f, req)?);
    card_field_counts(f, ids: Vec<i64>, fields: Vec<String>) Beside => bytes(reads::card_field_counts(f, ids, &fields)?);
    spectrum_colors(f, req: SearchReq) Beside => bytes(reads::spectrum_colors(f, req)?);
    filter_facets(f, req: SearchReq) Beside => json(reads::filter_facets(f, req)?);
    field_facets(f, req: SearchReq, key: String) Beside => json(reads::field_facets(f, req, &key)?);
    smart_buckets(f, id: i64) Beside => json(reads::smart_buckets(f, id)?);
    root_dirs(f, id: i64) Beside => json(reads::root_dirs(f, id)?);
    root_dir_covers(f, root: i64, paths: Vec<String>) Beside => json(reads::root_dir_covers(f, root, paths)?);
    folder_items(f, id: i64) Beside => json(reads::folder_items(f, id)?);
    // what places of the sidebar hold, for the plugin actions on them
    place_items(f, places: Vec<Place>, kinds: Vec<String>, exts: Vec<String>) Beside => json(reads::place_items(f, &places, &kinds, &exts)?);
    place_types(f, places: Vec<Place>) Beside => json(reads::place_types(f, &places)?);
    folder_covers(f, ids: Vec<i64>) Beside => json(reads::folder_covers(f, ids)?);
    tag_group_covers(f, ids: Vec<i64>) Beside => json(reads::tag_group_covers(f, ids)?);
    tag_group_items(f, id: i64) Beside => json(reads::tag_group_items(f, id)?);
    tags_together(f, ids: Vec<i64>, limit: i64) Beside => json(reads::tags_together(f, &ids, limit)?);
    item_uids(f, ids: Vec<i64>) Beside => json(f.read(|db| db.uids(&ids))?);
    item_summaries(f, ids: Vec<i64>) Beside => json(reads::item_summaries(f, &ids)?);
    item_summaries_by_uid(f, uids: Vec<String>) Beside => json(reads::item_summaries_by_uid(f, &uids)?);
    asset_detail(f, id: i64) Beside => json(reads::asset_detail(f, id)?);
    assets_brief(f, ids: Vec<i64>) Beside => json(reads::assets_brief(f, &ids)?);
    list_cells(f, ids: Vec<i64>) Beside => json(reads::list_cells(f, ids)?);
    selection_summary(f, ids: Vec<i64>, sent: Option<f64>) Beside => json(reads::selection_summary(f, &ids, sent)?);
    sidebar(f, sent: Option<f64>) Beside => json(reads::sidebar(f, sent)?);
    // asked for every second or faster
    status(f) Beside => json(reads::status(f, f.host.me().background));
    prioritize_thumbs(f, ids: Vec<i64>) Now => json(reads::prioritize_thumbs(f, &ids)?);
    contributions(f) Beside => json(reads::contributions(f, &f.host.config().disabled_downloaders)?);
    // small JSON files kept with the library
    library_json(f, name: String, set: Option<Value>) Beside => json(reads::library_json(f, &name, set)?);
    // one entry of `actions` or `filter-sets`, removed without `entry`
    library_entry(f, name: String, id: String, entry: Option<Value>, after: Option<String>) Waiting => json(reads::library_entry(f, &name, &id, entry, after.as_deref())?);
    font_describe(f, id: i64, face: usize) Beside => json(reads::font_describe(f, id, face)?);
    font_glyph_names(f, id: i64, face: usize, chars: Vec<u32>) Beside => json(reads::font_glyph_names(f, id, face, &chars)?);
    // one face of a collection or a dfont as a font file of its own, which the web view can load
    font_face_bytes(f, id: i64, face: usize) Beside => bytes(reads::font_face_bytes(f, id, face)?);
    item_histogram(f, id: i64, raw_mode: Option<String>) Waiting => bytes(media::histogram(f, id, crate::core::thumbs::raw::RawPreviewMode::parse(raw_mode.as_deref()))?);
    subtitle_tracks(f, id: i64) Waiting => json(media::subtitle_tracks(f, id)?);
    subtitle_part(f, id: i64, stream: i64, codec: String, from: f64) Waiting => json(media::subtitle_part(f, id, stream, &codec, from)?);
    // what would become of files another device is about to send
    upload_plan(f, files: Vec<uploads::Coming>, folder: Option<i64>) Beside => {
        let (paths, policy) = f.with_lib(|l| Ok((l.paths().clone(), l.settings().import_clash)))?;
        json(f.read(|db| uploads::plan(db, &paths, &policy, &files, folder))?)
    };

    folder_op(f, op: String, id: Option<i64>, ids: Option<Vec<i64>>, name: Option<String>, parent: Option<i64>, value: Option<String>, before: Option<i64>) Writing => json(f.write_answered(move |db| edits::folder_op(db, &op, FolderArgs { id, ids: ids.unwrap_or_default(), name, parent, value, before }))?);
    tag_op(f, op: String, id: Option<i64>, name: Option<String>, group: Option<i64>, color: Option<String>) Writing => json(f.write_answered(move |db| edits::tag_op(db, &op, TagArgs { id, name, group, color }))?);
    smart_op(f, op: String, id: Option<i64>, name: Option<String>, query: Option<String>, icon: Option<String>, parent: Option<i64>, before: Option<i64>) Writing => json(f.write_answered(move |db| edits::smart_op(db, &op, SmartArgs { id, name, query, icon, group_by: None, group_min: None, parent, before, auto_tags: None }))?);
    // `kind` is folder, smart, root or tag
    favorite_op(f, op: String, kind: Option<String>, id: Option<i64>, list: Option<Vec<Value>>) Now => json(f.write(move |db| edits::favorite_op(db, &op, kind.as_deref(), id, list))?);
    // Delete in a folder view, and its undo (`deleted` false)
    trash_in_folder(f, ids: Vec<i64>, folder: i64, deleted: bool) Now => json(f.write(move |db| if deleted { edits::trash_in_folder(db, &ids, folder) } else { edits::restore_in_folder(db, &ids, folder) })?);
    // Ctrl-drag onto a folder: new items there with their own files
    copy_to_folder(f, ids: Vec<i64>, folder: i64) Now => json(f.with_lib(|lib| {
        let (style, paths) = (lib.settings().name_suffix, lib.paths().clone());
        lib.job(move |db, _| Ok(Changed::added(&crate::core::import::copy_to_folder(db, &paths, &ids, folder, style)?, "duplicate")));
        lib.kick_thumbs();
        Ok(())
    })?);
    restore_to_folder(f, ids: Vec<i64>, folder: i64) Now => json(f.write(move |db| edits::restore_to_folder(db, &ids, folder))?);
    // the viewer showed an item, which puts it in Recently used
    mark_used(f, id: i64) Beside => json(f.write(move |db| db.mark_used(id).map(|_| Changed::parts(Parts::SIDEBAR)))?);
    clear_used(f) Beside => json(f.write(|db| db.clear_used().map(|_| Changed::parts(Parts::SIDEBAR)))?);
    reader_state_get(f, id: i64) Beside => json(reads::item_state(f, reading::STATE, id)?);
    reader_state_set(f, id: i64, value: Value) Writing => {
        if value.to_string().len() > READER_STATE_MOST {
            return Err(format!("Reading state is kept up to {} KB per item", READER_STATE_MOST >> 10));
        }
        json(f.write_answered(move |db| reading::save(db, id, &value))?)
    };
    model_state_get(f, id: i64) Beside => json(reads::item_state(f, MODEL_STATE, id)?);
    model_state_set(f, id: i64, value: Value) Writing => {
        if value.to_string().len() > 16 << 10 {
            return Err("Model state is kept up to 16 KB per item".into());
        }
        set_item_state(f, MODEL_STATE, id, value)
    };

    // `brief`: what runs, for a window that doesn't show the list; `have`, the number of each cover the window holds already
    downloads_list(f, brief: bool, have: Option<HashMap<String, u32>>) Beside => {
        let queue = f.downloads()?;
        json(if brief { queue.brief() } else { queue.list(&have.unwrap_or_default()) })
    };
    downloads_log(f, id: String) Beside => json(f.downloads()?.log_of(&id));
    downloads_cancel(f, ids: Option<Vec<String>>, all: Option<bool>) Waiting => json(f.downloads()?.cancel(&ids.unwrap_or_default(), all.unwrap_or(false)));
    downloads_retry(f, ids: Option<Vec<String>>) Waiting => json(f.downloads()?.retry(&ids.unwrap_or_default(), &f.host.config().disabled_downloaders));
    downloads_start(f, ids: Option<Vec<String>>) Waiting => json(f.downloads()?.start_ready(&ids.unwrap_or_default()));
    downloads_remove(f, ids: Vec<String>) Waiting => json(f.downloads()?.remove(&ids));
    downloads_clear(f, scope: String) Waiting => json(f.downloads()?.clear(&scope));
    // the plugins' choices and switches alone, for a window on another device
    downloader_options(f) Beside => json(downloaders::options(f, &f.host.plugin_settings_dir())?);
    downloader_option_set(f, key: String, option: String, value: Value) Waiting => json(downloaders::set_option(f, &f.host.plugin_settings_dir(), &key, &option, value)?);
}
