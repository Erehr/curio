//! Moving pictures. Anything the web view cannot play is converted once into the cache.
use std::io::Read;
use std::path::Path;
use super::Family;
use crate::core::model::AssetKind;

pub const FAMILY: Family = Family {
    id: "video",
    name: "Video",
    description: "Thumbnails, hover preview and playback.",
    icon: "movie",
    kind: AssetKind::Video,
    exts: &[
        "mp4", "mov", "m4v", "webm", "mkv", "avi", "wmv", "mpg", "mpeg", "mts", "m2ts", "ts", "flv", "f4v",
        "3gp", "ogv", "ogm",
    ],
};

/// Distinguishes MPEG-TS / AVCHD transport streams (188- or 192-byte packets starting with 0x47) from TypeScript `.ts`/`.mts` source files.
pub fn is_mpeg_ts(path: &Path) -> bool {
    let Ok(mut f) = std::fs::File::open(path) else { return false };
    let mut buf = [0u8; 584];
    let Ok(n) = f.read(&mut buf) else { return false };
    let ts188 = n >= 565 && buf[0] == 0x47 && buf[188] == 0x47 && buf[376] == 0x47 && buf[564] == 0x47;
    let ts192 = n >= 581 && buf[4] == 0x47 && buf[196] == 0x47 && buf[388] == 0x47 && buf[580] == 0x47;
    ts188 || ts192
}
