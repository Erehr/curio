//! Runs the scripts of a page without a window, in a JavaScript engine that is part of the program (QuickJS). `browser.js` gives them what they need of a browser: messages, timers, addresses and the page's own files. A page that draws or measures doesn't work here.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use base64::Engine;
use crossbeam_channel::{Receiver, RecvTimeoutError, Sender};
use rquickjs::loader::{ImportAttributes, Loader, Resolver};
use rquickjs::module::Declared;
use rquickjs::promise::PromiseState;
use rquickjs::{qjs, ArrayBuffer, CatchResultExt, Context, Ctx, Error, Function, Module, Object, Promise, Runtime, Value};
use serde_json::{json, Value as Json};

const BROWSER: &str = include_str!("browser.js");

const MEMORY: usize = 256 << 20;
/// What scripts may take of the thread's stack, which is larger.
const STACK: usize = 1 << 20;
const THREAD_STACK: usize = 8 << 20;
/// The longest a page may compute without a pause.
const LONGEST: Duration = Duration::from_secs(30);

pub struct Page {
    pub address: String,
    pub html: String,
    pub language: String,
}

/// The part of a file a page asks for, `to` being its last byte.
#[derive(Clone, Copy)]
pub struct Part {
    pub from: u64,
    pub to: Option<u64>,
}

/// What an address of a page answers, with the status a web server would give.
pub struct File {
    pub status: u16,
    pub bytes: Vec<u8>,
    pub kind: String,
}

/// Curio's side of a page.
pub trait Outside: Send + Sync {
    /// None for an address that isn't the page's own.
    fn file(&self, address: &str, part: Option<Part>) -> Option<File>;
    /// A message the page posted to the window around it.
    fn said(self: Arc<Self>, message: Json);
    fn log(&self, level: &str, text: &str);
    /// Its scripts have run, or it can't go on and why.
    fn went(&self, how: Result<(), String>);
}

/// Starts the page on a thread of its own, which ends once the sender is gone. What is sent to it reaches it as messages of the window around it.
pub fn start(page: Page, outside: Arc<dyn Outside>) -> std::io::Result<Sender<Json>> {
    let (tell, heard) = crossbeam_channel::unbounded();
    std::thread::Builder::new().name("page".into()).stack_size(THREAD_STACK).spawn(move || {
        if let Err(e) = run(&page, &outside, &heard) {
            outside.went(Err(e));
        }
    })?;
    Ok(tell)
}

