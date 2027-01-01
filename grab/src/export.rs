//! `grab export`: the supported machine-readable view of `_grab/state.db`.

use std::io::Write;
use std::path::Path;

use rusqlite::types::ValueRef;

use crate::json::quote;
use crate::seen::{self, SCHEMA_VERSION};

const RECORDS: [(&str, &str); 3] = [
    (
        "run",
        "SELECT id,mode,status,started_at,finished_at,termination_reason,package_version,
                config_hash,seed_origin
         FROM crawl_runs ORDER BY id",
    ),
    (
        "resource",
        "SELECT kind,key,url,final_url,local_path,status,discovery_source,referer,depth,attempts,
                http_status,content_type,content_length,content_hash,fetched_at,failure_kind,
                failure_reason
         FROM capture_manifest ORDER BY kind,key",
    ),
    (
        "discovery",
        "SELECT run_id,kind,canonical_key AS key,raw_url AS url,source_url,discovery_source,
                accepted,reason,occurrences
         FROM discovery_events ORDER BY run_id,kind,canonical_key,accepted,reason,policy_id",
    ),
];

pub(crate) fn export(root: &Path, out: &mut impl Write) -> Result<(), String> {
    let state_path = root.join("_grab").join("state.db");
    if !state_path.is_file() {
        return Err(format!(
            "{}: no state.db found at '{}'",
            root.display(),
            state_path.display()
        ));
    }
    let failed = |error: rusqlite::Error| format!("{}: read state.db: {error}", root.display());
    let mut connection = seen::open_for_query(&state_path).map_err(failed)?;
    // One transaction gives every record the same snapshot of a running crawl.
    let snapshot = connection.transaction().map_err(failed)?;
    let version: i64 = snapshot
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .map_err(failed)?;
    if version != SCHEMA_VERSION {
        return Err(format!(
            "{}: state.db has schema {version}, expected {SCHEMA_VERSION}",
            root.display()
        ));
    }
    let mut counts = Vec::with_capacity(RECORDS.len());
    for (kind, query) in RECORDS {
        let mut statement = snapshot.prepare(query).map_err(failed)?;
        let columns: Vec<String> = statement
            .column_names()
            .into_iter()
            .map(String::from)
            .collect();
        let mut rows = statement.query([]).map_err(failed)?;
        let mut count = 0;
        while let Some(row) = rows.next().map_err(failed)? {
            let mut line = format!("{{\"type\":\"{kind}\"");
            for (index, column) in columns.iter().enumerate() {
                let value = match row.get_ref(index).map_err(failed)? {
                    ValueRef::Integer(flag) if column == "accepted" => (flag != 0).to_string(),
                    ValueRef::Integer(number) => number.to_string(),
                    ValueRef::Text(text) if !text.is_empty() => {
                        quote(&String::from_utf8_lossy(text))
                    }
                    ValueRef::Text(_) | ValueRef::Null => "null".into(),
                    ValueRef::Real(_) | ValueRef::Blob(_) => {
                        return Err(format!(
                            "{}: {kind} column {column} has an unexpected type",
                            root.display()
                        ));
                    }
                };
                line.push_str(&format!(",\"{column}\":{value}"));
            }
            writeln!(out, "{line}}}").map_err(|error| format!("write output: {error}"))?;
            count += 1;
        }
        counts.push(format!("\"{kind}\":{count}"));
    }
    writeln!(
        out,
        "{{\"type\":\"finished\",\"version\":1,{}}}",
        counts.join(",")
    )
    .and_then(|()| out.flush())
    .map_err(|error| format!("write output: {error}"))
}
