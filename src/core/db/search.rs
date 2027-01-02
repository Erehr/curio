//! The main query: a search, its scope and sort, as SQL.

use crate::core::db::assets::SHOWN_ASPECT;
use crate::core::db::IN_TRASH;
use crate::core::db::ITEMS;
use crate::core::db::UNCATEGORIZED;
use crate::core::db::e;
use crate::core::db::DbResult;
use crate::core::db::Db;
use rusqlite::types::Value;
use rusqlite::{params, params_from_iter, OptionalExtension};
use crate::core::model::*;
use crate::core::natural::natural_cmp;
use crate::core::query::{self, fields::FieldCatalog};

pub(super) struct SearchPlan {
    pub(super) joins: String,
    pub(super) filter: String,
    pub(super) params: Vec<Value>,
    forced_sort: Option<String>,
}

struct GroupSql {
    extra_join: String,
    select_key: String,
    select_null: String,
    select_rank: String,
    nocase: bool,
    select_params: Vec<Value>,
    join_params: Vec<Value>,
}

/// `unset` is the condition for a date that isn't known; one before 1970 is a negative number.
fn date_group_sql(col: &str, unset: &str, d: &DateBounds, select_params: &mut Vec<Value>) -> (String, String, String) {
    let push_bounds = |out: &mut Vec<Value>| {
        out.extend([
            Value::Integer(d.tomorrow),
            Value::Integer(d.today),
            Value::Integer(d.yesterday),
            Value::Integer(d.this_week),
            Value::Integer(d.last_week),
            Value::Integer(d.this_month),
            Value::Integer(d.last_month),
            Value::Integer(d.this_year),
            Value::Integer(d.tz_offset_ms),
        ]);
    };
    push_bounds(select_params);
    push_bounds(select_params);
    let key = format!(
        "CASE WHEN {unset} THEN 'date:unknown' \
         WHEN {col} >= ? THEN 'date:later' \
         WHEN {col} >= ? THEN 'date:today' \
         WHEN {col} >= ? THEN 'date:yesterday' \
         WHEN {col} >= ? THEN 'date:thisWeek' \
         WHEN {col} >= ? THEN 'date:lastWeek' \
         WHEN {col} >= ? THEN 'date:thisMonth' \
         WHEN {col} >= ? THEN 'date:lastMonth' \
         WHEN {col} >= ? THEN 'date:thisYear' \
         ELSE COALESCE('year:' || strftime('%Y', ({col} + ?) / 1000.0, 'unixepoch'), 'date:unknown') END"
    );
    let null_expr = format!("({unset})");
    let rank = format!(
        "CASE WHEN {unset} THEN 0 \
         WHEN {col} >= ? THEN 100001 \
         WHEN {col} >= ? THEN 100000 \
         WHEN {col} >= ? THEN 99999 \
         WHEN {col} >= ? THEN 99998 \
         WHEN {col} >= ? THEN 99997 \
         WHEN {col} >= ? THEN 99996 \
         WHEN {col} >= ? THEN 99995 \
         WHEN {col} >= ? THEN 99994 \
         ELSE CAST(COALESCE(strftime('%Y', ({col} + ?) / 1000.0, 'unixepoch'), '0') AS INTEGER) END"
    );
    (key, null_expr, rank)
}

