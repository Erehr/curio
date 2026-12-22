//! Curio on a computer without a desktop: `curio-server` keeps libraries for the person's other devices, which open them in a browser or in Curio.
//! `serve` runs all the time. The other commands change its settings and libraries from outside, each on its own: `serve` reads the files they change again.

mod commands;
mod host;
mod serve;

use std::path::{Path, PathBuf};

use crate::core::api::LibraryChange;
use crate::core::config::{self, load_config, AppConfig};
use crate::core::library::instance;
use crate::core::remote::sharing;
use crate::core::system::app_dirs;

type R<T> = Result<T, String>;

const USAGE: &str = "curio-server <command> [--data <folder>]

  serve                       Answers devices until it is stopped
      --network                 also answers the home network, without encryption for browsers; otherwise only this computer, such as a proxy on it
      --address <address>       where devices find it: the address of a proxy or VPN, or of the computer a container runs on
      --proxy <address,...>     proxies on other computers or in other containers, as addresses or ranges such as 172.16.0.0/12
      --port <port>             41735 unless given
      --name <name>             what devices call it; the computer's name unless given
      --cache <folder>          keeps thumbnails and previews there instead of in each library
      --link-previews           fetches the preview pictures of web links
  pair                        Lets one more device in, with a link and a six-digit code
  devices                     Lists the devices that are signed in
  remove-device <device>      Signs a device out, by its name or id
  libraries                   Lists the libraries
  add-library <folder>        Adds a library folder
      --new                     makes a new library there
  remove-library <library>    Takes a library off the list and leaves its files alone
  settings <library> [<json>] Shows a library's settings, or changes those given
  backup <library>            Backs up a library's database now
  backups <library>           Lists its backups
  restore <library> <backup>  Replaces its database with a backup, by the name `backups` lists or a path
      --yes                     also when the backup is of another library
  call <operation> [<json>]   Runs an operation of Curio's API, such as location.add
      --library <library>       the library it is for, needed with more than one
  status                      Says whether it answers; fails when it doesn't

Settings, sign-ins and plugins are kept in the --data folder, or the one CURIO_DATA names.
Each option of serve can also be a variable: CURIO_NETWORK=1, CURIO_ADDRESS, CURIO_PROXY, CURIO_PORT, CURIO_NAME, CURIO_CACHE, CURIO_LINK_PREVIEWS=1.";

/// What came after the command: its words, and its options by name.
struct Given {
    words: Vec<String>,
    options: Vec<(String, String)>,
}

/// Options that stand alone.
const SWITCHES: [&str; 4] = ["network", "link-previews", "new", "yes"];

impl Given {
    fn read(args: impl Iterator<Item = String>) -> R<Given> {
        let (mut words, mut options, mut args) = (vec![], vec![], args);
        while let Some(a) = args.next() {
            let Some(name) = a.strip_prefix("--") else {
                words.push(a);
                continue;
            };
            let (name, value) = name.split_once('=').map_or((name, None), |(n, v)| (n, Some(v.to_string())));
            let value = if SWITCHES.contains(&name) { value.unwrap_or_else(|| "1".into()) } else { value.or_else(|| args.next()).ok_or_else(|| format!("--{name} needs a value"))? };
            options.push((name.to_string(), value));
        }
        Ok(Given { words, options })
    }

    fn option(&self, name: &str) -> Option<String> {
        self.options.iter().rev().find(|(n, _)| n == name).map(|(_, v)| v.clone())
    }

    fn switch(&self, name: &str) -> bool {
        self.option(name).is_some_and(|v| !matches!(v.as_str(), "" | "0" | "false" | "no"))
    }

    /// Refuses what the command doesn't know, and a wrong number of words.
    fn check(&self, words: std::ops::RangeInclusive<usize>, options: &[&str]) -> R<()> {
        if let Some((name, _)) = self.options.iter().find(|(n, _)| n != "data" && !options.contains(&n.as_str())) {
            return Err(format!("Unknown option --{name}. See curio-server --help"));
        }
        if !words.contains(&self.words.len()) {
            return Err("Something is missing or too much here. See curio-server --help".into());
        }
        Ok(())
    }
}

/// Runs a command and gives the program's exit code.
pub fn run(args: Vec<String>) -> i32 {
    match command(args) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("{e}");
            1
        }
    }
}

