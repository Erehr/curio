//! A plugin's own copies of the programs it uses, downloaded when somebody asks for them and from the addresses in its manifest alone.

use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{LazyLock, Mutex};
use std::time::Duration;

use sha2::{Digest, Sha256};

use super::manifest::{Manifest, ToolDownloadDecl};
use super::pages::page_id_ok;
use super::tools;
use crate::core::api::jobs::is_running;
use crate::core::import::downloads::{open_public, Failed};
use crate::core::session::pages::unfinished;

const MAX_SUMS: u64 = 1 << 20;
const MAX_PROGRAM: u64 = 512 << 20;
/// A program's first start, with a virus scanner reading all of it.
const FIRST_START: Duration = Duration::from_secs(60);

/// The jobs under way, by plugin and program.
static UNDER_WAY: LazyLock<Mutex<HashMap<(String, String), String>>> = LazyLock::new(Default::default);

fn under_way<T>(f: impl FnOnce(&mut HashMap<(String, String), String>) -> T) -> T {
    f(&mut UNDER_WAY.lock().unwrap_or_else(|e| e.into_inner()))
}

/// The job downloading a program for a plugin, if one is under way. One just cancelled isn't, though its last bytes may still arrive.
pub fn job(plugin: &str, name: &str) -> Option<String> {
    under_way(|all| all.get(&(plugin.to_string(), name.to_string())).cloned()).filter(|job| is_running(job))
}

pub fn begun(plugin: &str, name: &str, job: &str) {
    under_way(|all| all.insert((plugin.to_string(), name.to_string()), job.to_string()));
}

pub fn ended(job: &str) {
    under_way(|all| all.retain(|_, j| j != job));
}

/// Where the program for this system and processor is, if there is one.
pub fn address(d: &ToolDownloadDecl) -> Option<&str> {
    d.files.get(&format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH)).map(String::as_str)
}

/// A program with those that come with it, which are first.
fn programs<'a>(m: &'a Manifest, name: &'a str) -> Result<Vec<(&'a str, &'a ToolDownloadDecl)>, String> {
    let of = |n: &'a str| m.tool_downloads.get(n).filter(|_| page_id_ok(n) && !n.ends_with('.')).map(|d| (n, d)).ok_or_else(|| format!("{} doesn't list {n} in its tool_downloads", m.name));
    let main = of(name)?;
    main.1.with.iter().filter(|n| *n != name).map(|n| of(n)).chain([Ok(main)]).collect()
}

/// Gets the newest copies of a program and of those that come with it. Answers whether any changed.
pub fn download(m: &Manifest, name: &str, stop: &AtomicBool, progress: &dyn Fn(u64, u64)) -> Result<bool, String> {
    let mut changed = false;
    for (name, d) in programs(m, name)? {
        let url = address(d).ok_or_else(|| format!("There is no {name} to download for this system"))?;
        changed |= fetch(name, url, d.sums.as_deref(), &tools::plugin_copy(&m.id, name), stop, progress)?;
    }
    Ok(changed)
}

/// Deletes a plugin's copies of a program and of those that come with it.
pub fn remove(m: &Manifest, name: &str) -> Result<(), String> {
    for (name, _) in programs(m, name)?.into_iter().rev() {
        match std::fs::remove_file(tools::plugin_copy(&m.id, name)) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(in_use(name, &e)),
            _ => {}
        }
    }
    // only when nothing else is in it
    let _ = std::fs::remove_dir(tools::plugin_dir(&m.id));
    Ok(())
}

fn in_use(name: &str, e: &std::io::Error) -> String {
    if e.kind() == std::io::ErrorKind::PermissionDenied { format!("{name} is in use. Try again when it has finished.") } else { format!("Couldn't change {name}: {e}") }
}

fn not_got(name: &str, f: Failed) -> String {
    match f {
        Failed::Status(s) => format!("Couldn't download {name}: the site answered {s}"),
        f => format!("Couldn't download {name}: {}", f.words()),
    }
}

