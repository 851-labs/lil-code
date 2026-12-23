//! Start from the sparse organization records. A thread can arrive on a
//! later replication page. Never return its ID until the thread is visible.

use super::order::Entry;
use crate::{Db, Result, SqlResult};
use rusqlite::Row;
use std::collections::HashMap;

fn entry(row: &Row<'_>) -> rusqlite::Result<Entry> {
    Ok(Entry {
        id: row.get(0)?,
        position: row.get(1)?,
    })
}

impl Db {
    pub(super) fn sections(&self) -> Result<Vec<(Entry, String)>> {
        let sql = "SELECT s.id, coalesce(json_extract(o.body,'$'),0) AS position,
                          json_extract(s.body,'$')
                   FROM records AS s
                   LEFT JOIN records AS o ON o.kind='sectionOrder' AND o.id=s.id
                   WHERE s.kind='section' AND s.body!='null'
                   ORDER BY position, s.id";
        let mut stmt = self.conn.prepare_cached(sql).safe()?;
        stmt.query_map([], |r| Ok((entry(r)?, r.get(2)?)))
            .safe()?
            .collect::<rusqlite::Result<_>>()
            .safe()
    }

    pub(super) fn pins(&self) -> Result<Vec<Entry>> {
        // A simple pin from a filtered client has no explicit position.
        // The signed stamp gives every device the same fallback order.
        let sql = "SELECT p.id, coalesce(json_extract(o.body,'$'),p.stamp) AS position
                   FROM records AS p
                   JOIN records AS t ON t.kind='thread' AND t.id=p.id AND t.body!='null'
                   LEFT JOIN records AS o ON o.kind='pinOrder' AND o.id=p.id
                   LEFT JOIN records AS a ON a.kind='organization' AND a.id=p.id
                   WHERE p.kind='pin' AND json_extract(p.body,'$') IS 1
                     AND json_extract(a.body,'$') IS NOT 1
                   ORDER BY position, p.id";
        let mut stmt = self.conn.prepare_cached(sql).safe()?;
        stmt.query_map([], entry)
            .safe()?
            .collect::<rusqlite::Result<_>>()
            .safe()
    }

    pub(super) fn members(&self, section: Option<&str>) -> Result<HashMap<String, Vec<Entry>>> {
        let sql = "SELECT m.id, coalesce(json_extract(o.body,'$'),m.stamp) AS position,
                          json_extract(m.body,'$')
                   FROM records AS m
                   JOIN records AS t ON t.kind='thread' AND t.id=m.id AND t.body!='null'
                   LEFT JOIN records AS a ON a.kind='organization' AND a.id=m.id
                   LEFT JOIN records AS p ON p.kind='pin' AND p.id=m.id
                   LEFT JOIN records AS o ON o.kind='memberOrder' AND o.id=m.id
                   WHERE m.kind='sectionMember' AND m.body!='null'
                     AND (?1 IS NULL OR json_extract(m.body,'$')=?1)
                     AND json_extract(a.body,'$') IS NOT 1 AND json_extract(p.body,'$') IS NOT 1
                   ORDER BY position, m.id";
        let mut stmt = self.conn.prepare_cached(sql).safe()?;
        let mut rows = stmt.query([section]).safe()?;
        let mut groups = HashMap::<String, Vec<Entry>>::new();
        while let Some(row) = rows.next().safe()? {
            groups
                .entry(row.get(2).safe()?)
                .or_default()
                .push(entry(row).safe()?);
        }
        Ok(groups)
    }
}
