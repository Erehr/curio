//! The commands beside `serve`: they read and change the server's files, and ask a library's process where that needs it.

use std::io::IsTerminal;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{json, Map, Value};

use crate::core::api::{self, Caller, KnownLibrary, Target};
use crate::core::config::{self, load_config, load_config_pruned, plugin_dirs};
use crate::core::db::Db;
use crate::core::import::auto_import::{self, AutoImportConfig, Watch};
use crate::core::library::backup::{self, Staged};
use crate::core::library::instance::{self, Acquired};
use crate::core::library::paths::LibraryPaths;
use crate::core::library::settings::LibrarySettings;
use crate::core::library::Library;
use crate::core::model::{new_uid, set_installation_id};
use crate::core::remote::sharing::{self, INVITE_MS};
use crate::core::remote::tls;
use crate::server::host::{is_served, Server};
use crate::server::R;

/// How long an operation waits for its library to open.
const OPENING: Duration = Duration::from_secs(60);

fn when(ms: i64) -> String {
    use chrono::TimeZone;
    chrono::Local.timestamp_millis_opt(ms).single().map(|t| t.format("%Y-%m-%d %H:%M").to_string()).unwrap_or_default()
}

pub(super) fn pair() -> R<i32> {
    let invited = sharing::invite()?;
    let s = sharing::load();
    let links = invited.links(&s);
    println!("Open one of these links on the device within {} minutes:\n", INVITE_MS / 60_000);
    for link in &links {
        println!("  {link}");
    }
    println!("\nOr open the server's address there and type this code: {} {}", &invited.code[..3], &invited.code[3..]);
    println!("Its fingerprint, for Curio on another computer to compare: {}", s.fingerprint().map(|f| tls::spoken(&f)).unwrap_or_default());
    // this computer's own address leads nowhere on a phone
    if let Some(link) = links.first().filter(|_| links.len() > 1 && std::io::stdout().is_terminal()) {
        println!("\n{}", qr(link));
    }
    if !s.answered() {
        eprintln!("\nThe server doesn't answer on port {}. Start it with curio-server serve.", s.port());
    }
    Ok(0)
}

/// A QR code in half blocks, dark on light whatever the terminal's colours are.
fn qr(text: &str) -> String {
    let Ok(code) = qrcodegen::QrCode::encode_text(text, qrcodegen::QrCodeEcc::Low) else { return String::new() };
    let dark = |x, y| code.get_module(x, y);
    let edge = 2;
    let mut out = String::new();
    for y in (-edge..code.size() + edge).step_by(2) {
        out.push_str("  \x1b[30;107m");
        for x in -edge..code.size() + edge {
            out.push(match (dark(x, y), dark(x, y + 1)) {
                (true, true) => '█',
                (true, false) => '▀',
                (false, true) => '▄',
                (false, false) => ' ',
            });
        }
        out.push_str("\x1b[0m\n");
    }
    out
}

pub(super) fn devices() -> R<i32> {
    let s = sharing::load();
    let known: Vec<_> = s.devices.iter().filter(|d| s.knows(&d.id)).collect();
    if known.is_empty() {
        println!("No device is signed in. Let one in with curio-server pair.");
    }
    for d in known {
        let until = d.until.map(|t| format!(", signed in until {}", when(t))).unwrap_or_default();
        println!("{}  {}, last seen {}{until}", d.id, d.name, when(d.seen));
    }
    Ok(0)
}

pub(super) fn remove_device(wanted: &str) -> R<i32> {
    let s = sharing::load();
    let named: Vec<_> = s.devices.iter().filter(|d| d.id == wanted || d.name.eq_ignore_ascii_case(wanted)).collect();
    let [device] = named.as_slice() else {
        return Err(if named.is_empty() { format!("No device is called {wanted}") } else { format!("Several devices are called {wanted}. Use the id from curio-server devices.") });
    };
    sharing::remove(&device.id)?;
    println!("{} is signed out", device.name);
    Ok(0)
}

/// How a library is now, in a word or two.
fn state(path: &Path) -> &'static str {
    match instance::holder(path) {
        Some(h) if h.background => "open",
        Some(_) => "open in a window of Curio",
        None if instance::is_library(path) => "closed",
        None => "not there",
    }
}

pub(super) fn libraries() -> R<i32> {
    let known = load_config().libraries;
    if known.is_empty() {
        println!("No library yet. Add one with curio-server add-library.");
    }
    for path in known {
        println!("{}  {}  ({})", instance::library_name(&path), path.display(), state(&path));
    }
    Ok(0)
}

