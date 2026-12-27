//! Native metadata extraction for comics (CBZ, CB7), ebooks (EPUB, MOBI, AZW3, FB2, FBZ) and PDFs.

use std::collections::HashSet;
use std::path::Path;

use crate::core::archive;
use crate::core::metadata::readers::Values;
use crate::core::model::RawValue;
use crate::core::thumbs::books::{MobiFile, find_epub_opf, read_entry_ci, read_fb2_xml, resolve_zip_path};

const CHARS_PER_PAGE: usize = 1500;
const BOOK_TEXT_MAX: usize = 64 << 20;
const PDF_META_LIMIT: u64 = 512 << 20;
const COMIC_XML_LIMIT: u64 = 4 << 20;
const PAGE_LIST_MIN: usize = 10;

struct Out {
    values: Values,
    keys: HashSet<String>,
}

impl Out {
    fn new() -> Self {
        Self { values: Vec::new(), keys: HashSet::new() }
    }

    fn text(&mut self, key: &str, val: &str) {
        let s = val.trim();
        if !s.is_empty() && self.keys.insert(key.to_string()) {
            self.values.push((key.to_string(), RawValue::text(s)));
        }
    }

    fn language(&mut self, val: &str) {
        if let Some(code) = normalize_language(val) {
            self.text("language", &code);
        }
    }

    fn num(&mut self, key: &str, n: f64) {
        if n.is_finite() && self.keys.insert(key.to_string()) {
            self.values.push((key.to_string(), RawValue::Num(n)));
        }
    }

    fn list(&mut self, key: &str, items: Vec<String>) {
        let mut clean = Vec::new();
        for item in items {
            let s = item.trim();
            if !s.is_empty() && !clean.iter().any(|x: &String| x.eq_ignore_ascii_case(s)) {
                clean.push(s.to_string());
            }
        }
        if !clean.is_empty() && self.keys.insert(key.to_string()) {
            self.values.push((key.to_string(), RawValue::List(clean.into_iter().map(RawValue::Text).collect())));
        }
    }
}

/// Normalizes regional tags, ISO 639-2 codes and names ("en-US", "eng", "EN", "English") to canonical lowercase ISO 639-1 ("en"), dropping placeholders.
fn normalize_language(raw: &str) -> Option<String> {
    let s = raw.trim().to_lowercase();
    if s.is_empty() || matches!(s.as_str(), "und" | "zxx" | "mul" | "mis" | "unknown" | "none" | "null" | "n/a") || !s.chars().any(|c| c.is_alphabetic()) {
        return None;
    }
    let base = s.split(['-', '_']).next().unwrap_or(&s);
    if matches!(base, "und" | "zxx" | "mul" | "mis") {
        return None;
    }
    let known = |k: &str| -> Option<&'static str> {
        Some(match k {
            "en" | "eng" | "english" => "en",
            "fr" | "fra" | "fre" | "french" | "français" | "francais" => "fr",
            "de" | "deu" | "ger" | "german" | "deutsch" => "de",
            "es" | "spa" | "spanish" | "español" | "espanol" | "castilian" => "es",
            "it" | "ita" | "italian" | "italiano" => "it",
            "pl" | "pol" | "polish" | "polski" => "pl",
            "pt" | "por" | "portuguese" | "português" | "portugues" => "pt",
            "nl" | "nld" | "dut" | "dutch" | "nederlands" => "nl",
            "ru" | "rus" | "russian" | "русский" => "ru",
            "ja" | "jpn" | "japanese" | "日本語" => "ja",
            "zh" | "zho" | "chi" | "chinese" | "中文" | "汉语" | "漢語" => "zh",
            "ko" | "kor" | "korean" | "한국어" => "ko",
            "cs" | "ces" | "cze" | "czech" | "čeština" => "cs",
            "sk" | "slk" | "slo" | "slovak" | "slovenčina" => "sk",
            "uk" | "ukr" | "ukrainian" | "українська" => "uk",
            "sv" | "swe" | "swedish" | "svenska" => "sv",
            "no" | "nor" | "nob" | "nno" | "norwegian" | "norsk" => "no",
            "da" | "dan" | "danish" | "dansk" => "da",
            "fi" | "fin" | "finnish" | "suomi" => "fi",
            "tr" | "tur" | "turkish" | "türkçe" => "tr",
            "ar" | "ara" | "arabic" => "ar",
            "he" | "heb" | "iw" | "hebrew" => "he",
            "hi" | "hin" | "hindi" => "hi",
            "th" | "tha" | "thai" => "th",
            "vi" | "vie" | "vietnamese" => "vi",
            "id" | "ind" | "in" | "indonesian" => "id",
            "hu" | "hun" | "hungarian" | "magyar" => "hu",
            "ro" | "ron" | "rum" | "romanian" | "română" => "ro",
            "el" | "ell" | "gre" | "greek" => "el",
            "bg" | "bul" | "bulgarian" => "bg",
            "hr" | "hrv" | "croatian" => "hr",
            "sr" | "srp" | "serbian" => "sr",
            "sl" | "slv" | "slovenian" | "slovene" => "sl",
            "lt" | "lit" | "lithuanian" => "lt",
            "lv" | "lav" | "latvian" => "lv",
            "et" | "est" | "estonian" => "et",
            "ca" | "cat" | "catalan" => "ca",
            "la" | "lat" | "latin" => "la",
            "fa" | "fas" | "per" | "persian" | "farsi" => "fa",
            "ms" | "msa" | "may" | "malay" => "ms",
            "be" | "bel" | "belarusian" => "be",
            "is" | "isl" | "ice" | "icelandic" => "is",
            "ga" | "gle" | "irish" => "ga",
            "cy" | "cym" | "wel" | "welsh" => "cy",
            "eu" | "eus" | "baq" | "basque" => "eu",
            "gl" | "glg" | "galician" => "gl",
            "af" | "afr" | "afrikaans" => "af",
            "tl" | "tgl" | "fil" | "tagalog" | "filipino" => "tl",
            "bn" | "ben" | "bengali" => "bn",
            "ta" | "tam" | "tamil" => "ta",
            "ur" | "urd" | "urdu" => "ur",
            "ka" | "kat" | "geo" | "georgian" => "ka",
            "hy" | "hye" | "arm" | "armenian" => "hy",
            "sq" | "sqi" | "alb" | "albanian" => "sq",
            "mk" | "mkd" | "mac" | "macedonian" => "mk",
            "bs" | "bos" | "bosnian" => "bs",
            _ => return None,
        })
    };
    if let Some(code) = known(&s).or_else(|| known(base)) {
        return Some(code.to_string());
    }
    if matches!(base.len(), 2 | 3) && base.bytes().all(|b| b.is_ascii_lowercase()) {
        return Some(base.to_string());
    }
    Some(s)
}