fn command(args: Vec<String>) -> R<i32> {
    let mut args = args.into_iter();
    let name = args.next().unwrap_or_default();
    let mut given = Given::read(args)?;
    if matches!(name.as_str(), "" | "help" | "-h" | "--help") || given.words.iter().any(|w| w == "-h") || given.option("help").is_some() {
        println!("{USAGE}");
        return Ok(0);
    }
    if matches!(name.as_str(), "version" | "-V" | "--version") {
        println!("curio-server {}", env!("CURIO_VERSION"));
        return Ok(0);
    }
    if name == "serve" {
        for option in serve::OPTIONS.iter().filter(|o| !given.options.iter().any(|(n, _)| n == *o)).collect::<Vec<_>>() {
            if let Some(v) = std::env::var(format!("CURIO_{}", option.to_uppercase().replace('-', "_"))).ok().filter(|v| !v.trim().is_empty()) {
                given.options.push((option.to_string(), v));
            }
        }
    }
    let data = data_folder(&given)?;
    app_dirs::init_at(&data);
    if !matches!(name.as_str(), "serve" | "hold") {
        reachable(&data, name == "add-library")?;
    }
    let word = |i: usize| given.words[i].as_str();
    match name.as_str() {
        "serve" => given.check(0..=0, &serve::OPTIONS).and_then(|_| serve::serve(&given, &data)),
        "hold" => given.check(0..=0, &["library"]).and_then(|_| serve::hold(&PathBuf::from(given.option("library").ok_or("--library is missing")?))),
        "pair" => given.check(0..=0, &[]).and_then(|_| commands::pair()),
        "devices" => given.check(0..=0, &[]).and_then(|_| commands::devices()),
        "remove-device" => given.check(1..=1, &[]).and_then(|_| commands::remove_device(word(0))),
        "libraries" => given.check(0..=0, &[]).and_then(|_| commands::libraries()),
        "add-library" => given.check(1..=1, &["new"]).and_then(|_| commands::add_library(Path::new(word(0)), given.switch("new"))),
        "remove-library" => given.check(1..=1, &[]).and_then(|_| commands::remove_library(word(0))),
        "settings" => given.check(1..=2, &[]).and_then(|_| commands::settings(word(0), given.words.get(1).map(String::as_str))),
        "backup" => given.check(1..=1, &[]).and_then(|_| commands::backup(word(0))),
        "backups" => given.check(1..=1, &[]).and_then(|_| commands::backups(word(0))),
        "restore" => given.check(2..=2, &["yes"]).and_then(|_| commands::restore(word(0), word(1), given.switch("yes"))),
        "call" => given.check(1..=2, &["library"]).and_then(|_| commands::call(word(0), given.words.get(1).map(String::as_str), given.option("library"))),
        "status" => given.check(0..=0, &[]).and_then(|_| commands::status()),
        other => Err(format!("Unknown command {other}. See curio-server --help")),
    }
}

fn data_folder(given: &Given) -> R<PathBuf> {
    let named = given.option("data").or_else(|| std::env::var("CURIO_DATA").ok()).filter(|d| !d.trim().is_empty()).map(PathBuf::from);
    let folder = named.or_else(|| dirs::data_dir().map(|d| d.join("curio-server"))).ok_or("Name the server's data folder with --data")?;
    std::path::absolute(&folder).map_err(|e| format!("{}: {e}", folder.display()))
}

/// A command run as someone else than the server would leave files behind that the server can't read, or can't read the server's.
fn reachable(data: &Path, first: bool) -> R<()> {
    let settings = sharing::path();
    let Ok(found) = std::fs::metadata(&settings) else {
        if first {
            return Ok(());
        }
        return Err(format!("There is no server in {} yet. Start it with curio-server serve, or name its folder with --data.", data.display()));
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let me = unsafe { libc::geteuid() };
        if found.uid() != me && (me == 0 || std::fs::File::open(&settings).is_err()) {
            return Err(format!("The server in {} runs as another user (id {}). Run this as that user, for example with sudo -u.", data.display(), found.uid()));
        }
    }
    let _ = found;
    Ok(())
}

/// The other library on the list with this id, which only a copy has.
fn copy_of<'a>(cfg: &'a AppConfig, path: &Path, id: &str) -> Option<&'a PathBuf> {
    cfg.libraries.iter().find(|p| *p != path && cfg.library_ids.get(*p).is_some_and(|i| i.eq_ignore_ascii_case(id)))
}

/// Notes a library's id on the list, where a `new` one is added. A device asks for libraries by their ids, so a copy of another one there is refused.
fn enlist(path: &Path, id: &str, new: bool) -> R<()> {
    let name = instance::library_name(path);
    let change = |cfg: &mut AppConfig| match copy_of(cfg, path, id) {
        Some(other) => Err(format!("{name} is a copy of {}, which is on the list already. A server keeps only one of them.", other.display())),
        None if !new && !cfg.libraries.iter().any(|p| p == path) => Err(format!("{name} is off the list")),
        None => cfg.change_library(LibraryChange::Add { path: path.to_path_buf(), id: id.into() }),
    };
    if config::change_list(change)?.1 {
        share_all()?;
    }
    Ok(())
}

/// Devices may open every library on the server's list.
fn share_all() -> R<()> {
    let ids: Vec<String> = load_config().for_api().libraries.into_iter().filter_map(|l| l.id).collect();
    sharing::change(|s| {
        s.libraries = ids;
        Ok(())
    })
}
