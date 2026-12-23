//! The options of downloader plugins a window on another device may see and change: choices and switches the plugin declares. What is typed, such as keys, passwords and program flags, stays with this computer's own window.

use std::collections::HashMap;
use std::path::Path;

use serde_json::{Map, Value};

use crate::core::api::operations::plugin_data::{change_plugin_settings, read_plugin_settings};
use crate::core::plugins::contributions::downloader_key;
use crate::core::plugins::manifest::{DownloaderDecl, DownloaderOptionDecl};
use crate::core::session::Session;

type R<T> = Result<T, String>;

/// The options set, by downloader (`<plugin>/<id>`) and option; one left as the plugin has it is missing.
pub(crate) fn options(s: &Session, dir: &Path) -> R<HashMap<String, Map<String, Value>>> {
    let all = s.with_lib(|l| Ok(l.contributions().downloaders.clone()))?;
    let set = |plugin: &str, d: &DownloaderDecl| {
        let saved = read_plugin_settings(dir, plugin);
        let of = |o: &DownloaderOptionDecl| Some((o.key.clone(), saved.get(d.section())?.get(&o.key).filter(|v| o.offers(v))?.clone()));
        d.options.iter().filter_map(of).collect()
    };
    Ok(all.iter().filter(|(_, d)| !d.options.is_empty()).map(|(plugin, d)| (downloader_key(plugin, &d.id), set(plugin, d))).collect())
}

pub(crate) fn set_option(s: &Session, dir: &Path, key: &str, option: &str, value: Value) -> R<()> {
    let (plugin, section) = s.with_lib(|l| {
        let all = l.contributions();
        let (plugin, d) = all.downloaders.iter().find(|(p, d)| downloader_key(p, &d.id) == key).ok_or_else(|| format!("Downloader {key} isn't active"))?;
        if !d.options.iter().any(|o| o.key == option && o.offers(&value)) {
            return Err(format!("{} has no such value for {option}", d.title));
        }
        Ok((plugin.clone(), d.section().to_string()))
    })?;
    change_plugin_settings(dir, &plugin, |all| {
        let of = all.entry(section).or_insert_with(|| Value::Object(Map::new()));
        if !of.is_object() {
            *of = Value::Object(Map::new());
        }
        of[option] = value;
    })
    .map(|_| ())
}
