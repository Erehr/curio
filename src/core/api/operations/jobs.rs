//! Jobs: started, followed, finished and cancelled through the API.

use std::path::{Path, PathBuf};
use std::time::Duration;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{json, Value};
use crate::core::api::{ApiError, ApiResult, CallerKind, Ctx, Perm};
use crate::core::api::operations::bad;
use crate::core::api::operations::libraries::Nothing;
use crate::core::api::operations::done;
use crate::core::api::operations::not_found;
use crate::core::api::operations::plugin_data::plugin_id;

#[derive(Deserialize, JsonSchema)]
pub(super) struct JobStart {
    /// Shown in Curio's status area.
    title: String,
    /// How much there is to do, in any unit; 0 or none when it isn't known.
    #[serde(default)]
    total: Option<f64>,
    /// Seconds without a job.update after which the job counts as interrupted, as when the page doing it was closed; the next job.update goes on with it. Without it, a job runs until job.finish.
    #[serde(default)]
    timeout: Option<u64>,
}

pub(super) fn job_start(c: &Ctx, p: JobStart) -> ApiResult {
    let timeout = p.timeout.map(|s| Duration::from_secs(s.clamp(1, 24 * 3600)));
    let (id, _) = crate::core::api::jobs::start_with(c.host.events(), c.caller.plugin.as_deref(), &p.title, p.total.unwrap_or(0.0), timeout);
    Ok(json!({ "job": id }))
}

#[derive(Deserialize, JsonSchema)]
pub(super) struct JobUpdate {
    job: String,
    #[serde(default)]
    done: Option<f64>,
    #[serde(default)]
    total: Option<f64>,
    /// A line on what it is doing now.
    #[serde(default)]
    text: Option<String>,
}

/// A plugin reaches its own jobs only; the window and scripts reach every one.
fn job_owner(c: &Ctx) -> Option<String> {
    c.caller.plugin.clone()
}

pub(super) fn job_update(c: &Ctx, p: JobUpdate) -> ApiResult {
    let cancelled = crate::core::api::jobs::progress(&p.job, job_owner(c).as_deref(), p.done, p.total, p.text.as_deref()).map_err(not_found)?;
    Ok(json!({ "cancelled": cancelled }))
}

#[derive(Deserialize, JsonSchema)]
pub(super) struct JobFinish {
    job: String,
    /// What the job made, kept for job.get for ten minutes.
    #[serde(default)]
    result: Option<Value>,
    /// What went wrong; the job is then failed.
    #[serde(default)]
    error: Option<String>,
}

pub(super) fn job_finish(c: &Ctx, p: JobFinish) -> ApiResult {
    crate::core::api::jobs::finish(&p.job, job_owner(c).as_deref(), p.result, p.error).map_err(not_found)?;
    Ok(done())
}

#[derive(Deserialize, JsonSchema)]
pub(super) struct JobId {
    job: String,
}

pub(super) fn job_cancel(c: &Ctx, p: JobId) -> ApiResult {
    crate::core::api::jobs::cancel(&p.job, job_owner(c).as_deref()).map_err(not_found)?;
    let mut queue = None;
    let _ = c.host.with_library(&mut |lib| queue = lib.open_downloads());
    if let Some(q) = queue {
        q.cancel_job(&p.job);
    }
    Ok(done())
}

pub(super) fn job_list(c: &Ctx, _: Nothing) -> ApiResult {
    Ok(Value::Array(crate::core::api::jobs::list(job_owner(c).as_deref())))
}

pub(super) fn job_get(c: &Ctx, p: JobId) -> ApiResult {
    crate::core::api::jobs::get(&p.job, job_owner(c).as_deref()).map_err(not_found)
}

#[derive(Deserialize, JsonSchema)]
pub(super) struct ProcessRun {
    /// A program and its arguments; a first element naming a file in the plugin's folder runs that file (`["bin/convert", "--fast"]`), anything else is looked for on the system's path.
    #[serde(default)]
    program: Option<Vec<String>>,
    /// A tool Curio finds, which the plugin lists in its `tools`: ffmpeg, ffprobe, yt-dlp, gallery-dl, exiftool, magick or 7z.
    #[serde(default)]
    tool: Option<String>,
    /// The tool's arguments.
    #[serde(default)]
    args: Vec<String>,
    /// Text given to the program on its input.
    #[serde(default)]
    stdin: Option<String>,
    /// Shown in Curio's status area; the program's name without it.
    #[serde(default)]
    title: Option<String>,
    /// Answer when the program ends, waiting up to two minutes, with its exit code and output.
    #[serde(default)]
    wait: bool,
    /// Seconds before the program is stopped: an hour unless set, at most a day.
    #[serde(default)]
    timeout: Option<u64>,
    /// Running download id owned by this plugin; reuses a per-download working folder so retries resume partial files, and is required to substitute `{cookies}` in `args` other than addresses with a temporary Netscape `cookies.txt` file (needs the `cookies` permission).
    #[serde(default)]
    download: Option<String>,
}

