//! Identical files, by size and then hash.

use crate::core::duplicates::Store;
use std::collections::HashMap;
use std::sync::atomic::AtomicBool;
use crate::core::db::{Db, DbResult};
use crate::core::model::AssetId;
use crate::core::duplicates::write_back;
use crate::core::duplicates::HASH_THREADS;
use crate::core::duplicates::in_parallel;
use crate::core::duplicates::abs_paths;
use crate::core::duplicates::Progress;
use crate::core::duplicates::Problems;
use crate::core::duplicates::Graph;
use crate::core::duplicates::scope::Universe;
use crate::core::duplicates::Search;
use crate::core::duplicates::Way;
use crate::core::duplicates::MAX_GROUP;

/// Files of one size, split by their quick hash where every one has it, then by their full hash, worked out where missing. Answers how many files were compared.
#[allow(clippy::too_many_arguments)]
pub(super) fn identical(db: &Db, ctx: &dyn Store, s: &Search, u: &Universe, graph: &mut Graph, problems: &mut Problems, stop: &AtomicBool, progress: &Progress) -> DbResult<usize> {
    progress(0.0, 0.0, "Finding files of the same size");
    let filter = u.filter();
    let mine = u.mine();
    let sql = format!(
        "WITH shared AS (SELECT a.size FROM assets a WHERE {filter} AND a.status = 0 AND a.size > 0 AND a.size >= ?1 GROUP BY a.size HAVING count(*) > 1 AND max({mine}) = 1)
         SELECT a.id, a.size, a.mtime, a.quick_hash, a.content_hash, {mine} FROM assets a JOIN shared s ON s.size = a.size WHERE {filter} AND a.status = 0"
    );
    struct Row {
        id: AssetId,
        size: i64,
        mtime: Option<i64>,
        quick: Option<String>,
        hash: Option<String>,
        mine: bool,
    }
    let mut st = db.conn.prepare(&sql).map_err(|e| e.to_string())?;
    let rows: Vec<Row> = st
        .query_map([s.min_size], |r| Ok(Row { id: r.get(0)?, size: r.get(1)?, mtime: r.get(2)?, quick: r.get(3)?, hash: r.get(4)?, mine: r.get::<_, i64>(5)? != 0 }))
        .map_err(|e| e.to_string())?
        .filter_map(|r| r.ok())
        .collect();
    let mut by_size: HashMap<i64, Vec<usize>> = HashMap::new();
    for (i, r) in rows.iter().enumerate() {
        by_size.entry(r.size).or_default().push(i);
    }
    // a size's files split by quick hash when all of them have one: different first or last bytes can't be the same file
    let mut sets: Vec<Vec<usize>> = Vec::new();
    let unread: Vec<usize> = by_size.values().flatten().copied().filter(|i| rows[*i].quick.is_none()).collect();
    let paths = abs_paths(db, &unread.iter().map(|i| rows[*i].id).collect::<Vec<_>>());
    let mut quicks: HashMap<usize, String> = HashMap::new();
    for (k, q) in in_parallel(&unread, HASH_THREADS, stop, |_| 1, &|_| {}, |i| crate::core::system::filesystem::quick_hash(paths.get(&rows[*i].id)?, rows[*i].size as u64).ok()) {
        quicks.extend(q.map(|q| (unread[k], q)));
    }
    write_back(ctx, quicks.iter().map(|(i, q)| (rows[*i].id, q.clone(), rows[*i].size, rows[*i].mtime)).collect(), |db, (id, q, size, mtime)| db.set_quick_hash_if(*id, q, *size, *mtime));
    let quick_of = |i: usize| rows[i].quick.as_deref().or(quicks.get(&i).map(|q| q.as_str()));
    for (_, members) in by_size {
        if members.iter().all(|i| quick_of(*i).is_some()) {
            let mut by_quick: HashMap<&str, Vec<usize>> = HashMap::new();
            for i in members {
                by_quick.entry(quick_of(i).unwrap_or_default()).or_default().push(i);
            }
            sets.extend(by_quick.into_values());
        } else {
            sets.push(members);
        }
    }
    sets.retain(|m| m.len() > 1 && m.iter().any(|i| rows[*i].mine));
    let to_hash: Vec<usize> = sets.iter().flatten().copied().filter(|i| rows[*i].hash.is_none()).collect();
    let compared = sets.iter().map(|m| m.len()).sum();
    let mut hashes: HashMap<usize, String> = HashMap::new();
    if !to_hash.is_empty() {
        let paths = abs_paths(db, &to_hash.iter().map(|i| rows[*i].id).collect::<Vec<_>>());
        let total: u64 = to_hash.iter().map(|i| rows[*i].size as u64).sum();
        let report = |done: u64| progress(done as f64, total as f64, &format!("Reading {} files that share a size", to_hash.len()));
        report(0);
        let got = in_parallel(&to_hash, HASH_THREADS, stop, |i| rows[*i].size as u64, &report, |i| match paths.get(&rows[*i].id) {
            Some(p) => crate::core::system::filesystem::content_hash(p).map_err(|e| e.to_string()),
            None => Err("Its file isn't known".into()),
        });
        let mut keep = Vec::new();
        for (k, r) in got {
            let row = &rows[to_hash[k]];
            match r {
                Ok(h) => {
                    keep.push((row.id, h.clone(), row.size, row.mtime));
                    hashes.insert(to_hash[k], h);
                }
                Err(e) => problems.add(row.id, e),
            }
        }
        write_back(ctx, keep, |db, (id, h, size, mtime)| db.set_content_hash_if(*id, h, *size, *mtime));
    }
    let mut classes: Vec<Vec<AssetId>> = Vec::new();
    for set in sets {
        let mut by_hash: HashMap<&str, Vec<AssetId>> = HashMap::new();
        for i in &set {
            if let Some(h) = rows[*i].hash.as_deref().or(hashes.get(i).map(|s| s.as_str())) {
                by_hash.entry(h).or_default().push(rows[*i].id);
            }
        }
        classes.extend(by_hash.into_values().filter(|ids| ids.len() > 1));
    }
    // an item is its files together: the same picture with another recording grouped into it is no identical copy
    let grouped = grouped_files(db, ctx, &classes, stop)?;
    for ids in classes {
        let mut by_files: HashMap<&[(String, String)], Vec<AssetId>> = HashMap::new();
        for id in &ids {
            by_files.entry(grouped.get(id).map(Vec::as_slice).unwrap_or_default()).or_default().push(*id);
        }
        let parts: Vec<Vec<AssetId>> = by_files.into_values().collect();
        for (n, a) in parts.iter().enumerate() {
            for b in &parts[n + 1..] {
                for (x, y) in a.iter().take(MAX_GROUP).flat_map(|x| b.iter().take(MAX_GROUP).map(move |y| (*x, *y))) {
                    graph.add_link(x, y, Way::Primary, 1.0);
                }
            }
        }
        for part in parts.into_iter().filter(|p| p.len() > 1) {
            graph.add_class(part);
        }
    }
    Ok(compared)
}