/// Decodes common XML/HTML entities (twice for double-escaped EPUBs).
fn unescape(s: &str) -> String {
    let mut cur = s.to_string();
    for _ in 0..2 {
        if !cur.contains('&') {
            break;
        }
        let next = unescape_once(&cur);
        if next == cur {
            break;
        }
        cur = next;
    }
    cur.replace('\u{00A0}', " ")
}

fn unescape_once(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let after = &rest[amp + 1..];
        if let Some(semi) = after.find(';').filter(|&i| i > 0 && i <= 16) {
            let ent = &after[..semi];
            let decoded = match ent {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                "nbsp" => Some(' '),
                "mdash" => Some('\u{2014}'),
                "ndash" => Some('\u{2013}'),
                "hellip" => Some('\u{2026}'),
                _ if ent.starts_with("#x") || ent.starts_with("#X") => u32::from_str_radix(&ent[2..], 16).ok().and_then(char::from_u32),
                _ if ent.starts_with('#') => ent[1..].parse::<u32>().ok().and_then(char::from_u32),
                _ => None,
            };
            if let Some(ch) = decoded {
                out.push(ch);
                rest = &after[semi + 1..];
                continue;
            }
        }
        out.push('&');
        rest = after;
    }
    out.push_str(rest);
    out
}

