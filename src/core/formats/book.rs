//! Ebooks, PDFs and comics: read by `metadata/books.rs`, covered by `thumbs/books.rs` and shown by the window's reader (`web/src/reader/ReaderView.vue`).
use super::Family;
use crate::core::model::AssetKind;

pub const COMIC_EXTS: &[&str] = &["cbz", "cb7"];
pub const EBOOK_EXTS: &[&str] = &["epub", "fb2", "fbz", "mobi", "azw3", "azw", "prc"];
pub const BOOK_EXTS: &[&str] = &["pdf", "epub", "fb2", "fbz", "mobi", "azw3", "azw", "prc"];

pub const FAMILY: Family = Family {
    id: "book",
    name: "Books",
    description: "Reads ebooks, PDFs and comics with covers, metadata, adjustable layouts and bookmarks.",
    icon: "book",
    kind: AssetKind::Document,
    exts: &["pdf", "epub", "fb2", "fbz", "mobi", "azw3", "azw", "prc", "cbz", "cb7"],
};
