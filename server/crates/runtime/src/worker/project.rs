//! Resolve one subscription tool against the live owner. Provider processes
//! never get a checkout path, the owner bearer, or a handle to this executor.
mod command;

use super::Sink;
use crate::{Change, accounts, db::Db, devices, projects::checkout};
use anyhow::{Result, ensure};
use icu_properties::{CodePointMapData, props::GeneralCategory};
use lil_code_agents::{Interrupted, ProjectResult, ProjectTool};
use lil_code_projects::{Checkout, Error as FileError};
use lil_code_protocol::{Access, FileSaved, Status, SubscriptionMode, Thread, ToolOutcome};
use serde::Serialize;
use serde_json::json;
use tokio::{sync::broadcast::error::RecvError, task::spawn_blocking};

const MAX_REPLY: usize = 256 * 1024;
const MAX_PREVIEW: usize = 128 * 1024;

// The reviewer must be able to display the exact path and shell input as
// a single line. Reject control and formatting characters, including
// invisible direction changes. The contents of an edited file are a diff.
fn reviewable(value: &str) -> bool {
    let categories = CodePointMapData::<GeneralCategory>::new();
    !value.chars().any(|c| {
        matches!(
            categories.get(c),
            GeneralCategory::Control
                | GeneralCategory::Format
                | GeneralCategory::LineSeparator
                | GeneralCategory::ParagraphSeparator
        )
    })
}

fn failure(message: &str) -> ProjectResult {
    ProjectResult {
        outcome: ToolOutcome::Failed,
        text: message.into(),
        summary: message.into(),
    }
}

fn declined() -> ProjectResult {
    ProjectResult {
        outcome: ToolOutcome::Declined,
        text: "Declined or expired. Do not retry this operation.".into(),
        summary: "Operation declined or expired".into(),
    }
}

fn result<T: Serialize>(value: lil_code_projects::Result<T>, summary: String) -> ProjectResult {
    match value {
        Ok(value) => match serde_json::to_string(&value) {
            Ok(text) if text.len() <= MAX_REPLY => ProjectResult {
                outcome: ToolOutcome::Completed,
                text,
                summary,
            },
            _ => failure("The result is too large. Narrow the request."),
        },
        Err(error) => failure(&error.to_string()),
    }
}

impl Sink {
    fn can_preview(&self, value: &str) -> bool {
        self.folder.to_str().is_some_and(reviewable) && reviewable(value)
    }

    // A worker can wait minutes for a decision or be inside a test when a
    // device is revoked. The next file operation must not be the first time
    // we notice. Subscribe before checking and re-read after missed events.
    pub(super) async fn project_access_lost(&self) {
        let mut changes = self.app.bus.subscribe();
        while self
            .app
            .lock()
            .is_ok_and(|db| self.project_identity(&db).is_ok())
        {
            loop {
                match changes.recv().await {
                    Ok(Change::Project(_)) => continue,
                    Ok(Change::Access | Change::Refresh) | Err(RecvError::Lagged(_)) => break,
                    Err(RecvError::Closed) => return,
                }
            }
        }
    }

    fn project_identity(&self, db: &Db) -> crate::Result<Thread> {
        let (thread, turn) = self.current(db)?;
        let id = &thread.thread_id;
        if !matches!(thread.status, Status::Running | Status::Waiting)
            || turn.status != thread.status
            || thread.access != Access::Edit
            || thread.project_id != self.thread.project_id
            || thread.agent != self.thread.agent
            || thread.account_id != self.thread.account_id
            || db.local::<bool>("nativeSession", id)? != Some(true)
            || db.local::<SubscriptionMode>("subscriptionMode", id)?
                != Some(SubscriptionMode::Project)
        {
            return Err(crate::Error::forbidden());
        }
        if let Some(peer) = &self.peer {
            devices::route(db, peer)?;
        }
        let account = thread
            .account_id
            .as_deref()
            .ok_or_else(crate::Error::forbidden)?;
        accounts::validate_native(db, account, &thread.agent)?;
        Ok(thread)
    }