fn plain_text(html: &str) -> String {
    let decoded = unescape(html);
    let mut out = String::with_capacity(decoded.len());
    let mut in_tag = false;
    for ch in decoded.chars() {
        if ch == '<' {
            in_tag = true;
            out.push(' ');
        } else if ch == '>' && in_tag {
            in_tag = false;
        } else if !in_tag {
            out.push(ch);
        }
    }
    unescape(&out).split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Characters and words of HTML or plain text; whitespace runs count as one character.
fn measure_text(text: &str, is_html: bool) -> (usize, usize) {
    let body = if is_html {
        text.find("</head>").or_else(|| text.find("</HEAD>")).map(|i| &text[i + 7..]).unwrap_or(text)
    } else {
        text
    };
    let mut chars = 0usize;
    let mut words = 0usize;
    let mut in_tag = false;
    let mut in_space = true;
    for ch in body.chars() {
        if is_html && in_tag {
            if ch == '>' {
                in_tag = false;
            }
        } else if is_html && ch == '<' {
            in_tag = true;
        } else if ch.is_whitespace() {
            if !in_space {
                chars += 1;
                in_space = true;
            }
        } else {
            if in_space {
                words += 1;
            }
            in_space = false;
            chars += 1;
        }
    }
    (chars, words)
}

/// `2019`, `2019-05` or `2019-05-14T…` normalised to `YYYY-MM-DD`; ignores Calibre's `0101` sentinel.
fn book_date(s: &str) -> Option<String> {
    let t = s.trim();
    if t.len() < 4 || !t.as_bytes()[..4].iter().all(u8::is_ascii_digit) {
        return None;
    }
    let y: u32 = t[..4].parse().ok()?;
    if y < 1000 {
        return None;
    }
    let rest = &t[4..];
    let (m, d) = if rest.starts_with('-') && rest.len() >= 3 && rest.as_bytes()[1..3].iter().all(u8::is_ascii_digit) {
        let m: u32 = rest[1..3].parse().unwrap_or(1);
        let d = if rest.len() >= 6 && rest.as_bytes()[3] == b'-' && rest.as_bytes()[4..6].iter().all(u8::is_ascii_digit) {
            rest[4..6].parse().unwrap_or(1)
        } else {
            1
        };
        (m.clamp(1, 12), d.clamp(1, 31))
    } else {
        (1, 1)
    };
    Some(format!("{y:04}-{m:02}-{d:02}"))
}

fn valid_isbn(s: &str) -> Option<String> {
    let t = s.trim();
    let t = t.strip_prefix("urn:").or_else(|| t.strip_prefix("URN:")).unwrap_or(t).trim();
    let t = t.strip_prefix("isbn:").or_else(|| t.strip_prefix("ISBN:")).unwrap_or(t).trim();
    if !t.chars().all(|c| c.is_ascii_digit() || matches!(c, 'x' | 'X' | '-' | ' ')) {
        return None;
    }
    let digits: String = t.chars().filter(|c| c.is_ascii_digit() || matches!(c, 'x' | 'X')).map(|c| c.to_ascii_uppercase()).collect();
    if digits.len() != 10 && digits.len() != 13 {
        return None;
    }
    let mut sum = 0u32;
    for (i, c) in digits.chars().enumerate() {
        let d = if c == 'X' && digits.len() == 10 && i == 9 { 10 } else { c.to_digit(10)? };
        sum += if digits.len() == 10 { (10 - i as u32) * d } else if i % 2 == 0 { d } else { 3 * d };
    }
    let ok = if digits.len() == 10 { sum % 11 == 0 } else { sum % 10 == 0 };
    ok.then_some(digits)
}

fn valid_asin(s: &str) -> Option<String> {
    let a = s.trim().to_ascii_uppercase();
    if a.len() == 10 && a.chars().all(|c| c.is_ascii_alphanumeric()) && (a.starts_with('B') || valid_isbn(&a).is_some()) {
        Some(a)
    } else {
        None
    }
}

fn parse_identifier(scheme: Option<&str>, value: &str) -> Option<(String, String)> {
    let v = value.trim();
    if v.is_empty() {
        return None;
    }
    let sc = scheme.map(|s| s.trim().to_ascii_lowercase()).unwrap_or_default();
    if sc.is_empty() {
        if let Some(rest) = v.strip_prefix("urn:isbn:").or_else(|| v.strip_prefix("URN:ISBN:")) {
            return valid_isbn(rest).map(|i| ("isbn".into(), i));
        }
        if v.to_ascii_lowercase().starts_with("http://") || v.to_ascii_lowercase().starts_with("https://") {
            return Some(("uri".into(), v.to_string()));
        }
        if let Some(colon) = v.find(':') {
            if (1..=20).contains(&colon) && v[..colon].chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-')) {
                let prefix = &v[..colon];
                return if prefix.eq_ignore_ascii_case("urn") { None } else { parse_identifier(Some(prefix), &v[colon + 1..]) };
            }
        }
        return valid_isbn(v).map(|i| ("isbn".into(), i));
    }
    if matches!(sc.as_str(), "uuid" | "calibre" | "uid") {
        return None;
    }
    if sc == "isbn" {
        return valid_isbn(v).map(|i| ("isbn".into(), i));
    }
    if matches!(sc.as_str(), "amazon" | "asin" | "mobi-asin") {
        return valid_asin(v).map(|a| ("amazon".into(), a));
    }
    (v.len() <= 200 && !v.contains(',')).then(|| (sc, v.to_string()))
}

fn format_identifiers(pairs: Vec<(String, String)>) -> Option<String> {
    const FIRST: &[&str] = &["isbn", "amazon", "goodreads", "google"];
    let rank = |s: &str| FIRST.iter().position(|&x| x == s).unwrap_or(FIRST.len());
    let mut seen = HashSet::new();
    let mut unique: Vec<(String, String)> = pairs.into_iter().filter(|(s, v)| seen.insert(format!("{s}:{v}"))).collect();
    unique.sort_by(|a, b| rank(&a.0).cmp(&rank(&b.0)).then_with(|| a.0.cmp(&b.0)));
    (!unique.is_empty()).then(|| unique.into_iter().map(|(s, v)| format!("{s}:{v}")).collect::<Vec<_>>().join(", "))
}