fn run(page: &Page, outside: &Arc<dyn Outside>, heard: &Receiver<Json>) -> Result<(), String> {
    let failed = |e: Error| e.to_string();
    let runtime = Runtime::new().map_err(failed)?;
    runtime.set_memory_limit(MEMORY);
    runtime.set_max_stack_size(STACK);
    runtime.set_loader(Files(outside.clone()), Files(outside.clone()));
    let began = Rc::new(Cell::new(Instant::now()));
    let clock = began.clone();
    runtime.set_interrupt_handler(Some(Box::new(move || clock.get().elapsed() > LONGEST)));
    // a promise refused before someone minds it is only told of when nobody did by the end of the turn
    let refused: Rc<RefCell<Vec<(usize, String)>>> = Rc::default();
    let all = refused.clone();
    runtime.set_host_promise_rejection_tracker(Some(Box::new(move |_, promise, why, minded| {
        let which = unsafe { qjs::JS_VALUE_GET_PTR(promise.as_raw()) } as usize;
        let mut all = all.borrow_mut();
        if !minded {
            all.push((which, words(&why)));
        } else if let Some(at) = all.iter().rposition(|(p, _)| *p == which) {
            // the last, as a new promise may be where one was that is gone
            all.remove(at);
        }
    })));
    let context = Context::full(&runtime).map_err(failed)?;
    context.with(|ctx| {
        let entered = || began.set(Instant::now());
        // what a call leaves behind runs before anything else does
        let settle = || -> Result<(), String> {
            while let Err(e) = ctx.drain_jobs() {
                outside.log("error", &e.into_value(&ctx).map_or_else(|_| e.to_string(), |v| words(&v)));
                if began.get().elapsed() > LONGEST {
                    break;
                }
            }
            for (_, why) in refused.borrow_mut().drain(..) {
                outside.log("error", &format!("Not caught: {why}"));
            }
            if began.get().elapsed() > LONGEST { Err("It took too long".into()) } else { Ok(()) }
        };
        let browser: Function = ctx.eval(BROWSER).catch(&ctx).map_err(|e| e.to_string())?;
        let about = Object::new(ctx.clone()).map_err(failed)?;
        for (name, value) in [("address", page.address.as_str()), ("language", page.language.as_str()), ("agent", AGENT)] {
            about.set(name, value).map_err(failed)?;
        }
        let made: Object = browser.call((natives(&ctx, outside).map_err(failed)?, about)).catch(&ctx).map_err(|e| e.to_string())?;
        let function = |name: &str| made.get::<_, Function>(name).map_err(failed);
        let (hear, turn, next, loaded, leave) = (function("hear")?, function("turn")?, function("next")?, function("loaded")?, function("leave")?);
        let mut starting: Vec<Promise> = vec![];
        for script in scripts_of(&page.html) {
            entered();
            starting.extend(evaluate(&ctx, &page.address, script, outside)?);
            settle()?;
        }
        let mut ready = false;
        loop {
            entered();
            turn.call::<_, ()>(()).catch(&ctx).map_err(|e| e.to_string())?;
            settle()?;
            if !ready {
                if let Some(Err(e)) = starting.iter().filter_map(|p| p.result::<Value>()).find(|r| r.is_err()).map(|r| r.catch(&ctx).map(|_| ()).map_err(|e| e.to_string())) {
                    return Err(e);
                }
                if starting.iter().all(|p| p.state() == PromiseState::Resolved) {
                    ready = true;
                    loaded.call::<_, ()>(()).catch(&ctx).map_err(|e| e.to_string())?;
                    settle()?;
                    outside.went(Ok(()));
                    continue;
                }
            }
            // asked last, as what the timers set off may have set others
            let next: f64 = next.call(()).catch(&ctx).map_err(|e| e.to_string())?;
            let got = if next < 0.0 { heard.recv().map_err(RecvTimeoutError::from) } else { heard.recv_timeout(Duration::from_millis(next as u64)) };
            match got {
                Ok(message) => {
                    entered();
                    hear.call::<_, ()>((message.to_string(),)).catch(&ctx).map_err(|e| e.to_string())?;
                    settle()?;
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => {
                    entered();
                    let _ = leave.call::<_, ()>(());
                    let _ = settle();
                    return Ok(());
                }
            }
        }
    })
}

#[cfg(windows)]
const AGENT: &str = concat!("Mozilla/5.0 (Windows NT 10.0; Win64; x64) Curio/", env!("CURIO_VERSION"));
#[cfg(target_os = "macos")]
const AGENT: &str = concat!("Mozilla/5.0 (Macintosh) Curio/", env!("CURIO_VERSION"));
#[cfg(not(any(windows, target_os = "macos")))]
const AGENT: &str = concat!("Mozilla/5.0 (X11; Linux) Curio/", env!("CURIO_VERSION"));

fn words(v: &Value) -> String {
    match v.as_exception() {
        Some(e) => e.to_string(),
        None => v.as_string().and_then(|s| s.to_string().ok()).unwrap_or_else(|| format!("{v:?}")),
    }
}

/// A script of a page.
struct Script {
    module: bool,
    /// Its address, or what it says.
    from: Result<String, String>,
}

/// A page's scripts in the order they run: modules wait for the others.
fn scripts_of(html: &str) -> Vec<Script> {
    let tag = regex::Regex::new(r"(?is)<!--.*?-->|<script\b([^>]*)>(.*?)</script\s*>").expect("a pattern");
    let of = |name: &str, attributes: &str| {
        let found = regex::Regex::new(&format!(r#"(?i)(?:^|\s){name}\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s"'>]+))"#)).expect("a pattern").captures(attributes)?;
        (1..=3).find_map(|i| found.get(i)).map(|m| m.as_str().to_string())
    };
    let mut all: Vec<Script> = tag
        .captures_iter(html)
        .filter_map(|c| {
            let attributes = c.get(1)?.as_str();
            let kind = of("type", attributes).unwrap_or_default().to_lowercase();
            let known = matches!(kind.as_str(), "" | "module" | "text/javascript" | "application/javascript");
            known.then(|| Script { module: kind == "module", from: of("src", attributes).map_or_else(|| Err(c[2].to_string()), Ok) })
        })
        .collect();
    all.sort_by_key(|s| s.module);
    all
}

/// Runs one, and gives the promise a module leaves until all it waits for is there.
fn evaluate<'js>(ctx: &Ctx<'js>, page: &str, script: Script, outside: &Arc<dyn Outside>) -> Result<Option<Promise<'js>>, String> {
    let (address, text) = match script.from {
        Err(text) => (page.to_string(), text),
        Ok(src) => {
            let address = joined(page, &src).ok_or_else(|| format!("{src} isn't an address"))?;
            let Some(f) = outside.file(&address, None).filter(|f| f.status == 200) else { return Err(format!("{address} can't be loaded")) };
            (address, String::from_utf8_lossy(&f.bytes).into_owned())
        }
    };
    if !script.module {
        ctx.eval::<(), _>(text).catch(ctx).map_err(|e| e.to_string())?;
        return Ok(None);
    }
    let started = module(ctx, &address, text).and_then(Module::eval).catch(ctx).map_err(|e| e.to_string())?;
    Ok(Some(started.1))
}

fn module<'js>(ctx: &Ctx<'js>, address: &str, text: String) -> rquickjs::Result<Module<'js, Declared>> {
    let m = Module::declare(ctx.clone(), address, text)?;
    m.meta()?.set("url", address)?;
    Ok(m)
}