fn not_there(path: &Path) -> String {
    format!("{} isn't at {}. Its drive may be missing.", instance::library_name(path), path.display())
}

fn library(wanted: &str) -> R<KnownLibrary> {
    // `Library.curio` and `Library.curio/` are what a shell completes
    let named = wanted.trim_end_matches(['/', '\\']);
    let path = std::path::absolute(named).unwrap_or_default();
    let known = load_config().for_api().libraries;
    let named = known.iter().filter(|l| l.path == path || l.id.as_deref() == Some(named) || instance::library_name(&l.path).eq_ignore_ascii_case(named)).collect::<Vec<_>>();
    match named.as_slice() {
        [one] => Ok((*one).clone()),
        [] => Err(format!("No library here is called {wanted}. See curio-server libraries.")),
        _ => Err(format!("Several libraries are called {wanted}. Name one by its folder.")),
    }
}

/// Opens the library once before it joins the list, so what is wrong with it is said here and not in the server's log.
pub(super) fn add_library(folder: &Path, new: bool) -> R<i32> {
    let path = std::path::absolute(folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    let name = instance::library_name(&path);
    let there = instance::is_library(&path);
    if new && (there || std::fs::read_dir(&path).is_ok_and(|mut d| d.next().is_some())) {
        return Err(format!("{} already has something in it", path.display()));
    }
    if !new && !there {
        return Err(format!("{} isn't a Curio library. To make a new one there, add --new.", path.display()));
    }
    let cfg = load_config_pruned();
    if cfg.libraries.contains(&path) {
        println!("{name} is already on the list");
        return Ok(0);
    }
    if new {
        std::fs::create_dir_all(&path).map_err(|e| format!("The folder {} can't be made: {e}", path.display()))?;
    }
    set_installation_id(config::ensure_installation_id());
    let server = Server::new(false);
    let Acquired::Mine(lock) = instance::acquire(&path, &server.me.lock())? else {
        return Err(format!("{name} is open in Curio. Close it there first."));
    };
    let opened = Library::open(&path, cfg.cache_dir.as_deref(), &plugin_dirs(&cfg), false, true)?;
    let id = opened.ctx.library_id.clone();
    let said: Vec<String> = opened.problems.iter().chain(&opened.warnings).cloned().collect();
    opened.shutdown();
    drop((opened, lock));
    super::enlist(&path, &id, true)?;
    println!("{name} is added");
    for s in said {
        println!("{s}");
    }
    Ok(0)
}

/// Has the server's process of a library end; `serve` opens the library again when it is still on the list.
fn let_go(path: &Path) -> R<()> {
    let Some(h) = instance::holder(path) else { return Ok(()) };
    let name = instance::library_name(path);
    if !h.background {
        return Err(format!("{name} is open in a window of Curio. Close it there first."));
    }
    instance::tell_quick(&h, "quit", &json!({}))?;
    instance::wait_gone(path, h.pid, Duration::from_secs(25));
    if instance::holder(path).is_some_and(|now| now.pid == h.pid) {
        return Err(format!("{name} is still busy. Try again later."));
    }
    Ok(())
}

pub(super) fn remove_library(wanted: &str) -> R<i32> {
    let l = library(wanted)?;
    // off the list first, or `serve` would open it again
    config::change_list(|cfg| {
        cfg.libraries.retain(|p| *p != l.path);
        cfg.library_ids.remove(&l.path);
        cfg.library_looks.remove(&l.path);
        Ok(())
    })?;
    super::share_all()?;
    let_go(&l.path)?;
    println!("{} is off the list. Its files stay in {}.", instance::library_name(&l.path), l.path.display());
    Ok(0)
}

/// Where a library's backups are, read without opening it.
fn backup_folder(l: &KnownLibrary) -> R<(Db, LibraryPaths, PathBuf)> {
    if !instance::is_library(&l.path) {
        return Err(not_there(&l.path));
    }
    let paths = LibraryPaths::new(&l.path, load_config().cache_dir.as_deref());
    let db = Db::open_unmigrated(&paths.db)?;
    let dest = LibrarySettings::parse_stored(db.meta_get("settings").as_deref()).1.backup_dest(&paths);
    Ok((db, paths, dest))
}

pub(super) fn backup(wanted: &str) -> R<i32> {
    let l = library(wanted)?;
    set_installation_id(config::ensure_installation_id());
    let (db, _, dest) = backup_folder(&l)?;
    let made = backup::backup(&db, &dest, &l.id.unwrap_or_default(), "manual")?;
    println!("Backed up to {}", made.display());
    Ok(0)
}

fn found(l: &KnownLibrary) -> R<Vec<backup::BackupEntry>> {
    let (_, paths, dest) = backup_folder(l)?;
    Ok(backup::list_backups(&[dest, paths.backups, paths.root], l.id.as_deref().unwrap_or_default()))
}

fn backup_name(b: &backup::BackupEntry) -> String {
    b.path.parent().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().to_string()).unwrap_or_default()
}

