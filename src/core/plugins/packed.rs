//! Plugins in a ZIP file: one plugin, or a repository with several. What is unpacked goes into the folder of plugins for every library (`config::plugin_dirs`).

use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

use zip::ZipArchive;

use crate::core::plugins::loading::{compatibility_problem, parse_manifest};
use crate::core::plugins::manifest::{Manifest, Source};
use crate::core::plugins::pages::own_folder;

const MANIFEST: &str = "plugin.json";
/// How deep a plugin's folder may lie: the ZIP of a repository has a folder around all of them.
const DEEPEST: usize = 3;
const MANIFEST_MOST: u64 = 4 << 20;
/// The most one plugin may take unpacked, against a ZIP made to fill the drive.
const MOST: u64 = 2 << 30;

pub(crate) struct Packed {
    zip: ZipArchive<File>,
    pub(crate) found: Vec<Found>,
}

pub(crate) struct Found {
    pub(crate) manifest: Manifest,
    /// Why this Curio can't use it.
    pub(crate) problem: Option<String>,
    /// Its folder in the ZIP, empty or with a slash at the end.
    folder: String,
}

/// The parts of a name in a ZIP, none for one that leads out of it. Some programs write Windows' backslashes.
fn parts(name: &str) -> Option<Vec<&str>> {
    let all: Vec<&str> = name.split(['/', '\\']).filter(|p| !p.is_empty() && *p != ".").collect();
    let ok = !name.starts_with(['/', '\\']) && !all.is_empty() && all.iter().all(|p| *p != ".." && !p.contains([':', '\0']));
    ok.then_some(all)
}

impl Packed {
    pub(crate) fn open(file: &Path) -> Result<Packed, String> {
        let mut zip = ZipArchive::new(File::open(file).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
        let mut folders: Vec<Vec<String>> = zip.file_names().filter_map(parts).filter(|p| p.last() == Some(&MANIFEST) && p.len() <= DEEPEST + 1).map(|p| p[..p.len() - 1].iter().map(|s| s.to_string()).collect()).collect();
        folders.sort_by(|a, b| a.len().cmp(&b.len()).then_with(|| a.cmp(b)));
        // one within another plugin is that one's own file
        let mut tops: Vec<Vec<String>> = vec![];
        for f in folders {
            if !tops.iter().any(|t| f.starts_with(t)) {
                tops.push(f);
            }
        }
        let mut found = vec![];
        for top in tops {
            let folder: String = top.iter().map(|p| format!("{p}/")).collect();
            let text = read_text(&mut zip, &format!("{folder}{MANIFEST}"))?;
            let read = parse_manifest(&text).map_err(|e| format!("{}{e}", folder));
            let (manifest, problem) = match read {
                Ok(m) => {
                    let problem = compatibility_problem(&m, Source::Native);
                    (m, problem)
                }
                Err(e) => (Manifest { name: top.last().cloned().unwrap_or_default(), ..Default::default() }, Some(e)),
            };
            found.push(Found { manifest, problem, folder });
        }
        Ok(Packed { zip, found })
    }

    /// Puts the plugin `id` into the folder `plugins`, in the place of an older one with that id. The older stays until the new one is whole.
    pub(crate) fn unpack(&mut self, id: &str, plugins: &Path) -> Result<(), String> {
        let folder = self.found.iter().find(|f| f.manifest.id == id && f.problem.is_none()).map(|f| f.folder.clone()).ok_or("That plugin isn't in the ZIP file")?;
        // beside the plugins, as each folder among them is one
        let work = plugins.with_file_name("plugins-adding");
        let _ = std::fs::remove_dir_all(&work);
        let (new, old, to) = (work.join("new"), work.join("old"), plugins.join(own_folder(id)));
        if to.exists() && !to.join(MANIFEST).is_file() {
            // such as the folder of an FFmpeg for Curio
            return Err(format!("{} is in the way and has no plugin", to.display()));
        }
        let done = self.unpack_folder(&folder, &new).and_then(|()| {
            std::fs::create_dir_all(plugins)?;
            if to.exists() {
                std::fs::rename(&to, &old)?;
            }
            std::fs::rename(&new, &to).inspect_err(|_| drop(std::fs::rename(&old, &to)))
        });
        let _ = std::fs::remove_dir_all(&work);
        done.map_err(|e| e.to_string())
    }

    fn unpack_folder(&mut self, folder: &str, to: &Path) -> std::io::Result<()> {
        let within: Vec<String> = parts(folder).unwrap_or_default().into_iter().map(String::from).collect();
        let mut left = MOST;
        for i in 0..self.zip.len() {
            let mut f = self.zip.by_index(i).map_err(std::io::Error::other)?;
            let name = f.name().to_string();
            let Some(rel) = parts(&name).filter(|p| p.len() > within.len() && within.iter().zip(p).all(|(a, b)| a == b)).map(|p| p[within.len()..].iter().collect::<PathBuf>()) else { continue };
            if f.is_dir() || f.is_symlink() {
                continue;
            }
            let path = to.join(rel);
            if let Some(d) = path.parent() {
                std::fs::create_dir_all(d)?;
            }
            left = left.checked_sub(std::io::copy(&mut (&mut f).take(left + 1), &mut File::create(&path)?)?).ok_or_else(|| std::io::Error::other("The plugin is too large"))?;
            #[cfg(unix)]
            if f.unix_mode().is_some_and(|m| m & 0o111 != 0) {
                std::fs::set_permissions(&path, std::os::unix::fs::PermissionsExt::from_mode(0o755))?;
            }
        }
        Ok(())
    }
}

fn read_text(zip: &mut ZipArchive<File>, name: &str) -> Result<String, String> {
    let i = (0..zip.len()).find(|i| zip.name_for_index(*i).and_then(parts).is_some_and(|p| p.join("/") == name)).ok_or("The ZIP file can't be read")?;
    let mut text = String::new();
    zip.by_index(i).map_err(|e| e.to_string())?.take(MANIFEST_MOST).read_to_string(&mut text).map_err(|e| format!("{name}: {e}"))?;
    Ok(text)
}