/// What a run keeps of each pipe for its result.
const RUN_KEEP: usize = 1 << 20;

/// A cookie file this old belongs to a program that has read it, or to a run that was cut short.
const COOKIES_OLD: Duration = Duration::from_secs(10 * 60);

const RUN_WAIT: Duration = Duration::from_secs(120);

/// Where runs work, one folder each; folders a day old go when the next run starts.
pub(super) fn runs_dir() -> PathBuf {
    std::env::temp_dir().join("curio-runs")
}

fn is_safe_download_id(id: &str) -> bool {
    id.starts_with("dl-") && id.len() > 3 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// Paths a caller may name with `files.write` alone are in the folders of its own plugin's runs (or its running download's reusable folder); any other path needs `files.outside`.
pub(super) fn may_name(c: &Ctx, paths: &[String]) -> Result<(), ApiError> {
    if c.caller.may(Perm::FilesOutside) {
        return Ok(());
    }
    let runs = std::fs::canonicalize(runs_dir()).ok();
    let own = |p: &String| -> bool {
        let (Some(plugin), Some(runs), Ok(p)) = (c.caller.plugin.as_deref(), runs.as_ref(), std::fs::canonicalize(p)) else { return false };
        let Ok(rel) = p.strip_prefix(runs) else { return false };
        let Some(first) = rel.components().next().and_then(|j| j.as_os_str().to_str()) else { return false };
        if is_safe_download_id(first) {
            let mut allowed = false;
            let _ = c.host.with_library(&mut |lib| {
                let q = lib.downloads(&c.host.data_dir(), c.host.events());
                allowed = q.owns_running(first, plugin);
            });
            return allowed;
        }
        crate::core::api::jobs::get(first, Some(plugin)).is_ok()
    };
    if paths.iter().all(own) {
        return Ok(());
    }
    Err(ApiError::new("not_allowed", format!("Files outside the library need the files.outside permission, which {} doesn't have", c.caller.name)))
}

/// Empties run folders after a download ends; a per-download folder is removed only when `download` is given so retries after failure or cancel keep `.part` files.
pub(crate) fn empty_runs(jobs: Vec<String>, failed: bool, download: Option<String>) {
    if jobs.is_empty() && download.is_none() {
        return;
    }
    std::thread::spawn(move || {
        for job in &jobs {
            let dir = runs_dir().join(job);
            for _ in 0..20 {
                let gone = !crate::core::api::jobs::is_running(job) && if failed { remove_parts(&dir) } else { std::fs::remove_dir_all(&dir).is_ok() };
                if gone || !dir.exists() {
                    break;
                }
                std::thread::sleep(Duration::from_secs(1));
            }
        }
        if let Some(dl_id) = download.filter(|s| is_safe_download_id(s)) {
            let dir = runs_dir().join(&dl_id);
            for _ in 0..20 {
                let idle = jobs.iter().all(|j| !crate::core::api::jobs::is_running(j));
                if idle && (!dir.exists() || std::fs::remove_dir_all(&dir).is_ok()) {
                    break;
                }
                std::thread::sleep(Duration::from_secs(1));
            }
        }
    });
}

/// Removes reusable per-download folders when their queue records are removed or cleared.
pub(crate) fn remove_download_dirs(ids: Vec<String>) {
    let dirs: Vec<PathBuf> = ids.into_iter().filter(|id| is_safe_download_id(id)).map(|id| runs_dir().join(id)).filter(|d| d.exists()).collect();
    if dirs.is_empty() {
        return;
    }
    std::thread::spawn(move || {
        for dir in dirs {
            for _ in 0..10 {
                if !dir.exists() || std::fs::remove_dir_all(&dir).is_ok() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(500));
            }
        }
    });
}

fn dir_stale(dir: &Path, cutoff: std::time::SystemTime) -> bool {
    let newest = walkdir::WalkDir::new(dir).max_depth(2).into_iter().flatten().filter_map(|e| e.metadata().ok().and_then(|m| m.modified().ok())).max();
    newest.is_some_and(|t| t < cutoff)
}

fn remove_parts(dir: &Path) -> bool {
    let part = |name: &str| name.ends_with(".part") || name.ends_with(".ytdl") || name.contains(".part-Frag");
    let mut all = true;
    for e in walkdir::WalkDir::new(dir).into_iter().flatten() {
        if e.file_type().is_file() && part(&e.file_name().to_string_lossy()) {
            all &= std::fs::remove_file(e.path()).is_ok();
        }
    }
    all
}