pub(super) fn backups(wanted: &str) -> R<i32> {
    let all = found(&library(wanted)?)?;
    if all.is_empty() {
        println!("No backup yet");
    }
    for b in all {
        println!("{}  {}, {}, {:.1} MB", backup_name(&b), when(b.created_at), b.kind, b.size as f64 / 1e6);
    }
    Ok(0)
}

pub(super) fn restore(wanted: &str, from: &str, sure: bool) -> R<i32> {
    let l = library(wanted)?;
    let name = instance::library_name(&l.path);
    let listed = found(&l).unwrap_or_default().into_iter().find(|b| backup_name(b) == from).map(|b| b.path);
    let given = PathBuf::from(from);
    let file = listed.unwrap_or_else(|| if given.is_dir() { given.join("library.db") } else { given });
    if !file.is_file() {
        return Err(format!("There is no backup {from}. See curio-server backups {wanted}."));
    }
    if instance::holder(&l.path).is_some_and(|h| !h.background) {
        return Err(format!("{name} is open in a window of Curio. Restore it there, or close it first."));
    }
    let cfg = load_config();
    let paths = LibraryPaths::new(&l.path, cfg.cache_dir.as_deref());
    // a library whose database is lost has its files
    if !instance::is_library(&l.path) && !paths.managed.is_dir() {
        return Err(not_there(&l.path));
    }
    let of_another = |id: &str| {
        let other = instance::library_name(super::copy_of(&cfg, &l.path, id)?);
        Some(format!("This is a backup of {other}, which is on the list as well. A server keeps a library only once. Restore it there, or take that library off the list first."))
    };
    if let Staged::NeedsConfirm(why) = backup::stage_restore(&paths, &file, l.id.as_deref().unwrap_or_default(), sure, of_another)? {
        return Err(format!("{why} Add --yes to restore it anyway."));
    }
    // it takes the backup's place as the library opens
    let_go(&l.path)?;
    println!("{name} is restored as it next opens, which a running server does at once. The database it had is kept in its folder, in before-restore-<time>.");
    Ok(0)
}

/// Shows a library's settings, or changes those given as JSON. Only the process holding a library writes to it, so it is let go for that moment.
pub(super) fn settings(wanted: &str, change: Option<&str>) -> R<i32> {
    let l = library(wanted)?;
    let shown = |s: &LibrarySettings| serde_json::to_string_pretty(s).map_err(|e| e.to_string());
    let Some(change) = change else {
        let db = backup_folder(&l)?.0;
        let (raw, stored) = LibrarySettings::parse_stored(db.meta_get("settings").as_deref());
        println!("{}", shown(&stored.fit(&raw, &db))?);
        return Ok(0);
    };
    let mut patch: Map<String, Value> = serde_json::from_str(change).map_err(|e| format!("The settings aren't a JSON object: {e}"))?;
    if let Some(watches) = patch.get_mut("auto_import").and_then(|a| a.get_mut("watches")?.as_array_mut()) {
        for w in watches.iter_mut().filter(|w| w.is_object() && w.get("id").is_none()) {
            w["id"] = json!(new_uid());
        }
    }
    check(&patch, &l.path)?;
    set_installation_id(config::ensure_installation_id());
    let name = instance::library_name(&l.path);
    // an empty folder may be a drive that isn't mounted, where opening the database would make a new one
    if !instance::is_library(&l.path) {
        return Err(not_there(&l.path));
    }
    // `serve` may open it again first
    for _ in 0..5 {
        let_go(&l.path)?;
        let Acquired::Mine(lock) = instance::acquire(&l.path, &Server::new(false).me.lock())? else { continue };
        // the database here is about to make room for the restored one
        if l.path.join(backup::PENDING).exists() {
            if !is_served() {
                return Err(format!("A restored backup of {name} takes its place as it next opens, and brings its own settings. Start the server first, then change them."));
            }
            drop(lock);
            std::thread::sleep(Duration::from_secs(2));
            continue;
        }
        let db = Db::open(&l.path.join("library.db"))?;
        let (mut all, _) = LibrarySettings::parse_stored(db.meta_get("settings").as_deref());
        // turning Auto-Import off or on leaves the watched folders there are
        if let (Some(Value::Object(new)), Some(Value::Object(old))) = (patch.get_mut("auto_import"), all.get("auto_import")) {
            *new = old.clone().into_iter().chain(std::mem::take(new)).collect();
        }
        all.extend(patch);
        let new = LibrarySettings::from_map(&all).fit(&all, &db);
        db.meta_set("settings", &Value::Object(all).to_string())?;
        // chosen here, so they need no one's leave on this computer
        auto_import::allow(&new.auto_import.watches.iter().map(auto_import::fingerprint).collect::<Vec<_>>());
        println!("{}", shown(&new)?);
        return Ok(0);
    }
    Err(format!("{name} is busy. Try again later."))
}