/// The files grouped into each of these items as sorted (role, hash) pairs. One that can't be read matches no other.
fn grouped_files(db: &Db, ctx: &dyn Store, classes: &[Vec<AssetId>], stop: &AtomicBool) -> DbResult<HashMap<AssetId, Vec<(String, String)>>> {
    let mut st = db.conn.prepare("SELECT id, part_of, COALESCE(part_role, ''), size, mtime, content_hash FROM assets WHERE part_of = ?").map_err(|e| e.to_string())?;
    let mut parts: Vec<(AssetId, AssetId, String, i64, Option<i64>, Option<String>)> = Vec::new();
    for id in classes.iter().flatten() {
        let rows = st.query_map([id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?))).map_err(|e| e.to_string())?;
        for r in rows {
            parts.push(r.map_err(|e| e.to_string())?);
        }
    }
    let unread: Vec<usize> = (0..parts.len()).filter(|i| parts[*i].5.is_none()).collect();
    let paths = abs_paths(db, &unread.iter().map(|i| parts[*i].0).collect::<Vec<_>>());
    let got = in_parallel(&unread, HASH_THREADS, stop, |_| 1, &|_| {}, |i| crate::core::system::filesystem::content_hash(paths.get(&parts[*i].0)?).ok());
    let mut keep = Vec::new();
    for (k, h) in got {
        let p = &mut parts[unread[k]];
        if let Some(h) = h {
            keep.push((p.0, h.clone(), p.3, p.4));
            p.5 = Some(h);
        }
    }
    write_back(ctx, keep, |db, (id, h, size, mtime)| db.set_content_hash_if(*id, h, *size, *mtime));
    let mut out: HashMap<AssetId, Vec<(String, String)>> = HashMap::new();
    for (id, item, role, _, _, hash) in parts {
        out.entry(item).or_default().push((role, hash.unwrap_or_else(|| format!("unread {id}"))));
    }
    out.values_mut().for_each(|v| v.sort());
    Ok(out)
}