fn group_sql(db: &Db, scope: &Scope, group: &GroupBy, include_subfolders: bool, cat: &FieldCatalog) -> Option<GroupSql> {
    let mut select_params = Vec::new();
    let mut join_params = Vec::new();
    let mut extra_join = String::new();
    let mut nocase = false;
    let (select_key, select_null, select_rank) = match &group.key {
        GroupKey::None => return None,
        GroupKey::Kind => {
            let ptypes = crate::core::formats::plugin_types();
            let base_rank = "CASE a.kind WHEN 'image' THEN '01' WHEN 'video' THEN '02' WHEN 'audio' THEN '03' WHEN 'document' THEN '04' WHEN 'code' THEN '05' WHEN 'link' THEN '06' WHEN 'archive' THEN '07' WHEN 'font' THEN '08' WHEN 'model' THEN '09' ELSE '99' END";
            if ptypes.is_empty() {
                ("'kind:' || a.kind".into(), "(a.kind = 'other')".into(), base_rank.into())
            } else {
                let mut key_cases = String::from("CASE");
                for (label, exts) in &ptypes {
                    if exts.is_empty() {
                        continue;
                    }
                    let ph = vec!["?"; exts.len()].join(",");
                    key_cases.push_str(&format!(" WHEN a.ext IN ({ph}) THEN ?"));
                    select_params.extend(exts.iter().map(|e| Value::Text(e.clone())));
                    select_params.push(Value::Text(format!("ptype:{label}")));
                }
                key_cases.push_str(" ELSE 'kind:' || a.kind END");

                let all_exts: Vec<&String> = ptypes.iter().flat_map(|(_, es)| es.iter()).collect();
                let null_expr = if all_exts.is_empty() {
                    "(a.kind = 'other')".into()
                } else {
                    let ph = vec!["?"; all_exts.len()].join(",");
                    select_params.extend(all_exts.iter().map(|e| Value::Text((*e).clone())));
                    format!("(a.kind = 'other' AND a.ext NOT IN ({ph}))")
                };

                let mut rank_cases = String::from("CASE");
                for (label, exts) in &ptypes {
                    if exts.is_empty() {
                        continue;
                    }
                    let ph = vec!["?"; exts.len()].join(",");
                    rank_cases.push_str(&format!(" WHEN a.ext IN ({ph}) THEN ?"));
                    select_params.extend(exts.iter().map(|e| Value::Text(e.clone())));
                    select_params.push(Value::Text(format!("10:{}", label.to_lowercase())));
                }
                rank_cases.push_str(&format!(" ELSE {base_rank} END"));

                (key_cases, null_expr, rank_cases)
            }
        }
        GroupKey::Ext => {
            nocase = true;
            ("CASE WHEN a.ext = '' THEN 'empty:' ELSE 'ext:' || upper(a.ext) END".into(), "(a.ext = '')".into(), "upper(a.ext)".into())
        }
        GroupKey::Imported => date_group_sql("a.added_at", "a.added_at IS NULL OR a.added_at = 0", &group.dates, &mut select_params),
        GroupKey::Modified => date_group_sql("a.mtime", "a.mtime IS NULL OR a.mtime = 0", &group.dates, &mut select_params),
        GroupKey::Created => date_group_sql("a.ctime", "a.ctime IS NULL OR a.ctime = 0", &group.dates, &mut select_params),
        GroupKey::Rating => ("CASE WHEN a.rating > 0 THEN 'rating:' || a.rating ELSE 'rating:0' END".into(), "(a.rating <= 0)".into(), "a.rating".into()),
        GroupKey::Size => (
            "CASE WHEN a.size <= 0 THEN 'size:empty' WHEN a.size < 102400 THEN 'size:tiny' WHEN a.size < 1048576 THEN 'size:small' WHEN a.size < 16777216 THEN 'size:medium' WHEN a.size < 134217728 THEN 'size:large' ELSE 'size:huge' END".into(),
            "0".into(),
            "CASE WHEN a.size <= 0 THEN 0 WHEN a.size < 102400 THEN 1 WHEN a.size < 1048576 THEN 2 WHEN a.size < 16777216 THEN 3 WHEN a.size < 134217728 THEN 4 ELSE 5 END".into(),
        ),
        GroupKey::Name => {
            let ch = "upper(substr(trim(a.name), 1, 1))";
            (
                format!("CASE WHEN {ch} BETWEEN 'A' AND 'Z' THEN 'name:' || {ch} WHEN {ch} BETWEEN '0' AND '9' THEN 'name:0-9' ELSE 'name:#' END"),
                format!("CASE WHEN ({ch} BETWEEN 'A' AND 'Z') OR ({ch} BETWEEN '0' AND '9') THEN 0 ELSE 1 END"),
                format!("CASE WHEN {ch} BETWEEN '0' AND '9' THEN '0' ELSE {ch} END"),
            )
        }
        GroupKey::Folder => {
            nocase = true;
            match scope {
                Scope::Folder(id) if include_subfolders => {
                    extra_join = " JOIN asset_folders _gaf ON _gaf.asset_id = a.id JOIN (WITH RECURSIVE _sub(id, path) AS (SELECT ?, '' UNION ALL SELECT fo.id, CASE WHEN _sub.path = '' THEN fo.name ELSE _sub.path || ' / ' || fo.name END FROM folders fo JOIN _sub ON fo.parent_id = _sub.id) SELECT id, path FROM _sub) _gf ON _gf.id = _gaf.folder_id".into();
                    join_params.push(Value::Integer(*id));
                    (
                        "CASE WHEN _gf.path = '' THEN 'current:' ELSE 'folder:' || _gf.path END".into(),
                        "CASE WHEN _gf.path = '' THEN 0 ELSE 1 END".into(),
                        "_gf.path".into(),
                    )
                }
                Scope::Folder(_) => ("'current:'".into(), "0".into(), "''".into()),
                Scope::Folders(list) => {
                    let ids: Vec<i64> = if list.is_empty() { vec![-1] } else { list.clone() };
                    let ph = vec!["?"; ids.len()].join(",");
                    join_params.extend(ids.into_iter().map(Value::Integer));
                    if include_subfolders {
                        extra_join = format!(
                            " JOIN asset_folders _gaf ON _gaf.asset_id = a.id JOIN (WITH RECURSIVE _sub(id, path) AS (SELECT id, name FROM folders WHERE id IN ({ph}) UNION ALL SELECT fo.id, _sub.path || ' / ' || fo.name FROM folders fo JOIN _sub ON fo.parent_id = _sub.id) SELECT id, path FROM (SELECT id, path, ROW_NUMBER() OVER (PARTITION BY id ORDER BY length(path) DESC) AS _rn FROM _sub) WHERE _rn = 1) _gf ON _gf.id = _gaf.folder_id"
                        );
                        ("'folder:' || _gf.path".into(), "0".into(), "_gf.path".into())
                    } else {
                        extra_join = format!(" JOIN asset_folders _gaf ON _gaf.asset_id = a.id AND _gaf.folder_id IN ({ph}) JOIN folders _gf ON _gf.id = _gaf.folder_id");
                        ("'folder:' || _gf.name".into(), "0".into(), "_gf.name".into())
                    }
                }
                Scope::Root(id) if !db.root(*id).is_some_and(|r| crate::core::import::eagle::eagle_images_path(&r.path)) => {
                    let dir = "rtrim(rtrim(a.rel_path, replace(a.rel_path, '/', '')), '/')";
                    (
                        format!("CASE WHEN {dir} = '' THEN 'current:' ELSE 'folder:' || replace({dir}, '/', ' / ') END"),
                        format!("CASE WHEN {dir} = '' THEN 0 ELSE 1 END"),
                        format!("replace({dir}, '/', ' / ')"),
                    )
                }
                Scope::RootDir(_, raw) => {
                    let clean = raw.trim_matches('/');
                    let start = clean.chars().count() + 2;
                    let rel = format!("substr(a.rel_path, {start})");
                    let dir = format!("rtrim(rtrim({rel}, replace({rel}, '/', '')), '/')");
                    (
                        format!("CASE WHEN {dir} = '' THEN 'current:' ELSE 'folder:' || replace({dir}, '/', ' / ') END"),
                        format!("CASE WHEN {dir} = '' THEN 0 ELSE 1 END"),
                        format!("replace({dir}, '/', ' / ')"),
                    )
                }
                Scope::SmartFolder(id) if db.smart_group_config(*id).ok().flatten().is_some() => {
                    let (gb, min) = db.smart_group_config(*id).ok().flatten().unwrap();
                    let allowed: Option<Vec<String>> = if min > 1 {
                        Some(db.smart_buckets(*id).unwrap_or_default().into_iter().map(|b| b.value).collect())
                    } else {
                        None
                    };
                    let filter_join = |expr: &str, join_params: &mut Vec<Value>| -> String {
                        match &allowed {
                            None => String::new(),
                            Some(vals) if vals.is_empty() => " LEFT JOIN (SELECT NULL AS val WHERE 0) _gb ON 1 = 0".into(),
                            Some(vals) => {
                                let ph = vec!["(?)"; vals.len()].join(",");
                                join_params.extend(vals.iter().cloned().map(Value::Text));
                                format!(" LEFT JOIN (SELECT column1 AS val FROM (VALUES {ph})) _gb ON _gb.val = {expr}")
                            }
                        }
                    };
                    let scalar_bucket = |expr: String, non_empty: &str, prefix: &str, rank_expr: Option<String>, extra_join: &mut String, join_params: &mut Vec<Value>| -> (String, String, String) {
                        *extra_join = filter_join(&expr, join_params);
                        let cond = if allowed.is_some() { format!("({non_empty} AND _gb.val IS NOT NULL)") } else { non_empty.to_string() };
                        let key = format!("CASE WHEN {cond} THEN '{prefix}' || {expr} ELSE 'empty:' END");
                        let null_expr = format!("(NOT {cond})");
                        let rank = rank_expr.unwrap_or_else(|| format!("COALESCE({expr}, '')"));
                        (key, null_expr, rank)
                    };
                    match gb.as_str() {
                        "year:added" => scalar_bucket("strftime('%Y', a.added_at / 1000, 'unixepoch', 'localtime')".into(), "a.added_at IS NOT NULL", "folder:", None, &mut extra_join, &mut join_params),
                        "month:added" => scalar_bucket("strftime('%Y-%m', a.added_at / 1000, 'unixepoch', 'localtime')".into(), "a.added_at IS NOT NULL", "folder:", None, &mut extra_join, &mut join_params),
                        "year:created" => scalar_bucket("strftime('%Y', a.ctime / 1000, 'unixepoch', 'localtime')".into(), "a.ctime IS NOT NULL", "folder:", None, &mut extra_join, &mut join_params),
                        "month:created" => scalar_bucket("strftime('%Y-%m', a.ctime / 1000, 'unixepoch', 'localtime')".into(), "a.ctime IS NOT NULL", "folder:", None, &mut extra_join, &mut join_params),
                        "year:modified" => scalar_bucket("strftime('%Y', a.mtime / 1000, 'unixepoch', 'localtime')".into(), "a.mtime IS NOT NULL", "folder:", None, &mut extra_join, &mut join_params),
                        "month:modified" => scalar_bucket("strftime('%Y-%m', a.mtime / 1000, 'unixepoch', 'localtime')".into(), "a.mtime IS NOT NULL", "folder:", None, &mut extra_join, &mut join_params),
                        "rating" => {
                            nocase = false;
                            let cond = match &allowed {
                                None => String::new(),
                                Some(vals) if vals.is_empty() => " AND 0".into(),
                                Some(vals) => {
                                    let ph = vec!["?"; vals.len()].join(",");
                                    join_params.extend(vals.iter().cloned().map(Value::Text));
                                    format!(" AND _grb.val IN ({ph})")
                                }
                            };
                            extra_join = format!(
                                " LEFT JOIN (SELECT id AS asset_id, CAST(rating AS TEXT) AS val, rating AS ord FROM assets WHERE rating > 0 UNION ALL SELECT id, 'favorite', 0 FROM assets WHERE favorite = 1 UNION ALL SELECT id, 'explicit', -1 FROM assets WHERE explicit = 1) _grb ON _grb.asset_id = a.id{cond}"
                            );
                            (
                                "CASE WHEN _grb.val IS NULL THEN 'empty:' ELSE 'rating:' || _grb.val END".into(),
                                "(_grb.val IS NULL)".into(),
                                "COALESCE(_grb.ord, -2)".into(),
                            )
                        }
                        "kind" => scalar_bucket("a.kind".into(), "a.kind <> ''", "kind:", None, &mut extra_join, &mut join_params),
                        "ext" => {
                            extra_join = filter_join("a.ext", &mut join_params);
                            let cond = if allowed.is_some() { "(a.ext <> '' AND _gb.val IS NOT NULL)" } else { "(a.ext <> '')" };
                            (
                                format!("CASE WHEN {cond} THEN 'folder:' || upper(a.ext) ELSE 'empty:' END"),
                                format!("(NOT {cond})"),
                                "upper(a.ext)".into(),
                            )
                        }
                        "tag" => {
                            let cond = match &allowed {
                                None => String::new(),
                                Some(vals) if vals.is_empty() => " AND 0".into(),
                                Some(vals) => {
                                    let ph = vec!["?"; vals.len()].join(",");
                                    join_params.extend(vals.iter().cloned().map(Value::Text));
                                    format!(" AND _gsb.val IN ({ph})")
                                }
                            };
                            extra_join = format!(" LEFT JOIN (SELECT DISTINCT x.asset_id, t.name AS val FROM asset_tags x JOIN tags t ON t.id = x.tag_id) _gsb ON _gsb.asset_id = a.id{cond}");
                            (
                                "CASE WHEN _gsb.val IS NULL THEN 'empty:' ELSE 'folder:' || _gsb.val END".into(),
                                "(_gsb.val IS NULL)".into(),
                                "COALESCE(_gsb.val, '')".into(),
                            )
                        }
                        other => {
                            if let Some(f) = other.strip_prefix("field:").and_then(|k| cat.by_key.get(&k.to_lowercase())) {
                                join_params.push(Value::Integer(f.id));
                                let cond = match &allowed {
                                    None => String::new(),
                                    Some(vals) if vals.is_empty() => " AND 0".into(),
                                    Some(vals) => {
                                        let ph = vec!["?"; vals.len()].join(",");
                                        join_params.extend(vals.iter().cloned().map(Value::Text));
                                        format!(" AND _gsb.val IN ({ph})")
                                    }
                                };
                                extra_join = format!(
                                    " LEFT JOIN (SELECT DISTINCT fv.asset_id, CASE WHEN fv.text_value IS NOT NULL THEN fv.text_value ELSE CAST(fv.num_value AS TEXT) END AS val FROM field_values fv WHERE fv.field_id = ? AND (COALESCE(fv.text_value, '') <> '' OR fv.num_value IS NOT NULL)) _gsb ON _gsb.asset_id = a.id{cond}"
                                );
                                let lbl = if matches!(f.ftype, FieldType::Integer | FieldType::Float) {
                                    "CASE WHEN _gsb.val LIKE '%.0' THEN substr(_gsb.val, 1, length(_gsb.val) - 2) ELSE _gsb.val END"
                                } else {
                                    "_gsb.val"
                                };
                                (
                                    format!("CASE WHEN _gsb.val IS NULL THEN 'empty:' ELSE 'folder:' || {lbl} END"),
                                    "(_gsb.val IS NULL)".into(),
                                    format!("COALESCE({lbl}, '')"),
                                )
                            } else {
                                ("'empty:'".into(), "1".into(), "''".into())
                            }
                        }
                    }
                }
                _ => {
                    extra_join = " LEFT JOIN asset_folders _gaf ON _gaf.asset_id = a.id LEFT JOIN (WITH RECURSIVE _fp(id, path) AS (SELECT id, name FROM folders WHERE parent_id IS NULL UNION ALL SELECT fo.id, _fp.path || ' / ' || fo.name FROM folders fo JOIN _fp ON fo.parent_id = _fp.id) SELECT id, path FROM _fp) _gf ON _gf.id = _gaf.folder_id".into();
                    (
                        "CASE WHEN _gf.path IS NULL THEN 'empty:' ELSE 'folder:' || _gf.path END".into(),
                        "(_gf.path IS NULL)".into(),
                        "COALESCE(_gf.path, '')".into(),
                    )
                }
            }
        }
        GroupKey::Location => {
            extra_join = " LEFT JOIN roots _gr_root ON _gr_root.id = a.root_id".into();
            nocase = true;
            let eagle = "(_gr_root.path LIKE '%.library/images' OR _gr_root.path LIKE '%.library\\images')";
            (
                format!("CASE WHEN _gr_root.kind = 'managed' THEN 'location:library' WHEN _gr_root.explicit_only = 0 OR {eagle} THEN 'location:' || a.root_id ELSE 'location:linked' END"),
                format!("CASE WHEN _gr_root.kind = 'managed' THEN 0 WHEN _gr_root.explicit_only = 0 OR {eagle} THEN 1 ELSE 2 END"),
                "COALESCE(_gr_root.label, '')".into(),
            )
        }
        GroupKey::Field(k) => {
            let f = cat.custom(k).filter(|f| f.sorts())?;
            extra_join = " LEFT JOIN field_values _gfv ON _gfv.asset_id = a.id AND _gfv.field_id = ? AND _gfv.idx = 0".into();
            join_params.push(Value::Integer(f.id));
            match &f.ftype {
                FieldType::Date | FieldType::DateTime => date_group_sql("_gfv.num_value", "_gfv.num_value IS NULL", &group.dates, &mut select_params),
                FieldType::Boolean => (
                    "CASE WHEN _gfv.num_value IS NULL THEN 'empty:' WHEN _gfv.num_value <> 0 THEN 'bool:1' ELSE 'bool:0' END".into(),
                    "(_gfv.num_value IS NULL)".into(),
                    "COALESCE(_gfv.num_value, 0)".into(),
                ),
                FieldType::Integer => (
                    "CASE WHEN _gfv.num_value IS NULL THEN 'empty:' ELSE 'text:' || CAST(CAST(_gfv.num_value AS INTEGER) AS TEXT) END".into(),
                    "(_gfv.num_value IS NULL)".into(),
                    "_gfv.num_value".into(),
                ),
                FieldType::Float => (
                    "CASE WHEN _gfv.num_value IS NULL THEN 'empty:' ELSE 'text:' || CAST(_gfv.num_value AS TEXT) END".into(),
                    "(_gfv.num_value IS NULL)".into(),
                    "_gfv.num_value".into(),
                ),
                _ => {
                    nocase = true;
                    (
                        "CASE WHEN COALESCE(_gfv.text_value, '') = '' THEN 'empty:' ELSE 'text:' || _gfv.text_value END".into(),
                        "(COALESCE(_gfv.text_value, '') = '')".into(),
                        "COALESCE(_gfv.text_value, '')".into(),
                    )
                }
            }
        }
    };
    Some(GroupSql { extra_join, select_key, select_null, select_rank, nocase, select_params, join_params })
}