/// What runs left behind when Curio ended in the middle of one: cleared now, and once the cookie files another process may have just written are old enough.
pub(crate) fn sweep_runs() {
    std::thread::spawn(|| {
        clear_old_runs();
        std::thread::sleep(COOKIES_OLD + Duration::from_secs(60));
        clear_old_runs();
    });
}

fn clear_old_runs() {
    let Ok(rd) = std::fs::read_dir(runs_dir()) else { return };
    let now = std::time::SystemTime::now();
    for e in rd.flatten() {
        let name = e.file_name();
        let name = name.to_string_lossy();
        // a program reads its cookies when it starts, and a running job keeps its own
        let keep = if let Some(job) = name.strip_suffix(".cookies.txt") {
            if crate::core::api::jobs::is_running(job) {
                continue;
            }
            COOKIES_OLD
        } else {
            Duration::from_secs(24 * 3600)
        };
        let path = e.path();
        if path.is_dir() {
            if name.starts_with("job-") && crate::core::api::jobs::is_running(&name) {
                continue;
            }
            if dir_stale(&path, now - keep) {
                let _ = std::fs::remove_dir_all(path);
            }
        } else if e.metadata().and_then(|m| m.modified()).is_ok_and(|t| t < now - keep) {
            let _ = std::fs::remove_file(path);
        }
    }
}