fn joined(base: &str, rel: &str) -> Option<String> {
    url::Url::parse(base).ok()?.join(rel).ok().map(String::from)
}

/// The modules a page imports, by their addresses.
struct Files(Arc<dyn Outside>);

impl Resolver for Files {
    fn resolve<'js>(&mut self, _: &Ctx<'js>, base: &str, name: &str, _: Option<ImportAttributes<'js>>) -> rquickjs::Result<String> {
        let names = ["./", "../", "/"].iter().any(|s| name.starts_with(s)) || url::Url::parse(name).is_ok();
        names.then(|| joined(base, name)).flatten().ok_or_else(|| Error::new_resolving_message(base, name, "A module is named by its address, such as ./text.js"))
    }
}

impl Loader for Files {
    fn load<'js>(&mut self, ctx: &Ctx<'js>, name: &str, _: Option<ImportAttributes<'js>>) -> rquickjs::Result<Module<'js, Declared>> {
        match self.0.file(name, None) {
            Some(f) if f.status == 200 => module(ctx, name, String::from_utf8_lossy(&f.bytes).into_owned()),
            _ => Err(Error::new_loading_message(name, "There is no such file")),
        }
    }
}

/// An address in its parts, as a page's `URL` gives them.
fn parts(u: &url::Url) -> String {
    use url::quirks as q;
    json!({
        "href": q::href(u), "origin": q::origin(u), "protocol": q::protocol(u), "username": q::username(u), "password": q::password(u), "host": q::host(u),
        "hostname": q::hostname(u), "port": q::port(u), "pathname": q::pathname(u), "search": q::search(u), "hash": q::hash(u),
    })
    .to_string()
}

fn changed(href: &str, part: &str, value: &str) -> String {
    use url::quirks as q;
    let Ok(mut u) = url::Url::parse(href) else { return "null".into() };
    // one that isn't allowed leaves the address as it is, as in a browser
    let _ = match part {
        "protocol" => q::set_protocol(&mut u, value),
        "username" => q::set_username(&mut u, value),
        "password" => q::set_password(&mut u, value),
        "host" => q::set_host(&mut u, value),
        "hostname" => q::set_hostname(&mut u, value),
        "port" => q::set_port(&mut u, value),
        "pathname" => {
            q::set_pathname(&mut u, value);
            Ok(())
        }
        "search" => {
            q::set_search(&mut u, value);
            Ok(())
        }
        "hash" => {
            q::set_hash(&mut u, value);
            Ok(())
        }
        _ => Ok(()),
    };
    parts(&u)
}