/// ` AND root_id NOT IN (…)`, or nothing for no roots.
pub(super) fn not_in_roots(roots: &[i64]) -> String {
    if roots.is_empty() {
        return String::new();
    }
    format!(" AND root_id NOT IN ({})", roots.iter().map(|r| r.to_string()).collect::<Vec<_>>().join(","))
}

struct SortSql {
    extra_join: String,
    join_params: Vec<Value>,
    order: String,
}

fn sort_sql(sort: &Sort, cat: &FieldCatalog) -> SortSql {
    let dir = if sort.descending { "DESC" } else { "ASC" };
    let plain = |order: String| SortSql { extra_join: String::new(), join_params: Vec::new(), order };
    match &sort.key {
        SortKey::Manual | SortKey::Imported => plain(format!("a.added_at {dir}")),
        SortKey::Modified => plain(format!("a.mtime {dir}")),
        SortKey::Created => plain(format!("a.ctime {dir}")),
        SortKey::Name => plain(format!("a.name COLLATE NAME_ORDER {dir}")),
        SortKey::Ext => plain(format!("a.ext {dir}, a.name COLLATE NAME_ORDER")),
        SortKey::Size => plain(format!("a.size {dir}")),
        SortKey::Resolution => plain(format!("(COALESCE(a.width,0) * COALESCE(a.height,0)) {dir}")),
        SortKey::Rating => plain(format!("a.rating {dir}")),
        SortKey::Duration => plain(format!("a.duration {dir}")),
        SortKey::Random => plain("random()".into()),
        SortKey::Field(k) => match cat.custom(k) {
            Some(f) if f.sorts() => {
                let col = if f.ftype.is_numeric() { "num_value" } else { "text_value" };
                let collate = if f.ftype.is_numeric() { "" } else { " COLLATE NAME_ORDER" };
                let mut extra_join = String::from(" LEFT JOIN field_values _sfv ON _sfv.asset_id = a.id AND _sfv.field_id = ? AND _sfv.idx = 0");
                let mut join_params = vec![Value::Integer(f.id)];
                // NULLs last regardless of direction
                let mut order = format!("_sfv.{col} IS NULL, _sfv.{col}{collate} {dir}");
                // the seasons of a show each count their episodes from 1, as the discs of an album do their tracks
                let parts: &[&str] = match f.key.as_str() {
                    "series" => &["season"],
                    "album" => &["disc", "track"],
                    _ => &[],
                };
                for s in parts.iter().filter_map(|k| cat.custom(k)).filter(|s| s.sorts()) {
                    extra_join.push_str(&format!(" LEFT JOIN field_values _sfv_{0} ON _sfv_{0}.asset_id = a.id AND _sfv_{0}.field_id = ? AND _sfv_{0}.idx = 0", s.key));
                    join_params.push(Value::Integer(s.id));
                    order.push_str(&format!(", _sfv_{0}.num_value IS NULL, _sfv_{0}.num_value ASC", s.key));
                }
                // a field paired with this one (such as series_index with series) orders items within ties
                if let Some(p) = cat.by_key.values().find(|p| p.pair.as_deref() == Some(f.key.as_str()) && p.sorts()) {
                    let pcol = if p.ftype.is_numeric() { "num_value" } else { "text_value" };
                    let pcollate = if p.ftype.is_numeric() { "" } else { " COLLATE NAME_ORDER" };
                    extra_join.push_str(" LEFT JOIN field_values _sfv2 ON _sfv2.asset_id = a.id AND _sfv2.field_id = ? AND _sfv2.idx = 0");
                    join_params.push(Value::Integer(p.id));
                    order.push_str(&format!(", _sfv2.{pcol} IS NULL, _sfv2.{pcol}{pcollate} ASC"));
                }
                SortSql { extra_join, join_params, order }
            }
            _ => plain(format!("a.added_at {dir}")),
        },
    }
}