fn finish_identifiers(out: &mut Out, ids: Vec<(String, String)>) {
    if let Some((_, isbn)) = ids.iter().find(|(s, _)| s == "isbn") {
        out.text("isbn", isbn);
    }
    if let Some(text) = format_identifiers(ids) {
        out.text("identifiers", &text);
    }
}

// ------------------------------------------------------------------ comics (CBZ, CB7)

pub fn read_comic(path: &Path, ext: &str) -> Result<Values, String> {
    let entries = archive::list(path)?;
    let mut out = Out::new();
    let pages = entries.iter().filter(|e| e.picture).count();
    out.num("pages", pages as f64);
    if let Some(info) = entries.iter().find(|e| e.name.rsplit('/').next().is_some_and(|n| n.eq_ignore_ascii_case("comicinfo.xml")) && e.size < COMIC_XML_LIMIT) {
        if let Ok(bytes) = archive::read(path, &info.name) {
            parse_comic_info(&String::from_utf8_lossy(&bytes), &mut out);
        }
    }
    if ext.eq_ignore_ascii_case("cbz") {
        if let Some(comment) = archive::zip_comment(path) {
            parse_comic_book_info(&comment, &mut out);
        }
    }
    Ok(out.values)
}

fn parse_comic_info(xml: &str, out: &mut Out) {
    let Ok(doc) = roxmltree::Document::parse(xml) else { return };
    let root = doc.root_element();
    let get = |tag: &str| -> String {
        root.children()
            .find(|c| c.is_element() && c.tag_name().name() == tag)
            .and_then(|c| c.text())
            .map(str::trim)
            .unwrap_or("")
            .to_string()
    };
    out.text("title", &get("Title"));
    out.text("series", &get("Series"));
    if let Ok(n) = get("Number").parse::<f64>() {
        out.num("series_index", n);
    }
    let author = ["Writer", "Penciller", "Artist"].into_iter().map(get).find(|s| !s.is_empty());
    if let Some(a) = author {
        out.list("author", a.split(',').map(String::from).collect());
    }
    out.text("publisher", &get("Publisher"));
    let year = get("Year");
    if year.len() == 4 && year.bytes().all(|b| b.is_ascii_digit()) {
        let two = |k: &str| -> u32 { get(k).parse::<u32>().ok().filter(|&v| (1..=31).contains(&v)).unwrap_or(1) };
        out.text("published", &format!("{year}-{:02}-{:02}", two("Month").min(12), two("Day")));
    }
    out.language(&get("LanguageISO"));
    let genre = get("Genre");
    if !genre.is_empty() {
        out.list("genre", genre.split(',').map(String::from).collect());
    }
    out.text("__annotation", &get("Summary"));
    if let Some(web) = get("Web").split_whitespace().next() {
        let low = web.to_ascii_lowercase();
        if low.starts_with("http://") || low.starts_with("https://") {
            out.text("__source_url", web);
        }
    }
}

fn parse_comic_book_info(comment: &str, out: &mut Out) {
    let Ok(val) = serde_json::from_str::<serde_json::Value>(comment.trim()) else { return };
    let Some(c) = val.get("ComicBookInfo/1.0").and_then(|v| v.as_object()) else { return };
    let s = |k: &str| -> String {
        match c.get(k) {
            Some(serde_json::Value::String(s)) => s.clone(),
            Some(serde_json::Value::Number(n)) => n.to_string(),
            _ => String::new(),
        }
    };
    out.text("title", &s("title"));
    out.text("series", &s("series"));
    if let Some(n) = c.get("issue").and_then(|v| v.as_f64().or_else(|| v.as_str().and_then(|s| s.trim().parse().ok()))) {
        out.num("series_index", n);
    }
    if let Some(credits) = c.get("credits").and_then(|v| v.as_array()) {
        let by_role = |role: &str| -> Vec<String> {
            credits
                .iter()
                .filter(|p| p.get("role").and_then(|r| r.as_str()).is_some_and(|r| r.eq_ignore_ascii_case(role)))
                .filter_map(|p| p.get("person").and_then(|v| v.as_str()).map(str::trim).filter(|s| !s.is_empty()).map(String::from))
                .collect()
        };
        if let Some(writers) = ["Writer", "Penciller", "Artist"].into_iter().map(by_role).find(|w| !w.is_empty()) {
            out.list("author", writers);
        }
    }
    out.text("publisher", &s("publisher"));
    if let Some(y) = c.get("publicationYear").and_then(|v| v.as_i64()).filter(|&y| (1000..10000).contains(&y)) {
        let m = c.get("publicationMonth").and_then(|v| v.as_i64()).filter(|&m| (1..=12).contains(&m)).unwrap_or(1);
        out.text("published", &format!("{y:04}-{m:02}-01"));
    }
    out.language(&s("language"));
    let g = s("genre");
    if !g.is_empty() {
        out.list("genre", g.split(',').map(String::from).collect());
    }
    out.text("__annotation", &s("comments"));
}