fn held(bytes: &ArrayBuffer) -> Vec<u8> {
    // no script runs until they are copied
    unsafe { bytes.as_bytes() }.unwrap_or_default().to_vec()
}

/// What `browser.js` asks of Curio.
fn natives<'js>(ctx: &Ctx<'js>, outside: &Arc<dyn Outside>) -> rquickjs::Result<Object<'js>> {
    let o = Object::new(ctx.clone())?;
    let (said, logged, files) = (outside.clone(), outside.clone(), outside.clone());
    o.set("said", Function::new(ctx.clone(), move |text: String| {
        if let Ok(message) = serde_json::from_str(&text) {
            said.clone().said(message);
        }
    })?)?;
    o.set("log", Function::new(ctx.clone(), move |level: String, text: String| logged.log(&level, &text))?)?;
    o.set("file", Function::new(ctx.clone(), move |ctx: Ctx<'js>, address: String, from: f64, to: f64| -> rquickjs::Result<Option<Object<'js>>> {
        let part = (from >= 0.0).then_some(Part { from: from as u64, to: (to >= 0.0).then_some(to as u64) });
        let Some(f) = files.file(&address, part) else { return Ok(None) };
        let file = Object::new(ctx.clone())?;
        file.set("status", f.status)?;
        file.set("type", f.kind)?;
        file.set("bytes", ArrayBuffer::new(ctx, f.bytes)?)?;
        Ok(Some(file))
    })?)?;
    o.set("address", Function::new(ctx.clone(), |href: String, base: String| {
        let base = url::Url::parse(&base).ok();
        url::Url::options().base_url(base.as_ref()).parse(&href).ok().map(|u| parts(&u))
    })?)?;
    o.set("change", Function::new(ctx.clone(), |href: String, part: String, value: String| changed(&href, &part, &value))?)?;
    o.set("query", Function::new(ctx.clone(), |text: String| json!(url::form_urlencoded::parse(text.as_bytes()).collect::<Vec<_>>()).to_string())?)?;
    o.set("unquery", Function::new(ctx.clone(), |pairs: String| {
        let pairs: Vec<(String, String)> = serde_json::from_str(&pairs).unwrap_or_default();
        url::form_urlencoded::Serializer::new(String::new()).extend_pairs(pairs).finish()
    })?)?;
    o.set("encode", Function::new(ctx.clone(), |ctx: Ctx<'js>, text: String| ArrayBuffer::new(ctx, text.into_bytes()))?)?;
    o.set("decode", Function::new(ctx.clone(), |bytes: ArrayBuffer<'js>| String::from_utf8_lossy(&held(&bytes)).trim_start_matches('\u{feff}').to_string())?)?;
    o.set("base64", Function::new(ctx.clone(), |bytes: ArrayBuffer<'js>| base64::engine::general_purpose::STANDARD.encode(held(&bytes)))?)?;
    o.set("unbase64", Function::new(ctx.clone(), |ctx: Ctx<'js>, text: String| base64::engine::general_purpose::STANDARD.decode(text).ok().map(|b| ArrayBuffer::new(ctx, b)).transpose())?)?;
    o.set("uuid", Function::new(ctx.clone(), || uuid::Uuid::new_v4().to_string())?)?;
    o.set("random", Function::new(ctx.clone(), |ctx: Ctx<'js>, size: usize| {
        let mut bytes = Vec::with_capacity(size);
        while bytes.len() < size {
            let seed = [uuid::Uuid::new_v4().into_bytes(), uuid::Uuid::new_v4().into_bytes()].concat();
            bytes.extend_from_slice(blake3::hash(&seed).as_bytes());
        }
        bytes.truncate(size);
        ArrayBuffer::new(ctx, bytes)
    })?)?;
    Ok(o)
}