/// A result list's total size and items per kind, counted as its rows are read: a handful of kinds, so a list beats a map and a row allocates nothing.
#[derive(Default)]
struct Totals {
    size: i64,
    kinds: Vec<KindCount>,
}

impl Totals {
    fn add(&mut self, size: i64, kind: &str) {
        self.size += size;
        match self.kinds.iter_mut().find(|k| k.kind == kind) {
            Some(k) => k.count += 1,
            None => self.kinds.push(KindCount { kind: kind.to_string(), count: 1 }),
        }
    }

    fn finish(mut self) -> SearchSummary {
        self.kinds.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.kind.cmp(&b.kind)));
        SearchSummary { size: self.size, kinds: self.kinds }
    }
}

/// A text column read without copying it; a value that isn't text reads as empty.
fn text_ref<'r>(r: &'r rusqlite::Row, i: usize) -> &'r str {
    match r.get_ref(i) {
        Ok(rusqlite::types::ValueRef::Text(t)) => std::str::from_utf8(t).unwrap_or(""),
        _ => "",
    }
}

impl Db {
    /// Run a scope + query + sort against the index. Returns ids and aspect ratios in order.
    /// Only two numbers per match leave the database; rows are fetched later per visible page.
    pub fn search(&self, scope: &Scope, query_text: &str, sort: &Sort, include_subfolders: bool, cat: &FieldCatalog) -> DbResult<Vec<(AssetId, f32)>> {
        self.search_first(scope, query_text, sort, include_subfolders, cat, None)
    }

    /// The first `limit` matches of a search, in its order.
    pub fn search_first(&self, scope: &Scope, query_text: &str, sort: &Sort, include_subfolders: bool, cat: &FieldCatalog, limit: Option<usize>) -> DbResult<Vec<(AssetId, f32)>> {
        let plan = self.search_plan(scope, query_text, sort, include_subfolders, cat)?;
        let sort_sql = match plan.forced_sort {
            Some(order) => SortSql { extra_join: String::new(), join_params: Vec::new(), order },
            None => sort_sql(sort, cat),
        };
        let mut params = Vec::with_capacity(sort_sql.join_params.len() + plan.params.len());
        params.extend(sort_sql.join_params);
        params.extend(plan.params);
        let limit = limit.map(|n| format!(" LIMIT {n}")).unwrap_or_default();
        // items that tie, as those without a value of the field sorted by, stay newest first as the default view has them
        let sql = format!("SELECT a.id, {SHOWN_ASPECT} FROM assets a{}{} WHERE {} ORDER BY {}, a.added_at DESC, a.id{limit}", sort_sql.extra_join, plan.joins, plan.filter, sort_sql.order);
        let mut st = self.conn.prepare(&sql).map_err(e)?;
        let rows = st.query_map(params_from_iter(params.iter()), |r| Ok((r.get::<_, i64>(0)?, r.get::<_, f64>(1)? as f32))).map_err(e)?;
        Ok(rows.filter_map(|r| r.ok()).collect())
    }

    /// How many items of each kind and extension these scopes hold together, with what is inside them.
    pub fn types_in(&self, scopes: &[Scope]) -> DbResult<Vec<(String, String, i64)>> {
        if scopes.is_empty() {
            return Ok(Vec::new());
        }
        let cat = self.field_catalog();
        let mut params = Vec::new();
        let mut parts = Vec::new();
        for scope in scopes {
            let plan = self.search_plan(scope, "", &Sort::default(), true, &cat)?;
            parts.push(format!("SELECT a.id, a.kind, a.ext FROM assets a{} WHERE {}", plan.joins, plan.filter));
            params.extend(plan.params);
        }
        let sql = format!("SELECT kind, ext, count(*) FROM ({}) GROUP BY 1, 2", parts.join(" UNION "));
        let mut st = self.conn.prepare(&sql).map_err(e)?;
        let rows = st.query_map(params_from_iter(params.iter()), |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).map_err(e)?;
        rows.collect::<Result<_, _>>().map_err(e)
    }