// ------------------------------------------------------------------ books & PDFs

pub fn read_book(path: &Path, ext: &str) -> Result<Values, String> {
    match ext {
        "pdf" => read_pdf(path),
        "epub" => read_epub(path),
        "mobi" | "azw3" | "azw" | "prc" => read_mobi(path),
        "fb2" | "fbz" => read_fb2(path, ext),
        _ => Ok(Vec::new()),
    }
}

fn decode_pdf_string(bytes: &[u8]) -> String {
    if bytes.starts_with(&[0xFE, 0xFF]) {
        let u16s: Vec<u16> = bytes[2..].chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect();
        return String::from_utf16_lossy(&u16s);
    }
    if bytes.starts_with(&[0xFF, 0xFE]) {
        let u16s: Vec<u16> = bytes[2..].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        return String::from_utf16_lossy(&u16s);
    }
    if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        return String::from_utf8_lossy(&bytes[3..]).into_owned();
    }
    if let Ok(s) = std::str::from_utf8(bytes) {
        return s.to_string();
    }
    bytes.iter().map(|&b| b as char).collect()
}

fn read_pdf(path: &Path) -> Result<Values, String> {
    let meta = std::fs::metadata(path).map_err(|e| e.to_string())?;
    if meta.len() == 0 || meta.len() > PDF_META_LIMIT {
        return Ok(Vec::new());
    }
    let data = std::fs::read(path).map_err(|e| e.to_string())?;
    let pdf = hayro_syntax::Pdf::new(std::sync::Arc::new(data)).map_err(|e| format!("{e:?}"))?;
    let mut out = Out::new();
    let pages = pdf.pages().len();
    if pages > 0 {
        out.num("pages", pages as f64);
    }
    let m = pdf.metadata();
    if let Some(t) = m.title.as_deref() {
        out.text("title", &decode_pdf_string(t));
    }
    if let Some(a) = m.author.as_deref() {
        let s = decode_pdf_string(a);
        let authors: Vec<String> = s.split([';', '&']).map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect();
        out.list("author", authors);
    }
    if let Some(sub) = m.subject.as_deref() {
        out.text("__annotation", &decode_pdf_string(sub));
    }
    if let Some(kw) = m.keywords.as_deref() {
        let s = decode_pdf_string(kw);
        out.list("genre", s.split([',', ';']).map(String::from).collect());
    }
    if let Some(dt) = &m.creation_date {
        if dt.year >= 1000 {
            out.text("published", &format!("{:04}-{:02}-{:02}", dt.year, dt.month.clamp(1, 12), dt.day.clamp(1, 31)));
        }
    }
    // Extract XMP metadata if present in the PDF catalog
    if let Some(xmp) = extract_pdf_xmp(pdf.data().as_ref()) {
        parse_pdf_xmp(&xmp, &mut out);
    }
    Ok(out.values)
}

fn extract_pdf_xmp(bytes: &[u8]) -> Option<String> {
    let start = bytes.windows(10).position(|w| w == b"<x:xmpmeta")?;
    let tail = &bytes[start..bytes.len().min(start + 256 * 1024)];
    let end = tail.windows(12).position(|w| w == b"</x:xmpmeta>")?;
    Some(String::from_utf8_lossy(&tail[..end + 12]).into_owned())
}

fn parse_pdf_xmp(xml: &str, out: &mut Out) {
    let Ok(doc) = roxmltree::Document::parse(xml) else { return };
    for n in doc.descendants() {
        match n.tag_name().name() {
            "language" => {
                if let Some(li) = n.descendants().find(|c| c.tag_name().name() == "li").and_then(|c| c.text()) {
                    out.language(li);
                } else if let Some(t) = n.text() {
                    out.language(t);
                }
            }
            "CreateDate" => {
                if let Some(d) = n.text().and_then(book_date) {
                    out.text("published", &d);
                }
            }
            "publisher" => {
                if let Some(t) = n.descendants().find(|c| c.tag_name().name() == "li").and_then(|c| c.text()).or_else(|| n.text()) {
                    out.text("publisher", t);
                }
            }
            "subject" => {
                let items: Vec<String> = n.descendants().filter(|c| c.tag_name().name() == "li").filter_map(|c| c.text().map(String::from)).collect();
                if !items.is_empty() {
                    out.list("genre", items);
                }
            }
            _ => {}
        }
    }
}

