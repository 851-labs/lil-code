//! Directory identities are pairs of unsigned 64-bit numbers. Keep each
//! pair together as JSON since SQLite integers cannot hold every inode.

use crate::{Db, Error, Result, SqlResult, json_column};
use miso_protocol::{Binding, Grant, Project, ProjectView};
use rusqlite::{OptionalExtension, params};
use serde::{Serialize, de::DeserializeOwned};
use std::path::{Path, PathBuf};
use zeroize::Zeroizing;

type Identity = (u64, u64);

/// Device-local authority retained across turns, including access downgrades.
#[derive(Default)]
pub struct ThreadBinding {
    /// Reserved or established checkout.
    pub path: Option<PathBuf>,
    /// A reserved worktree has no directory identity until Git creates it.
    pub identity: Option<Identity>,
    /// Original project directory, retained after worktree removal.
    pub source: Option<Identity>,
}

fn path_text(path: &Path) -> Result<&str> {
    path.to_str().ok_or_else(Error::internal)
}

impl Db {
    /// List visible projects in signed version order with this device's paths.
    pub fn project_views(&self, grant: &Grant) -> Result<Vec<ProjectView>> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT p.body,b.path,coalesce(b.trusted,0)
                 FROM project p LEFT JOIN binding b ON b.project_id=p.id
                 WHERE ? OR p.id=? ORDER BY p.stamp DESC,p.writer DESC,p.id",
            )
            .safe()?;
        let mut rows = stmt
            .query(params![grant.unrestricted(), grant.project_id])
            .safe()?;
        let mut projects = Vec::new();
        while let Some(row) = rows.next().safe()? {
            let p: Project = json_column(row, 0).safe()?;
            if !grant.permits(&p.project_id) {
                return Err(Error::forbidden());
            }
            projects.push(ProjectView {
                project_id: p.project_id,
                name: p.name,
                path: row.get(1).safe()?,
                trusted: row.get(2).safe()?,
            });
        }
        Ok(projects)
    }

    /// Only a live project can block registration of the same folder.
    pub fn registered_path(&self, path: &str) -> Result<bool> {
        self.conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM binding b
                 JOIN project p ON p.id=b.project_id WHERE b.path=?)",
                [path],
                |r| r.get(0),
            )
            .safe()
    }

    /// Load the local path, trust decision and original directory together.
    pub fn binding(&self, project: &str) -> Result<Option<(Binding, Identity)>> {
        self.conn
            .query_row(
                "SELECT path,trusted,identity FROM binding WHERE project_id=?",
                [project],
                |r| {
                    Ok((
                        Binding {
                            path: r.get(0)?,
                            trusted: r.get(1)?,
                        },
                        json_column(r, 2)?,
                    ))
                },
            )
            .optional()
            .safe()
    }

    /// Store the binding in the same transaction as any grant revocations.
    pub fn save_binding(&self, project: &str, binding: &Binding, identity: Identity) -> Result<()> {
        self.conn
            .execute(
                "INSERT OR REPLACE INTO binding(project_id,path,trusted,identity) VALUES(?,?,?,?)",
                params![
                    project,
                    binding.path,
                    binding.trusted,
                    serde_json::to_string(&identity)?
                ],
            )
            .safe()?;
        self.changed(|writes| {
            writes.projects.insert(project.into());
        });
        Ok(())
    }

    /// Load all directory checks for one conversation in a single read.
    pub fn thread_binding(&self, thread: &str) -> Result<ThreadBinding> {
        Ok(self
            .conn
            .query_row(
                "SELECT path,identity,source FROM thread_binding WHERE thread_id=?",
                [thread],
                |r| {
                    Ok(ThreadBinding {
                        path: r.get::<_, Option<String>>(0)?.map(PathBuf::from),
                        identity: json_column(r, 1)?,
                        source: json_column(r, 2)?,
                    })
                },
            )
            .optional()
            .safe()?
            .unwrap_or_default())
    }

    /// Read just the path, including a reservation before worktree creation.
    pub fn checkout_path(&self, thread: &str) -> Result<Option<PathBuf>> {
        self.conn
            .query_row(
                "SELECT path FROM thread_binding WHERE thread_id=? AND path IS NOT NULL",
                [thread],
                |r| r.get::<_, String>(0).map(PathBuf::from),
            )
            .optional()
            .safe()
    }

    /// Resolve the recorded directory identity for a file or terminal operation.
    pub fn directory_identity(
        &self,
        project: &str,
        thread: Option<&str>,
    ) -> Result<Option<Identity>> {
        let (sql, id) = match thread {
            Some(id) => (
                "SELECT identity FROM thread_binding WHERE thread_id=? AND identity IS NOT NULL",
                id,
            ),
            None => ("SELECT identity FROM binding WHERE project_id=?", project),
        };
        self.conn
            .query_row(sql, [id], |r| json_column(r, 0))
            .optional()
            .safe()
    }

    /// Bind a checkout or reserve a new worktree without changing billing.
    pub fn save_checkout(
        &self,
        thread: &str,
        path: &Path,
        source: Identity,
        identity: Option<Identity>,
    ) -> Result<()> {
        let source = serde_json::to_string(&source)?;
        let identity = identity.map(|id| serde_json::to_string(&id)).transpose()?;
        self.conn
            .execute(
                "INSERT INTO thread_binding(thread_id,path,source,identity) VALUES(?,?,?,?)
                 ON CONFLICT(thread_id) DO UPDATE SET path=excluded.path,
                    source=excluded.source, identity=excluded.identity",
                params![thread, path_text(path)?, source, identity],
            )
            .safe()?;
        self.changed(|writes| {
            writes.threads.insert(thread.into());
        });
        Ok(())
    }

    /// Complete the reservation only while the exact path is still bound.
    pub fn confirm_checkout(&self, thread: &str, path: &Path, identity: Identity) -> Result<bool> {
        Ok(self
            .conn
            .execute(
                "UPDATE thread_binding SET identity=? WHERE thread_id=? AND path=?",
                params![serde_json::to_string(&identity)?, thread, path_text(path)?],
            )
            .safe()?
            == 1)
    }

    /// Restore a detached alias only after a known refusal by Git.
    pub fn restore_checkout(&self, thread: &str, path: &Path, identity: Identity) -> Result<()> {
        let changed = self
            .conn
            .execute(
                "UPDATE thread_binding SET path=?,identity=? WHERE thread_id=? AND path IS NULL",
                params![path_text(path)?, serde_json::to_string(&identity)?, thread],
            )
            .safe()?;
        if changed == 0 {
            return Err(Error::internal());
        }
        self.changed(|writes| {
            writes.threads.insert(thread.into());
        });
        Ok(())
    }

    /// Forks and subagents inherit the checkout and choice of sign-in method.
    /// Never copy a provider session, private home, pending prompt or decision.
    pub fn inherit_checkout(&self, source: &str, child: &str) -> Result<()> {
        self.conn
            .execute(
                "INSERT INTO thread_binding(thread_id,path,identity,source,native)
                 SELECT ?,path,identity,source,native FROM thread_binding WHERE thread_id=?",
                [child, source],
            )
            .safe()?;
        Ok(())
    }

    /// Return all thread IDs bound to the exact checkout path.
    pub fn checkout_users(&self, folder: &Path) -> Result<Vec<String>> {
        let mut stmt = self
            .conn
            .prepare("SELECT thread_id FROM thread_binding WHERE path=? ORDER BY thread_id")
            .safe()?;
        stmt.query_map([path_text(folder)?], |r| r.get(0))
            .safe()?
            .collect::<rusqlite::Result<_>>()
            .safe()
    }

    /// Remove only the path and its trusted directory identity.
    pub fn forget_checkout(&self, thread: &str) -> Result<()> {
        self.conn
            .execute(
                "UPDATE thread_binding SET path=NULL, identity=NULL WHERE thread_id=?",
                [thread],
            )
            .safe()?;
        self.changed(|writes| {
            writes.threads.insert(thread.into());
        });
        Ok(())
    }

    /// Read an owner-local restore snapshot. The projects crate owns its format.
    pub fn checkpoint<T: DeserializeOwned>(&self, turn: &str) -> Result<Option<T>> {
        self.conn
            .query_row("SELECT body FROM checkpoint WHERE turn_id=?", [turn], |r| {
                json_column(r, 0)
            })
            .optional()
            .safe()
    }

    /// Keep the latest local undo snapshots without pruning signed reviews.
    pub fn save_checkpoint<T: Serialize>(&self, turn: &str, snapshot: &T, keep: u32) -> Result<()> {
        let body = Zeroizing::new(serde_json::to_string(snapshot)?);
        self.conn
            .execute(
                "INSERT OR REPLACE INTO checkpoint(turn_id,body) VALUES(?,?)",
                [turn, body.as_str()],
            )
            .safe()?;
        self.conn
            .execute(
                "DELETE FROM checkpoint WHERE turn_id IN (
                    SELECT c.turn_id FROM checkpoint c LEFT JOIN patch p ON p.id=c.turn_id
                    ORDER BY p.seq DESC LIMIT -1 OFFSET ?
                 )",
                [keep],
            )
            .safe()?;
        Ok(())
    }
}