pub(super) fn process_run(c: &Ctx, p: ProcessRun) -> ApiResult {
    let id = plugin_id(c)?;
    let mut found = None;
    let _ = c.host.with_library(&mut |lib| found = lib.plugins().into_iter().find(|x| x.manifest.id == id));
    let plugin = found.ok_or_else(|| ApiError::new("not_allowed", format!("The plugin {id} isn't loaded")))?;
    let (mut argv, name) = match (p.program, p.tool) {
        (Some(prog), None) if !prog.is_empty() => {
            let name = Path::new(&prog[0]).file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
            (plugin.resolve(&prog), name)
        }
        (None, Some(t)) => {
            let tool = crate::core::plugins::tools::tool(&t).ok_or_else(|| bad(format!("Curio doesn't know a tool called {t}")))?;
            if !plugin.manifest.tools.iter().any(|x| x == tool.name) {
                return Err(ApiError::new("not_allowed", format!("{} doesn't list {} in its tools", plugin.manifest.name, tool.name)));
            }
            let path = crate::core::plugins::tools::find(tool.name).ok_or_else(|| ApiError::new("not_found", format!("{} isn't on this computer; Settings › Plugins › Tools says where to get it", tool.title)))?;
            let mut v = vec![path.to_string_lossy().to_string()];
            v.extend(p.args.iter().cloned());
            (v, tool.title.to_string())
        }
        _ => return Err(bad("Give either `program` or `tool`")),
    };
    let dl_id = p.download.as_deref().map(str::trim).filter(|s| !s.is_empty());
    // an address may hold the same letters, and would tell its site where the file is
    let names_cookies = |a: &str| a.contains("{cookies}") && !a.contains("://");
    let wants_cookies = argv.iter().skip(1).any(|a| names_cookies(a));
    let mut owned_dl = false;
    let cookie_text = if wants_cookies {
        let dl_id = dl_id.ok_or_else(|| bad("Using `{cookies}` requires `download` naming a running download"))?;
        if !c.caller.may(Perm::Cookies) {
            return Err(ApiError::new("not_allowed", format!("Using browser cookies needs the cookies permission, which {} doesn't have", c.caller.name)));
        }
        let mut res: Option<Result<Option<String>, String>> = None;
        let _ = c.host.with_library(&mut |lib| {
            let q = lib.downloads(&c.host.data_dir(), c.host.events());
            res = Some(q.cookies_for_plugin(dl_id, &id));
        });
        let text = res.ok_or_else(|| ApiError::new("no_library", "No library open"))?.map_err(|e| ApiError::new("not_allowed", e))?;
        owned_dl = is_safe_download_id(dl_id);
        Some(text.ok_or_else(|| bad("That download has no cookies"))?)
    } else {
        if let Some(dl_id) = dl_id.filter(|s| is_safe_download_id(s)) {
            let _ = c.host.with_library(&mut |lib| {
                let q = lib.downloads(&c.host.data_dir(), c.host.events());
                owned_dl = q.owns_running(dl_id, &id);
            });
        }
        None
    };
    clear_old_runs();
    let title = p.title.filter(|t| !t.trim().is_empty()).unwrap_or_else(|| name.clone());
    let (job, stop) = crate::core::api::jobs::start(c.host.events(), Some(&id), &title, 0.0);
    let folder = match (dl_id, owned_dl) {
        (Some(dl_id), true) => runs_dir().join(dl_id),
        _ => runs_dir().join(&job),
    };
    if let Err(e) = std::fs::create_dir_all(&folder) {
        let _ = crate::core::api::jobs::finish(&job, None, None, Some(e.to_string()));
        return Err(ApiError::new("failed", format!("Couldn't make the run's folder: {e}")));
    }
    let mut cookie_guard = crate::core::import::downloads::RemoveOnDrop(None);
    if let Some(text) = cookie_text {
        // Keep the temporary cookie jar outside `CURIO_RUN_FOLDER` so `download.file` and `may_name` cannot import it.
        let cookie_path = runs_dir().join(format!("{job}.cookies.txt"));
        if let Err(e) = crate::core::import::downloads::write_private_file(&cookie_path, text.as_bytes()) {
            let _ = crate::core::api::jobs::finish(&job, None, None, Some(e.to_string()));
            return Err(ApiError::new("failed", format!("Couldn't write temporary cookies file: {e}")));
        }
        let path_str = cookie_path.to_string_lossy().to_string();
        for arg in argv.iter_mut().skip(1) {
            if names_cookies(arg) {
                *arg = arg.replace("{cookies}", &path_str);
            }
        }
        cookie_guard.0 = Some(cookie_path);
    }
    let timeout = Duration::from_secs(p.timeout.unwrap_or(3600).clamp(1, 24 * 3600));
    let (tx, rx) = crossbeam_channel::bounded::<Value>(1);
    let (job2, folder2, plugin_id) = (job.clone(), folder.clone(), id.clone());
    let stdin = p.stdin;
    std::thread::spawn(move || {
        let _cookie_guard = cookie_guard;
        let token = crate::core::api::programs::issue(&plugin_id);
        let mut env = token.env.clone();
        env.push(("CURIO_JOB".into(), job2.clone()));
        env.push(("CURIO_RUN_FOLDER".into(), folder2.to_string_lossy().to_string()));
        env.extend(crate::core::plugins::tools::path_with_own().map(|p| ("PATH".into(), p)));
        let mut held: [(Vec<String>, std::time::Instant); 2] = [(Vec::new(), std::time::Instant::now()), (Vec::new(), std::time::Instant::now())];
        let flush = |k: usize, lines: Vec<String>| crate::core::api::jobs::output(&job2, if k == 0 { "stdout" } else { "stderr" }, lines);
        let mut each = |pipe: crate::core::system::process::Pipe, line: &str| {
            let k = if pipe == crate::core::system::process::Pipe::Out { 0 } else { 1 };
            held[k].0.push(line.chars().take(4000).collect());
            if held[k].0.len() >= 50 || held[k].1.elapsed() >= Duration::from_millis(200) {
                flush(k, std::mem::take(&mut held[k].0));
                held[k].1 = std::time::Instant::now();
            }
        };
        let r = crate::core::system::process::run_lines(&argv[0], &argv[1..], stdin.as_deref().map(str::as_bytes), Some(&folder2), &env, timeout, &stop, &mut each, RUN_KEEP);
        drop(_cookie_guard);
        for (k, (lines, _)) in held.into_iter().enumerate() {
            if !lines.is_empty() {
                flush(k, lines);
            }
        }
        drop(token);
        let folder_s = folder2.to_string_lossy().to_string();
        let (result, error) = match r {
            Ok(out) => {
                let error = match out.status {
                    _ if out.stopped => None,
                    Some(0) => None,
                    code => Some(format!("{name} exited with {}: {}", code.map(|c| c.to_string()).unwrap_or_else(|| "a signal".into()), out.stderr.lines().last().unwrap_or("").trim())),
                };
                (Some(json!({"code": out.status, "stdout": out.stdout, "stderr": out.stderr, "folder": folder_s})), error)
            }
            Err(e) => (Some(json!({"folder": folder_s})), Some(e)),
        };
        let _ = crate::core::api::jobs::finish(&job2, None, result, error);
        let _ = tx.send(crate::core::api::jobs::get(&job2, None).unwrap_or_default());
    });
    let folder = folder.to_string_lossy().to_string();
    if !p.wait {
        return Ok(json!({"job": job, "folder": folder, "state": "running"}));
    }
    match rx.recv_timeout(RUN_WAIT) {
        Ok(j) => Ok(json!({"job": job, "folder": folder, "state": j["state"], "code": j["result"]["code"], "stdout": j["result"]["stdout"], "stderr": j["result"]["stderr"], "error": j["error"]})),
        Err(_) => Ok(json!({"job": job, "folder": folder, "state": "running"})),
    }
}

pub(super) fn tool_list(c: &Ctx, _: Nothing) -> ApiResult {
    // where programs are says something about the computer, so only callers that may run them learn it
    let paths = c.caller.kind == CallerKind::Window || c.caller.may(Perm::Exec);
    Ok(Value::Array(crate::core::plugins::tools::TOOLS.iter().map(|t| crate::core::plugins::tools::describe(t, paths)).collect()))
}