fn read_epub(path: &Path) -> Result<Values, String> {
    let Some((opf_path, opf_xml)) = find_epub_opf(path) else {
        return Ok(Vec::new());
    };
    let base_dir = opf_path.rsplit_once('/').map(|(d, _)| d).unwrap_or("");
    let doc = roxmltree::Document::parse(&opf_xml).map_err(|e| e.to_string())?;
    let mut out = Out::new();
    let mut ids: Vec<(String, String)> = Vec::new();
    let mut authors: Vec<String> = Vec::new();
    let mut genres: Vec<String> = Vec::new();
    let mut refines: std::collections::HashMap<String, Vec<(String, String)>> = std::collections::HashMap::new();
    let mut epub3_series: Option<(String, Option<String>)> = None;
    let mut cal_series: Option<String> = None;
    let mut cal_index: Option<f64> = None;
    let mut cal_pages: Option<i64> = None;
    let mut cal_words: Option<i64> = None;
    let mut fixed_layout = false;

    for n in doc.descendants().filter(|n| n.tag_name().name() == "meta") {
        let prop = n.attribute("property").unwrap_or("").trim();
        let refines_id = n.attribute("refines").map(|r| r.trim().trim_start_matches('#').to_string());
        let val = n.text().map(str::trim).unwrap_or("");
        if let Some(ref_id) = refines_id {
            refines.entry(ref_id).or_default().push((prop.to_string(), val.to_string()));
        }
        if prop == "rendition:layout" && val == "pre-paginated" {
            fixed_layout = true;
        } else if prop == "belongs-to-collection" && !val.is_empty() && epub3_series.is_none() {
            epub3_series = Some((unescape(val), n.attribute("id").map(String::from)));
        }
        let name = n.attribute("name").unwrap_or("").trim();
        let content = n.attribute("content").unwrap_or("").trim();
        if name == "calibre:series" && !content.is_empty() {
            cal_series = Some(unescape(content));
        } else if name == "calibre:series_index" {
            cal_index = content.parse::<f64>().ok();
        } else if name == "calibre:user_metadata:#pages" {
            cal_pages = parse_calibre_num(content);
        } else if name == "calibre:user_metadata:#words" {
            cal_words = parse_calibre_num(content);
        }
    }

    for n in doc.descendants() {
        if !n.is_element() {
            continue;
        }
        let text = n.text().map(str::trim).unwrap_or("");
        match n.tag_name().name() {
            "title" => {
                if !text.is_empty() {
                    out.text("title", &unescape(text));
                }
            }
            "creator" => {
                // Skip non-author roles if explicitly marked via opf:role or refines
                let role = n.attributes().find(|a| a.name() == "role").map(|a| a.value()).or_else(|| {
                    n.attribute("id").and_then(|id| refines.get(id)).and_then(|r| r.iter().find(|(p, _)| p == "role").map(|(_, v)| v.as_str()))
                });
                if role.is_none_or(|r| r.is_empty() || r.eq_ignore_ascii_case("aut")) {
                    for part in unescape(text).split([';', '&']) {
                        let p = part.trim();
                        if !p.is_empty() {
                            authors.push(p.to_string());
                        }
                    }
                }
            }
            "publisher" => {
                if !text.is_empty() {
                    out.text("publisher", &unescape(text));
                }
            }
            "date" => {
                let of_file = n.attributes().any(|a| a.name() == "event" && matches!(a.value(), "modification" | "creation" | "conversion"));
                if let Some(d) = book_date(text).filter(|_| !of_file) {
                    out.text("published", &d);
                }
            }
            "language" => {
                if !text.is_empty() {
                    out.language(text);
                }
            }
            "subject" => {
                for part in unescape(text).split(';') {
                    let p = part.trim();
                    if !p.is_empty() {
                        genres.push(p.to_string());
                    }
                }
            }
            "description" => {
                let clean = plain_text(text);
                if !clean.is_empty() {
                    out.text("__annotation", &clean);
                }
            }
            "identifier" => {
                let scheme = n.attributes().find(|a| a.name() == "scheme").map(|a| a.value()).or_else(|| {
                    n.attribute("id").and_then(|id| refines.get(id)).and_then(|r| r.iter().find(|(p, _)| p == "identifier-type").map(|(_, v)| v.as_str()))
                });
                // ONIX gives the kind as a number, and the value says it by itself
                let scheme = scheme.filter(|s| !s.chars().all(|c| c.is_ascii_digit()));
                if let Some(pair) = parse_identifier(scheme, text) {
                    ids.push(pair);
                }
            }
            _ => {}
        }
    }

    out.list("author", authors);
    out.list("genre", genres);
    if let Some((name, id)) = epub3_series {
        out.text("series", &name);
        if let Some(pos) = id.and_then(|i| refines.get(&i)).and_then(|r| r.iter().find(|(p, _)| p == "group-position")).and_then(|(_, v)| v.parse::<f64>().ok()) {
            out.num("series_index", pos);
        } else if let Some(pos) = cal_index {
            out.num("series_index", pos);
        }
    } else if let Some(name) = cal_series {
        out.text("series", &name);
        if let Some(pos) = cal_index {
            out.num("series_index", pos);
        }
    }
    finish_identifiers(&mut out, ids);

    // Build manifest & spine to check page-list / fixed pages / word count
    let mut manifest: std::collections::HashMap<String, (String, String)> = std::collections::HashMap::new();
    let mut nav_href: Option<String> = None;
    for n in doc.descendants().filter(|n| n.tag_name().name() == "item") {
        if let (Some(id), Some(href)) = (n.attribute("id"), n.attribute("href")) {
            let props = n.attribute("properties").unwrap_or("");
            if props.split_whitespace().any(|p| p == "nav") {
                nav_href = Some(resolve_zip_path(base_dir, href));
            }
            manifest.insert(id.to_string(), (resolve_zip_path(base_dir, href), n.attribute("media-type").unwrap_or("").to_string()));
        }
    }
    let spine: Vec<String> = doc
        .descendants()
        .filter(|n| n.tag_name().name() == "itemref")
        .filter_map(|n| n.attribute("idref").and_then(|id| manifest.get(id)).map(|(h, _)| h.clone()))
        .collect();

    let mut page_list_len: Option<i64> = None;
    if cal_pages.is_none() && !fixed_layout {
        if let Some(nav) = nav_href.and_then(|h| read_entry_ci(path, &h)) {
            if let Ok(ndoc) = roxmltree::Document::parse(&String::from_utf8_lossy(&nav)) {
                let count = ndoc
                    .descendants()
                    .find(|n| n.tag_name().name() == "nav" && n.attributes().any(|a| a.name() == "type" && a.value().split_whitespace().any(|v| v == "page-list")))
                    .map(|nav| nav.descendants().filter(|n| n.tag_name().name() == "li").count())
                    .unwrap_or(0);
                if count >= PAGE_LIST_MIN {
                    page_list_len = Some(count as i64);
                }
            }
        }
    }

    let (mut chars, mut words) = (0usize, 0usize);
    if cal_pages.is_none() || cal_words.is_none() {
        let mut total_bytes = 0usize;
        for href in &spine {
            if total_bytes > BOOK_TEXT_MAX {
                break;
            }
            if let Some(bytes) = read_entry_ci(path, href) {
                total_bytes += bytes.len();
                let (c, w) = measure_text(&String::from_utf8_lossy(&bytes), true);
                chars += c;
                words += w;
            }
        }
    }
    let pages = cal_pages
        .or_else(|| fixed_layout.then(|| spine.len() as i64).filter(|&n| n > 0))
        .or(page_list_len)
        .or_else(|| (words > 0).then(|| chars.div_ceil(CHARS_PER_PAGE) as i64));
    let final_words = cal_words.or_else(|| (words > 0).then_some(words as i64));
    if let Some(p) = pages {
        out.num("pages", p as f64);
    }
    if let Some(w) = final_words {
        out.num("words", w as f64);
    }
    Ok(out.values)
}