    /// Run a scope + query + sort against the index, accumulating total size and per-kind counts in the same pass.
    pub fn search_with_summary(&self, scope: &Scope, query_text: &str, sort: &Sort, include_subfolders: bool, cat: &FieldCatalog) -> DbResult<(Vec<(AssetId, f32)>, SearchSummary)> {
        let plan = self.search_plan(scope, query_text, sort, include_subfolders, cat)?;
        let sort_sql = match plan.forced_sort {
            Some(order) => SortSql { extra_join: String::new(), join_params: Vec::new(), order },
            None => sort_sql(sort, cat),
        };
        let mut params = Vec::with_capacity(sort_sql.join_params.len() + plan.params.len());
        params.extend(sort_sql.join_params);
        params.extend(plan.params);
        let sql = format!("SELECT a.id, {SHOWN_ASPECT}, a.size, a.kind FROM assets a{}{} WHERE {} ORDER BY {}, a.added_at DESC, a.id", sort_sql.extra_join, plan.joins, plan.filter, sort_sql.order);
        let mut st = self.conn.prepare(&sql).map_err(e)?;
        let mut q = st.query(params_from_iter(params.iter())).map_err(e)?;
        let mut rows = Vec::new();
        let mut totals = Totals::default();
        while let Some(r) = q.next().map_err(e)? {
            let (Ok(id), Ok(aspect), Ok(size)) = (r.get::<_, i64>(0), r.get::<_, f64>(1), r.get::<_, i64>(2)) else { continue };
            rows.push((id, aspect as f32));
            totals.add(size, text_ref(r, 3));
        }
        Ok((rows, totals.finish()))
    }

    /// Run a scope + query + sort grouped into contiguous runs, returning `(id, aspect)` pairs, compact group spans, and deduplicated totals.
    pub fn search_grouped(&self, scope: &Scope, query_text: &str, sort: &Sort, group: &GroupBy, include_subfolders: bool, cat: &FieldCatalog) -> DbResult<(Vec<(AssetId, f32)>, Vec<GroupSpan>, SearchSummary)> {
        if group.key == GroupKey::Folder {
            if let Scope::SmartFolder(id) = scope {
                if self.smart_group_config(*id)?.is_none() {
                    let kids = self.smart_descendants(*id)?;
                    if !kids.is_empty() {
                        return self.search_grouped_smart_children(scope, &kids, query_text, sort, include_subfolders, group.descending, cat);
                    }
                }
            }
        }
        let Some(gs) = group_sql(self, scope, group, include_subfolders, cat) else {
            let (rows, sum) = self.search_with_summary(scope, query_text, sort, include_subfolders, cat)?;
            return Ok((rows, vec![], sum));
        };
        let plan = self.search_plan(scope, query_text, sort, include_subfolders, cat)?;
        let sort_sql = match plan.forced_sort {
            Some(order) => SortSql { extra_join: String::new(), join_params: Vec::new(), order },
            None => sort_sql(sort, cat),
        };
        let gdir = if group.descending { "DESC" } else { "ASC" };
        let collate = if gs.nocase { " COLLATE NAME_ORDER" } else { "" };
        // extra joins precede plan.joins so positional params follow select -> group join -> sort join -> plan without interleaving
        let sql = format!(
            "SELECT a.id, {SHOWN_ASPECT}, {} AS _gk, {} AS _gn, {} AS _gr, a.size, a.kind FROM assets a{}{}{} WHERE {} ORDER BY _gn ASC, _gr{collate} {gdir}, _gk{collate} ASC, {}, a.added_at DESC, a.id",
            gs.select_key, gs.select_null, gs.select_rank, gs.extra_join, sort_sql.extra_join, plan.joins, plan.filter, sort_sql.order
        );
        let mut params = Vec::with_capacity(gs.select_params.len() + gs.join_params.len() + sort_sql.join_params.len() + plan.params.len());
        params.extend(gs.select_params);
        params.extend(gs.join_params);
        params.extend(sort_sql.join_params);
        params.extend(plan.params);
        let mut st = self.conn.prepare(&sql).map_err(e)?;
        let mut q = st.query(params_from_iter(params.iter())).map_err(e)?;
        let mut rows: Vec<(AssetId, f32)> = Vec::new();
        let mut groups: Vec<GroupSpan> = Vec::new();
        // the last group's key as read, so the rows of one group (most of them) are matched without folding case or allocating
        let mut last_raw = String::new();
        let mut totals = Totals::default();
        let mut seen: Option<std::collections::HashSet<AssetId>> = if gs.extra_join.is_empty() { None } else { Some(std::collections::HashSet::new()) };
        while let Some(r) = q.next().map_err(e)? {
            let (Ok(id), Ok(aspect), Ok(size)) = (r.get::<_, i64>(0), r.get::<_, f64>(1), r.get::<_, i64>(5)) else { continue };
            let gk = text_ref(r, 2);
            let idx = rows.len() as u32;
            rows.push((id, aspect as f32));
            if seen.as_mut().is_none_or(|s| s.insert(id)) {
                totals.add(size, text_ref(r, 6));
            }
            if let Some(last) = groups.last_mut().filter(|_| gk == last_raw) {
                last.count += 1;
                continue;
            }
            let cmp = if gs.nocase { gk.to_lowercase() } else { gk.to_string() };
            last_raw.clear();
            last_raw.push_str(gk);
            if let Some(last) = groups.last_mut().filter(|l| l.key == cmp) {
                last.count += 1;
            } else {
                let (kind, val) = gk.split_once(':').unwrap_or(("text", gk));
                groups.push(GroupSpan { key: cmp, kind: kind.to_string(), val: val.to_string(), start: idx, count: 1 });
            }
        }
        Ok((rows, groups, totals.finish()))
    }

    fn search_grouped_smart_children(&self, scope: &Scope, kids: &[(i64, String)], query_text: &str, sort: &Sort, include_subfolders: bool, descending: bool, cat: &FieldCatalog) -> DbResult<(Vec<(AssetId, f32)>, Vec<GroupSpan>, SearchSummary)> {
        let (base, summary) = self.search_with_summary(scope, query_text, sort, include_subfolders, cat)?;
        if base.is_empty() {
            return Ok((vec![], vec![], summary));
        }
        let mut kid_sets: Vec<(String, std::collections::HashSet<AssetId>)> = Vec::with_capacity(kids.len());
        let mut any_matched = std::collections::HashSet::new();
        for (kid_id, path) in kids {
            let ids: std::collections::HashSet<AssetId> = self.search(&Scope::SmartFolder(*kid_id), "", &Sort::default(), false, cat)?.into_iter().map(|(id, _)| id).collect();
            any_matched.extend(ids.iter().copied());
            kid_sets.push((path.clone(), ids));
        }
        kid_sets.sort_by(|a, b| {
            let ord = natural_cmp(&a.0, &b.0);
            if descending { ord.reverse() } else { ord }
        });
        let mut rows = Vec::with_capacity(base.len());
        let mut groups = Vec::new();
        let direct_start = rows.len() as u32;
        for &(id, aspect) in &base {
            if !any_matched.contains(&id) {
                rows.push((id, aspect));
            }
        }
        let direct_count = rows.len() as u32 - direct_start;
        if direct_count > 0 {
            groups.push(GroupSpan { key: "current:".into(), kind: "current".into(), val: String::new(), start: direct_start, count: direct_count });
        }
        for (path, ids) in kid_sets {
            let start = rows.len() as u32;
            for &(id, aspect) in &base {
                if ids.contains(&id) {
                    rows.push((id, aspect));
                }
            }
            let count = rows.len() as u32 - start;
            if count > 0 {
                groups.push(GroupSpan { key: format!("folder:{}", path.to_lowercase()), kind: "folder".into(), val: path, start, count });
            }
        }
        Ok((rows, groups, summary))
    }