/// Refuses a setting this Curio doesn't have, a value it would pass over for the default, and folders it couldn't use.
fn check(patch: &Map<String, Value>, library: &Path) -> R<()> {
    let known = json!(LibrarySettings::default());
    for (key, value) in patch {
        if known.get(key).is_none() {
            return Err(format!("A library has no setting {key}. Without a change, this command shows all of them."));
        }
        if key == "auto_import" {
            let new: AutoImportConfig = serde_json::from_value(value.clone()).map_err(|e| format!("auto_import: {e}"))?;
            if let Some(k) = new.extra.keys().next() {
                return Err(format!("auto_import has no setting {k}"));
            }
            let problem = |w: &Watch| auto_import::misspelt(w).or_else(|| auto_import::watch_problem(&w.path, library).map(|why| why.to_string()));
            if let Some((w, why)) = new.watches.iter().find_map(|w| Some((w, problem(w)?))) {
                return Err(format!("{}: {why}", w.path));
            }
        } else if json!(LibrarySettings::from_map(&Map::from_iter([(key.clone(), value.clone())])))[key] != *value {
            return Err(format!("{key} can't be {value}"));
        }
    }
    match patch.get("backup_dir").and_then(Value::as_str).filter(|f| !f.is_empty() && !Path::new(f).is_dir()) {
        Some(gone) => Err(format!("There is no folder {gone}")),
        None => Ok(()),
    }
}

/// Runs one operation of the API with every permission: whoever can run this command could change the files as well.
pub(super) fn call(name: &str, args: Option<&str>, on: Option<String>) -> R<i32> {
    let op = api::find(name).ok_or_else(|| format!("There is no operation {name}"))?;
    let mut args: Value = args.map_or(Ok(json!({})), serde_json::from_str).map_err(|e| format!("The arguments aren't JSON: {e}"))?;
    if !args.is_object() {
        return Err("The arguments have to be a JSON object, such as '{\"path\": \"/media/photos\"}'".into());
    }
    if matches!(op.target, Target::Library | Target::Entry) && args.get("library").is_none() {
        let known = load_config().for_api().libraries;
        let l = match (on, known.as_slice()) {
            (Some(on), _) => library(&on)?,
            (None, [one]) => one.clone(),
            (None, _) => return Err("Name the library with --library".into()),
        };
        args["library"] = json!(l.path);
    }
    set_installation_id(config::ensure_installation_id());
    let caller = Caller { name: "curio-server".into(), ..Caller::window() };
    let server = Server::new(false);
    if op.target == Target::Library {
        // a library only just being opened refuses calls until it is
        let asked = std::time::Instant::now();
        while api::handle(&*server, &caller, "library.info", json!({"library": args["library"]})).is_err_and(|e| e.code == "busy") && asked.elapsed() < OPENING {
            std::thread::sleep(Duration::from_millis(200));
        }
    }
    let out = api::handle(&*server, &caller, name, args).map_err(|e| e.message)?;
    println!("{}", serde_json::to_string_pretty(&out).map_err(|e| e.to_string())?);
    Ok(0)
}

pub(super) fn status() -> R<i32> {
    let s = sharing::load();
    let answers = s.answered();
    println!("{} {}", s.shown_name(), if answers { format!("answers at {}", s.addresses().join(", ")) } else { format!("doesn't answer on port {}", s.port()) });
    for path in load_config().libraries {
        println!("{}: {}", instance::library_name(&path), state(&path));
    }
    Ok(i32::from(!answers))
}
