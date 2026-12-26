//! Resolve one project tool against the live owner. Provider processes
//! never get a checkout path, the owner bearer, or a handle to this executor.
mod command;
mod lines;

use super::Sink;
use crate::{db::Db, projects::checkout};
use anyhow::{Result, ensure};
use icu_properties::{CodePointMapData, props::GeneralCategory};
use miso_agents::{Interrupted, ProjectResult, ProjectTool};
use miso_projects::{Checkout, Error as FileError};
use miso_protocol::{FileSaved, Status, ToolState};
use serde::Serialize;
use serde_json::json;
use tokio::task::spawn_blocking;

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
        outcome: ToolState::Failed,
        text: message.into(),
        exit_code: None,
        lines: None,
        summary: message.into(),
    }
}

fn declined() -> ProjectResult {
    ProjectResult {
        outcome: ToolState::Declined,
        text: "Declined or expired. Do not retry this operation.".into(),
        exit_code: None,
        lines: None,
        summary: "Operation declined or expired".into(),
    }
}

fn result<T: Serialize>(value: miso_projects::Result<T>, summary: String) -> ProjectResult {
    match value {
        Ok(value) => match serde_json::to_string(&value) {
            Ok(text) if text.len() <= MAX_REPLY => ProjectResult {
                outcome: ToolState::Completed,
                text,
                exit_code: None,
                lines: None,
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

    fn authorized_checkout(&self, db: &Db) -> crate::Result<Checkout> {
        let thread = self.authorize_turn(db)?;
        if thread.status != Status::Running || !self.provider.project(thread.access) {
            return Err(crate::Error::forbidden());
        }
        let project = thread
            .project_id
            .as_deref()
            .ok_or_else(crate::Error::forbidden)?;
        let (root, _) = checkout::root(db, project)?;
        let path = checkout::current(db, &thread, &root)?;
        if path != self.folder {
            return Err(checkout::absent());
        }
        checkout::bound(db, path, project, Some(&thread.thread_id))
    }

    pub(super) fn checkout(&self) -> Result<Checkout> {
        let db = self.app.lock().map_err(|_| Interrupted)?;
        self.authorized_checkout(&db)
            .map_err(|_| Interrupted.into())
    }

    pub(super) async fn project_tool(self, tool: ProjectTool) -> Result<ProjectResult> {
        if !self.provider.project(self.thread.access)
            || !tool.allowed(self.thread.access)
            || tool.contains_credential(&self.provider)
        {
            return Err(Interrupted.into());
        }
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
        if self.provider.contains_credential(&reply.text)
            || self.provider.contains_credential(&reply.summary)
            || (!self.provider.native()
                && reply.text.contains('\\')
                && serde_json::from_str(&reply.text)
                    .is_ok_and(|value| self.provider.contains_credential_in(&value)))
        {
            return Err(Interrupted.into());
        }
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
                    let mut reply = result(Ok(saved), format!("Unchanged {path}"));
                    reply.lines = Some((0, 0));
                    return Ok(reply);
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
            let counts = lines::changes(old.as_deref().unwrap_or_default(), &text);
            let db = sink.app.lock().map_err(|_| Interrupted)?;
            let root = sink.authorized_checkout(&db).map_err(|_| Interrupted)?;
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
            let mut reply = result(saved, format!("Saved {path}"));
            if reply.outcome == ToolState::Completed {
                reply.lines = Some(counts);
            }
            Ok(reply)
        })
        .await?
    }
}