fn parse_calibre_num(content: &str) -> Option<i64> {
    let val: serde_json::Value = serde_json::from_str(content).ok()?;
    let n = val.get("#value#").and_then(|v| v.as_f64().or_else(|| v.as_str().and_then(|s| s.parse().ok())))?;
    (n.is_finite() && n >= 1.0).then_some(n.round() as i64)
}

fn read_mobi(path: &Path) -> Result<Values, String> {
    let Some(mobi) = MobiFile::open(path, false)? else {
        return Ok(Vec::new());
    };
    let mut out = Out::new();
    let mut ids: Vec<(String, String)> = Vec::new();
    let mut authors: Vec<String> = Vec::new();
    let mut genres: Vec<String> = Vec::new();

    for (rtype, data) in mobi.exth_records() {
        let text = String::from_utf8_lossy(data).trim().to_string();
        match rtype {
            503 => out.text("title", &unescape(&text)),
            100 => {
                for part in unescape(&text).split([';', '&']) {
                    let p = part.trim();
                    if !p.is_empty() {
                        authors.push(p.to_string());
                    }
                }
            }
            101 => out.text("publisher", &unescape(&text)),
            103 => out.text("__annotation", &plain_text(&text)),
            104 => {
                if let Some(i) = valid_isbn(&text) {
                    ids.push(("isbn".into(), i));
                }
            }
            105 => {
                for part in unescape(&text).split(';') {
                    let p = part.trim();
                    if !p.is_empty() {
                        genres.push(p.to_string());
                    }
                }
            }
            106 => {
                if let Some(d) = book_date(&text) {
                    out.text("published", &d);
                }
            }
            113 | 504 => {
                if let Some(a) = valid_asin(&text) {
                    ids.push(("amazon".into(), a));
                }
            }
            524 => out.language(&text),
            _ => {}
        }
    }
    if mobi.full_name_off > 0 && mobi.full_name_off + mobi.full_name_len <= mobi.rec0.len() {
        let title = String::from_utf8_lossy(&mobi.rec0[mobi.full_name_off..mobi.full_name_off + mobi.full_name_len]).trim().to_string();
        out.text("title", &unescape(&title));
    }
    out.list("author", authors);
    out.list("genre", genres);
    finish_identifiers(&mut out, ids);
    if mobi.text_length > 0 {
        // HTML markup takes roughly 25% of MOBI uncompressed text length; estimate words (~6 chars/word) and pages
        let approx_chars = (mobi.text_length * 3) / 4;
        let pages = approx_chars.div_ceil(CHARS_PER_PAGE);
        if pages > 0 {
            out.num("pages", pages as f64);
        }
    }
    Ok(out.values)
}