    fn authorized(&self, db: &Db) -> crate::Result<Checkout> {
        let thread = self.project_identity(db)?;
        if thread.status != Status::Running {
            return Err(crate::Error::forbidden());
        }
        let (root, _) = checkout::root(db, &thread.project_id)?;
        let path = checkout::current(db, &thread, &root)?;
        if path != self.folder {
            return Err(checkout::absent());
        }
        checkout::bound(db, path, &thread.project_id, Some(&thread.thread_id))
    }

    fn checkout(&self) -> Result<Checkout> {
        let db = self.app.lock().map_err(|_| Interrupted)?;
        self.authorized(&db).map_err(|_| Interrupted.into())
    }

    pub(super) async fn project_tool(self, tool: ProjectTool) -> Result<ProjectResult> {
        let sink = self.clone();
        let root = spawn_blocking(move || sink.checkout()).await??;
        let reply = match tool {
            ProjectTool::RunCommand { command } => self.run_command(root, command).await?,
            ProjectTool::WriteFile {
                path,
                version,
                text,
            } => self.edit(root, path, Some(version), text).await?,
            ProjectTool::CreateFile { path, text } => self.edit(root, path, None, text).await?,
            ProjectTool::ListFiles { path } => {
                spawn_blocking(move || {
                    let path = (!path.is_empty()).then_some(path);
                    result(root.list_files(path, None), "Listed project files".into())
                })
                .await?
            }
            ProjectTool::SearchFiles { query } => {
                spawn_blocking(move || {
                    result(
                        root.search_files(None, &query, None),
                        "Searched project files".into(),
                    )
                })
                .await?
            }
            ProjectTool::ReadFile { path } => {
                spawn_blocking(move || result(root.read_file(&path), format!("Read {path}")))
                    .await?
            }
        };
        // Do not return data to the CLI after trust or membership changes.
        self.checkout()?;
        Ok(reply)
    }

    async fn edit(
        &self,
        root: Checkout,
        path: String,
        version: Option<String>,
        text: String,
    ) -> Result<ProjectResult> {
        if !self.can_preview(&path) {
            return Ok(failure("Cannot display this file path for review."));
        }
        if text.len() > MAX_PREVIEW || text.contains('\0') {
            return Ok(failure("Propose a smaller UTF-8 text file."));
        }
        let name = path.clone();
        let before = spawn_blocking(move || root.read_file(&name)).await?;
        let old = match (before, &version) {
            (Ok(file), Some(v)) if &file.version == v => {
                if file.text == text {
                    let saved = FileSaved {
                        path: file.path,
                        version: file.version,
                    };
                    return Ok(result(Ok(saved), format!("Unchanged {path}")));
                }
                Some(file.text)
            }
            (Err(FileError::Missing), None) => None,
            (Err(e), _) => return Ok(failure(&e.to_string())),
            _ => {
                return Ok(failure(
                    "The file has changed. Read it again before editing.",
                ));
            }
        };
        let action = json!({
            "kind":"fileChange", "cwd":self.folder,
            "changes":[{"type":"diff","path":path,"oldText":old,"newText":text}]
        });
        if serde_json::to_vec(&action)?.len() > MAX_PREVIEW {
            return Ok(failure(
                "The complete change exceeds the approval preview limit.",
            ));
        }
        if !self.clone().approve(action).await? {
            return Ok(declined());
        }

        let sink = self.clone();
        // Serialize the final identity check and bounded atomic save with
        // cancellation, disconnect and revocation. Never hold a lock at await.
        spawn_blocking(move || {
            let db = sink.app.lock().map_err(|_| Interrupted)?;
            let root = sink.authorized(&db).map_err(|_| Interrupted)?;
            let saved = match version {
                Some(version) => root.write_file(&path, &version, &text),
                None => root.create_file(&path, &text),
            };
            ensure!(
                !matches!(
                    saved,
                    Err(FileError::FileRecovery | FileError::FileUncertain)
                ),
                "Inspect the checkout before attempting another save"
            );
            Ok(result(saved, format!("Saved {path}")))
        })
        .await?
    }
}