fn sum_of(path: &Path) -> Option<String> {
    let mut hash = Sha256::new();
    std::io::copy(&mut File::open(path).ok()?, &mut hash).ok()?;
    Some(format!("{:x}", hash.finalize()))
}

/// The checksum of `file` in a list as `sha256sum` writes: the sum, spaces, a `*` before the name of a binary file.
fn listed(sums: &str, file: &str) -> Option<String> {
    sums.lines().filter_map(|l| l.trim().split_once(char::is_whitespace)).find(|(_, name)| name.trim_start().trim_start_matches('*') == file).map(|(sum, _)| sum.to_ascii_lowercase())
}

fn fetch(name: &str, url: &str, sums: Option<&str>, to: &Path, stop: &AtomicBool, progress: &dyn Fn(u64, u64)) -> Result<bool, String> {
    let before = sum_of(to);
    let wanted = match sums {
        Some(sums) => {
            let file = url.rsplit('/').next().unwrap_or("");
            let mut list = String::new();
            open_public(sums).map_err(|f| not_got(name, f))?.into_reader().take(MAX_SUMS).read_to_string(&mut list).map_err(|e| not_got(name, Failed::Net(e.to_string())))?;
            Some(listed(&list, file).ok_or_else(|| format!("{file} has no checksum in {sums}"))?)
        }
        None => None,
    };
    if wanted.is_some() && wanted == before {
        return Ok(false);
    }
    let tmp = unfinished(to).map_err(|e| format!("Couldn't save {name}: {e}"))?;
    let got = save(name, url, &tmp, stop, progress).and_then(|sum| {
        if wanted.is_some_and(|w| w != sum) {
            return Err(format!("{name} arrived damaged. Try again."));
        }
        if before.as_ref() == Some(&sum) {
            return Ok(false);
        }
        check(name, &tmp)?;
        std::fs::rename(&tmp, to).map_err(|e| in_use(name, &e))?;
        tools::moved(&tmp, to);
        Ok(true)
    });
    if !matches!(got, Ok(true)) {
        let _ = std::fs::remove_file(&tmp);
    }
    got
}

/// Downloads into `tmp` and answers the checksum of what came.
fn save(name: &str, url: &str, tmp: &Path, stop: &AtomicBool, progress: &dyn Fn(u64, u64)) -> Result<String, String> {
    let failed = |e: std::io::Error| format!("Couldn't save {name}: {e}");
    let resp = open_public(url).map_err(|f| not_got(name, f))?;
    let total = resp.header("content-length").and_then(|l| l.trim().parse().ok()).unwrap_or(0);
    let (mut from, mut file, mut hash) = (resp.into_reader(), File::create(tmp).map_err(failed)?, Sha256::new());
    let (mut buf, mut done) = (vec![0; 256 << 10], 0u64);
    loop {
        if stop.load(Ordering::Relaxed) {
            return Err(Failed::Cancelled.words());
        }
        let n = from.read(&mut buf).map_err(|e| not_got(name, Failed::Net(e.to_string())))?;
        if n == 0 {
            break;
        }
        done += n as u64;
        if done > MAX_PROGRAM {
            return Err(format!("{name} is over {} MB", MAX_PROGRAM >> 20));
        }
        hash.update(&buf[..n]);
        file.write_all(&buf[..n]).map_err(failed)?;
        progress(done, total);
    }
    if total > 0 && done < total {
        return Err(not_got(name, Failed::Net("the connection broke off".into())));
    }
    file.sync_all().map_err(failed)?;
    Ok(format!("{:x}", hash.finalize()))
}

/// Makes it a program, and sees that one Curio knows starts before it takes the place of a copy that does.
fn check(name: &str, path: &Path) -> Result<(), String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).map_err(|e| format!("Couldn't save {name}: {e}"))?;
    }
    match tools::tool(name) {
        Some(t) if tools::version_within(t, path, FIRST_START).is_none() => Err(format!("{name} doesn't start on this computer")),
        _ => Ok(()),
    }
}