fn read_fb2(path: &Path, ext: &str) -> Result<Values, String> {
    let Some(xml) = read_fb2_xml(path, ext) else {
        return Ok(Vec::new());
    };
    let doc = roxmltree::Document::parse(&xml).map_err(|e| e.to_string())?;
    let mut out = Out::new();
    let mut ids: Vec<(String, String)> = Vec::new();
    let mut authors: Vec<String> = Vec::new();
    let mut genres: Vec<String> = Vec::new();

    if let Some(ti) = doc.descendants().find(|n| n.tag_name().name() == "title-info") {
        for c in ti.children().filter(|n| n.is_element()) {
            match c.tag_name().name() {
                "book-title" => {
                    if let Some(t) = c.text() {
                        out.text("title", &unescape(t));
                    }
                }
                "author" => {
                    let parts: Vec<&str> = ["first-name", "middle-name", "last-name"]
                        .into_iter()
                        .filter_map(|tag| c.children().find(|x| x.tag_name().name() == tag).and_then(|x| x.text()).map(str::trim).filter(|s| !s.is_empty()))
                        .collect();
                    let name = if !parts.is_empty() {
                        parts.join(" ")
                    } else {
                        c.children().find(|x| x.tag_name().name() == "nickname").and_then(|x| x.text()).unwrap_or("").trim().to_string()
                    };
                    if !name.is_empty() {
                        authors.push(unescape(&name));
                    }
                }
                "genre" => {
                    if let Some(t) = c.text().map(str::trim).filter(|s| !s.is_empty()) {
                        genres.push(unescape(t));
                    }
                }
                "annotation" => {
                    let text: String = c.descendants().filter_map(|x| x.text()).collect::<Vec<_>>().join(" ");
                    out.text("__annotation", &plain_text(&text));
                }
                "date" => {
                    let raw = c.attribute("value").or_else(|| c.text()).unwrap_or("");
                    if let Some(d) = book_date(raw) {
                        out.text("published", &d);
                    }
                }
                "lang" => {
                    if let Some(t) = c.text() {
                        out.language(t);
                    }
                }
                "sequence" => {
                    if let Some(name) = c.attribute("name").map(str::trim).filter(|s| !s.is_empty()) {
                        out.text("series", &unescape(name));
                        if let Some(n) = c.attribute("number").and_then(|v| v.trim().parse::<f64>().ok()) {
                            out.num("series_index", n);
                        }
                    }
                }
                _ => {}
            }
        }
    }
    if let Some(pi) = doc.descendants().find(|n| n.tag_name().name() == "publish-info") {
        for c in pi.children().filter(|n| n.is_element()) {
            match c.tag_name().name() {
                "publisher" => {
                    if let Some(t) = c.text() {
                        out.text("publisher", &unescape(t));
                    }
                }
                "year" => {
                    if let Some(d) = c.text().and_then(book_date) {
                        out.text("published", &d);
                    }
                }
                "isbn" => {
                    if let Some(i) = c.text().and_then(valid_isbn) {
                        ids.push(("isbn".into(), i));
                    }
                }
                _ => {}
            }
        }
    }
    out.list("author", authors);
    out.list("genre", genres);
    finish_identifiers(&mut out, ids);

    let (mut chars, mut words, mut bytes_seen) = (0usize, 0usize, 0usize);
    'bodies: for body in doc.descendants().filter(|n| n.tag_name().name() == "body") {
        for t in body.descendants().filter_map(|n| n.text()) {
            let (c, w) = measure_text(t, false);
            chars += c;
            words += w;
            bytes_seen += t.len() + 1;
            if bytes_seen > BOOK_TEXT_MAX {
                break 'bodies;
            }
        }
    }
    if words > 0 {
        out.num("pages", chars.div_ceil(CHARS_PER_PAGE) as f64);
        out.num("words", words as f64);
    }
    Ok(out.values)
}