    /// How many items a search finds, without sorting them.
    pub fn search_count(&self, scope: &Scope, query_text: &str, include_subfolders: bool, cat: &FieldCatalog) -> DbResult<i64> {
        let plan = self.search_plan(scope, query_text, &Sort::default(), include_subfolders, cat)?;
        let sql = format!("SELECT count(*) FROM assets a{} WHERE {}", plan.joins, plan.filter);
        self.conn.query_row(&sql, params_from_iter(plan.params.iter()), |r| r.get(0)).map_err(e)
    }

    pub(super) fn search_plan(&self, scope: &Scope, query_text: &str, sort: &Sort, include_subfolders: bool, cat: &FieldCatalog) -> DbResult<SearchPlan> {
        let mut params: Vec<Value> = Vec::new();
        let mut joins = String::new();
        let mut wh: Vec<String> = Vec::new();
        let mut forced_sort: Option<String> = None;
        wh.push(ITEMS.into());
        match scope {
            Scope::All => wh.push("a.deleted = 0".into()),
            Scope::Favorites => wh.push("a.deleted = 0 AND a.favorite = 1".into()),
            Scope::Uncategorized => {
                wh.push("a.deleted = 0".into());
                wh.push(UNCATEGORIZED.into());
            }
            Scope::Untagged => {
                wh.push("a.deleted = 0".into());
                wh.push("NOT EXISTS (SELECT 1 FROM asset_tags t WHERE t.asset_id = a.id)".into());
            }
            Scope::Recent => {
                wh.push("a.deleted = 0 AND a.last_used IS NOT NULL".into());
                forced_sort = Some("a.last_used DESC".into());
            }
            Scope::Random => {
                wh.push("a.deleted = 0".into());
                forced_sort = Some("random()".into());
            }
            Scope::Listed(ids) => {
                joins.push_str(" JOIN json_each(?) _listed ON _listed.value = a.id");
                params.push(Value::Text(serde_json::json!(ids).to_string()));
                wh.push("a.deleted = 0".into());
                forced_sort = Some("_listed.key".into());
            }
            Scope::Trash => wh.push(format!("({IN_TRASH})")),
            Scope::Missing => wh.push("a.deleted = 0 AND a.status <> 0".into()),
            Scope::Roots(list) => {
                let ph = vec!["?"; list.len().max(1)].join(",");
                wh.push(format!("a.deleted = 0 AND a.root_id IN ({ph})"));
                if list.is_empty() {
                    params.push(Value::Integer(-1));
                }
                params.extend(list.iter().map(|i| Value::Integer(*i)));
            }
            Scope::Folders(list) => {
                wh.push("a.deleted = 0".into());
                let ph = vec!["?"; list.len().max(1)].join(",");
                if list.is_empty() {
                    params.push(Value::Integer(-1));
                }
                if include_subfolders {
                    let seeds = vec!["SELECT ?"; list.len().max(1)].join(" UNION ALL ");
                    wh.push(format!(
                        "a.id IN (WITH RECURSIVE sub(id) AS ({seeds} UNION ALL SELECT fo.id FROM folders fo JOIN sub ON fo.parent_id = sub.id)
                         SELECT f.asset_id FROM asset_folders f WHERE f.folder_id IN (SELECT id FROM sub))"
                    ));
                } else {
                    wh.push(format!("a.id IN (SELECT asset_id FROM asset_folders WHERE folder_id IN ({ph}))"));
                }
                params.extend(list.iter().map(|i| Value::Integer(*i)));
            }
            Scope::Root(id) => {
                if include_subfolders || self.root(*id).is_some_and(|r| crate::core::import::eagle::eagle_images_path(&r.path)) {
                    wh.push("a.deleted = 0 AND a.root_id = ?".into());
                } else {
                    wh.push("a.deleted = 0 AND a.root_id = ? AND instr(a.rel_path, '/') = 0".into());
                }
                params.push(Value::Integer(*id));
            }
            Scope::RootDir(id, dir) => {
                let clean = dir.trim_matches('/');
                let lo = format!("{clean}/");
                let hi = format!("{clean}0");
                let plen = lo.chars().count() as i64;
                if include_subfolders {
                    wh.push("a.deleted = 0 AND a.root_id = ? AND a.rel_path >= ? AND a.rel_path < ?".into());
                    params.push(Value::Integer(*id));
                    params.push(Value::Text(lo));
                    params.push(Value::Text(hi));
                } else {
                    wh.push("a.deleted = 0 AND a.root_id = ? AND a.rel_path >= ? AND a.rel_path < ? AND instr(substr(a.rel_path, ?), '/') = 0".into());
                    params.push(Value::Integer(*id));
                    params.push(Value::Text(lo));
                    params.push(Value::Text(hi));
                    params.push(Value::Integer(plen + 1));
                }
            }
            Scope::Tag(id) => {
                wh.push("a.deleted = 0 AND a.id IN (SELECT asset_id FROM asset_tags WHERE tag_id = ?)".into());
                params.push(Value::Integer(*id));
            }
            Scope::TagGroup(id) => {
                wh.push(if include_subfolders {
                    "a.deleted = 0 AND a.id IN (WITH RECURSIVE sub(id) AS (SELECT ? UNION SELECT g.id FROM tag_groups g JOIN sub ON g.parent_id = sub.id)
                     SELECT x.asset_id FROM asset_tags x JOIN tag_group_members m ON m.tag_id = x.tag_id WHERE m.group_id IN (SELECT id FROM sub))"
                        .into()
                } else {
                    "a.deleted = 0 AND a.id IN (SELECT x.asset_id FROM asset_tags x JOIN tag_group_members m ON m.tag_id = x.tag_id WHERE m.group_id = ?)".into()
                });
                params.push(Value::Integer(*id));
            }
            Scope::Folder(id) => {
                wh.push("a.deleted = 0".into());
                if sort.key == SortKey::Manual && !include_subfolders {
                    joins.push_str(" JOIN asset_folders af ON af.asset_id = a.id AND af.folder_id = ?");
                    params.push(Value::Integer(*id));
                    forced_sort = Some(format!("af.position {}", if sort.descending { "DESC" } else { "ASC" }));
                } else if include_subfolders {
                    wh.push(
                        "a.id IN (WITH RECURSIVE sub(id) AS (SELECT ? UNION ALL SELECT fo.id FROM folders fo JOIN sub ON fo.parent_id = sub.id)
                         SELECT f.asset_id FROM asset_folders f WHERE f.folder_id IN (SELECT id FROM sub))"
                            .into(),
                    );
                    params.push(Value::Integer(*id));
                } else {
                    wh.push("a.id IN (SELECT asset_id FROM asset_folders WHERE folder_id = ?)".into());
                    params.push(Value::Integer(*id));
                }
            }
            Scope::SmartFolder(id) | Scope::SmartBucket(id, _) => {
                wh.push("a.deleted = 0".into());
                // a subfolder narrows what its parents find
                let mut chain = self.smart_folder_rules(*id)?;
                let own = chain.pop().unwrap_or_default();
                for q in chain.iter().filter(|q| !q.trim().is_empty()) {
                    let c = query::compile::compile_str(q, cat)?;
                    wh.push(c.sql);
                    params.extend(c.params);
                }
                let gb = self.smart_group_by(*id)?;
                let (sql, ps) = self.smart_own(*id, &own, gb.as_deref(), cat, 0)?;
                wh.push(sql);
                params.extend(ps);
                if let Scope::SmartBucket(_, val) = scope {
                    let (bsql, bps) = match gb.as_deref() {
                        Some(gb) => self.smart_bucket_cond(gb, val, cat)?,
                        None => ("0".into(), vec![]),
                    };
                    wh.push(bsql);
                    params.extend(bps);
                }
            }
        }
        // params so far belong to joins + scope; the user query comes last
        let qt = query_text.trim();
        if !qt.is_empty() {
            let c = query::compile::compile_str(qt, cat)?;
            wh.push(c.sql);
            params.extend(c.params);
        }
        let filter = if wh.is_empty() { "1".to_string() } else { wh.join(" AND ") };
        Ok(SearchPlan { joins, filter, params, forced_sort })
    }

    pub fn record_search(&self, q: &str) -> DbResult<()> {
        let q = q.trim();
        if q.is_empty() {
            return Ok(());
        }
        self.conn
            .execute(
                "INSERT INTO search_history(query, used_at) VALUES(?, ?)
                 ON CONFLICT(query) DO UPDATE SET used_at = excluded.used_at, uses = uses + 1",
                params![q, now_ms()],
            )
            .map_err(e)?;
        self.conn
            .execute("DELETE FROM search_history WHERE query NOT IN (SELECT query FROM search_history ORDER BY used_at DESC LIMIT 50)", [])
            .map_err(e)?;
        Ok(())
    }

    pub fn search_history(&self) -> Vec<String> {
        let Ok(mut st) = self.conn.prepare("SELECT query FROM search_history ORDER BY used_at DESC LIMIT 20") else {
            return vec![];
        };
        st.query_map([], |r| r.get(0)).map(|r| r.filter_map(|x| x.ok()).collect()).unwrap_or_default()
    }

    /// Load `ids` into `temp.sel` in batched multi-row inserts inside a savepoint.
    fn load_temp_sel(&self, ids: &[AssetId]) -> DbResult<()> {
        self.conn.execute_batch("SAVEPOINT sel_load; CREATE TEMP TABLE IF NOT EXISTS sel(id INTEGER PRIMARY KEY); DELETE FROM temp.sel;").map_err(e)?;
        let res = (|| {
            for chunk in ids.chunks(500) {
                let ph = vec!["(?)"; chunk.len()].join(",");
                let mut st = self.conn.prepare_cached(&format!("INSERT OR IGNORE INTO temp.sel(id) VALUES {ph}")).map_err(e)?;
                st.execute(params_from_iter(chunk.iter())).map_err(e)?;
            }
            Ok(())
        })();
        if res.is_ok() {
            self.conn.execute_batch("RELEASE sel_load").map_err(e)?;
        } else {
            let _ = self.conn.execute_batch("ROLLBACK TO sel_load; RELEASE sel_load");
        }
        res
    }

    /// Totals for a selection (or a whole folder): count, total size, and only the tags and
    /// folders shared by every item (what the Inspector shows for a multi-selection).
    pub fn selection_summary(&self, ids: &[AssetId]) -> DbResult<serde_json::Value> {
        self.load_temp_sel(ids)?;
        let (n, size, w, h, dur, rating_min, rating_max, fav_min, fav_max, exp_min, exp_max, notes, note, urls, url): (i64, i64, Option<i64>, Option<i64>, Option<f64>, i64, i64, i64, i64, i64, i64, i64, String, i64, String) = self
            .conn
            .query_row(
                "SELECT count(*), COALESCE(sum(a.size),0), max(a.width), max(a.height), sum(a.duration), COALESCE(min(a.rating),0), COALESCE(max(a.rating),0), COALESCE(min(a.favorite),0), COALESCE(max(a.favorite),0), COALESCE(min(a.explicit),0), COALESCE(max(a.explicit),0), count(DISTINCT a.annotation), COALESCE(min(a.annotation), ''), count(DISTINCT a.source_url), COALESCE(min(a.source_url), '')
                 FROM assets a JOIN temp.sel s ON s.id = a.id",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?, r.get(8)?, r.get(9)?, r.get(10)?, r.get(11)?, r.get(12)?, r.get(13)?, r.get(14)?)),
            )
            .map_err(e)?;
        let shared = |table: &str, key: &str, names: &str| -> DbResult<Vec<serde_json::Value>> {
            let sql = format!(
                "SELECT n.id, n.name FROM {table} x JOIN temp.sel s ON s.id = x.asset_id JOIN {names} n ON n.id = x.{key}
                 GROUP BY n.id HAVING count(*) = ?1 ORDER BY n.name COLLATE NAME_ORDER"
            );
            let mut st = self.conn.prepare(&sql).map_err(e)?;
            let rows = st.query_map([n], |r| Ok(serde_json::json!({"id": r.get::<_, i64>(0)?, "name": r.get::<_, String>(1)?}))).map_err(e)?;
            Ok(rows.filter_map(|r| r.ok()).collect())
        };
        let kinds: Vec<serde_json::Value> = {
            let mut st = self.conn.prepare("SELECT a.kind, count(*) FROM assets a JOIN temp.sel s ON s.id = a.id GROUP BY a.kind ORDER BY 2 DESC").map_err(e)?;
            let rows = st.query_map([], |r| Ok(serde_json::json!({"kind": r.get::<_, String>(0)?, "count": r.get::<_, i64>(1)?}))).map_err(e)?;
            rows.filter_map(|r| r.ok()).collect()
        };
        let any_tag: bool = self.conn.query_row("SELECT EXISTS(SELECT 1 FROM asset_tags x JOIN temp.sel s ON s.id = x.asset_id)", [], |r| r.get(0)).map_err(e)?;
        Ok(serde_json::json!({
            "count": n, "size": size, "maxWidth": w, "maxHeight": h, "duration": dur,
            "ratingMin": rating_min, "ratingMax": rating_max,
            "favoriteMin": fav_min, "favoriteMax": fav_max,
            "explicitMin": exp_min, "explicitMax": exp_max,
            "annotation": (notes <= 1).then_some(note), "url": (urls <= 1).then_some(url),
            "tags": shared("asset_tags", "tag_id", "tags")?, "anyTag": any_tag, "folders": shared("asset_folders", "folder_id", "folders")?, "kinds": kinds,
        }))
    }

    /// Counts shown next to the Rating and Shape filter options, for the given items.
    /// A landscape picture also counts towards 4:3 / 16:9.
    pub fn filter_facets(&self, ids: &[AssetId]) -> DbResult<serde_json::Value> {
        use std::collections::HashMap;
        use crate::core::consts::{PANORAMIC_RATIO as R, RATIO_TOLERANCE as T};
        self.load_temp_sel(ids)?;
        let mut rating_counts: HashMap<i64, i64> = HashMap::new();
        let mut kind_counts: HashMap<String, i64> = HashMap::new();
        let mut ext_counts: HashMap<String, i64> = HashMap::new();
        let mut anim_ext_counts: HashMap<String, i64> = HashMap::new();
        let (mut landscape, mut portrait, mut square, mut wide, mut tall, mut r43, mut r169) = (0i64, 0i64, 0i64, 0i64, 0i64, 0i64, 0i64);
        let (mut animated, mut favorite, mut explicit) = (0i64, 0i64, 0i64);
        {
            let mut st = self.conn.prepare_cached("SELECT a.rating, a.width, a.height, COALESCE(a.animated, 0), a.favorite, a.explicit, a.kind, a.ext FROM assets a JOIN temp.sel s ON s.id = a.id").map_err(e)?;
            let mut rows = st.query([]).map_err(e)?;
            while let Some(row) = rows.next().map_err(e)? {
                let r: i64 = row.get(0).map_err(e)?;
                let w: Option<i64> = row.get(1).map_err(e)?;
                let h: Option<i64> = row.get(2).map_err(e)?;
                let anim: i64 = row.get(3).map_err(e)?;
                let fav: i64 = row.get(4).map_err(e)?;
                let exp: i64 = row.get(5).map_err(e)?;
                let kind: String = row.get(6).map_err(e)?;
                let ext: String = row.get(7).map_err(e)?;
                *rating_counts.entry(r).or_insert(0) += 1;
                *kind_counts.entry(kind).or_insert(0) += 1;
                if anim != 0 {
                    animated += 1;
                    *anim_ext_counts.entry(ext.clone()).or_insert(0) += 1;
                }
                *ext_counts.entry(ext).or_insert(0) += 1;
                if fav != 0 { favorite += 1; }
                if exp != 0 { explicit += 1; }
                if let (Some(w), Some(h)) = (w, h) {
                    if w > 0 && h > 0 {
                        let ratio = w as f64 / h as f64;
                        if w > h {
                            if ratio < R { landscape += 1; } else { wide += 1; }
                        } else if h > w {
                            if (h as f64 / w as f64) < R { portrait += 1; } else { tall += 1; }
                        } else {
                            square += 1;
                        }
                        if (ratio - 4.0 / 3.0).abs() <= T { r43 += 1; }
                        if (ratio - 16.0 / 9.0).abs() <= T { r169 += 1; }
                    }
                }
            }
        }
        let rating: serde_json::Map<String, serde_json::Value> = rating_counts.into_iter().map(|(k, n)| (k.to_string(), n.into())).collect();
        let kinds: serde_json::Map<String, serde_json::Value> = kind_counts.into_iter().map(|(k, n)| (k, n.into())).collect();
        let exts: serde_json::Map<String, serde_json::Value> = ext_counts.into_iter().map(|(k, n)| (k, n.into())).collect();
        let moving: serde_json::Map<String, serde_json::Value> = anim_ext_counts.into_iter().map(|(k, n)| (k, n.into())).collect();
        let shape = serde_json::json!({ "landscape": landscape, "portrait": portrait, "square": square, "wide": wide, "tall": tall, "4:3": r43, "16:9": r169 });
        // keyed in lower case, as folder_color compares colours
        let mut folder_colors = serde_json::Map::new();
        {
            let mut st = self.conn.prepare("SELECT lower(n.color), count(DISTINCT x.asset_id) FROM asset_folders x JOIN folders n ON n.id = x.folder_id JOIN temp.sel s ON s.id = x.asset_id WHERE COALESCE(n.color, '') <> '' GROUP BY lower(n.color)").map_err(e)?;
            let rows = st.query_map([], |x| Ok((x.get::<_, String>(0)?, x.get::<_, i64>(1)?))).map_err(e)?;
            for (k, n) in rows.flatten() {
                folder_colors.insert(k, n.into());
            }
        }
        Ok(serde_json::json!({ "rating": rating, "favorite": favorite, "explicit": explicit, "shape": shape, "kinds": kinds, "exts": exts, "animatedExts": moving, "animated": animated, "folderColors": folder_colors, "total": ids.len() }))
    }

    /// One field's values among the given items with how many items have each, most common first, for its filter menu. Values longer than a short line (prompts) are left to "contains".
    /// `tag` and `folder`, which no field can be called, answer their ids.
    pub fn field_facets(&self, ids: &[AssetId], key: &str) -> DbResult<serde_json::Value> {
        const MAX_VALUES: i64 = 300;
        const MAX_LEN: i64 = 120;
        if let Some((table, id)) = match key { "tag" => Some(("asset_tags", "tag_id")), "folder" => Some(("asset_folders", "folder_id")), _ => None } {
            self.load_temp_sel(ids)?;
            let set: i64 = self.conn.query_row(&format!("SELECT count(DISTINCT x.asset_id) FROM {table} x JOIN temp.sel s ON s.id = x.asset_id"), [], |r| r.get(0)).map_err(e)?;
            let mut st = self.conn.prepare(&format!("SELECT x.{id}, count(*) FROM {table} x JOIN temp.sel s ON s.id = x.asset_id GROUP BY x.{id}")).map_err(e)?;
            let values = st.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?))).map_err(e)?.collect::<Result<Vec<_>, _>>().map_err(e)?;
            return Ok(serde_json::json!({ "values": values, "set": set, "total": ids.len() }));
        }
        let Some((field_id, numeric)) = self.conn.query_row("SELECT id, type IN ('integer', 'float', 'boolean') FROM fields WHERE key = ?", [key], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, bool>(1)?))).optional().map_err(e)? else {
            return Ok(serde_json::json!({ "values": [], "set": 0 }));
        };
        self.load_temp_sel(ids)?;
        let set: i64 = self.conn.query_row("SELECT count(DISTINCT v.asset_id) FROM field_values v JOIN temp.sel s ON s.id = v.asset_id WHERE v.field_id = ?", [field_id], |r| r.get(0)).map_err(e)?;
        let sql = if numeric {
            "SELECT v.num_value, count(DISTINCT v.asset_id) FROM field_values v JOIN temp.sel s ON s.id = v.asset_id WHERE v.field_id = ?1 AND v.num_value IS NOT NULL GROUP BY v.num_value ORDER BY 2 DESC, 1 LIMIT ?2"
        } else {
            "SELECT v.text_value, count(DISTINCT v.asset_id) FROM field_values v JOIN temp.sel s ON s.id = v.asset_id WHERE v.field_id = ?1 AND v.text_value <> '' AND length(v.text_value) <= ?3 GROUP BY v.text_value COLLATE NOCASE ORDER BY 2 DESC, 1 COLLATE NAME_ORDER LIMIT ?2"
        };
        let mut st = self.conn.prepare(sql).map_err(e)?;
        let row = |r: &rusqlite::Row| -> rusqlite::Result<serde_json::Value> {
            let v: rusqlite::types::Value = r.get(0)?;
            let n: i64 = r.get(1)?;
            Ok(match v {
                rusqlite::types::Value::Real(x) => serde_json::json!([x, n]),
                rusqlite::types::Value::Integer(x) => serde_json::json!([x, n]),
                rusqlite::types::Value::Text(t) => serde_json::json!([t, n]),
                _ => serde_json::Value::Null,
            })
        };
        let values: Vec<serde_json::Value> = if numeric { st.query_map(params![field_id, MAX_VALUES], row) } else { st.query_map(params![field_id, MAX_VALUES, MAX_LEN], row) }.map_err(e)?.flatten().filter(|v| !v.is_null()).collect();
        Ok(serde_json::json!({ "values": values, "set": set, "total": ids.len() }))
    }
}
