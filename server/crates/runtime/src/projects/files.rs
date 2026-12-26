//! Authorize file access before interpreting any path from the client.
use super::checkout::{Access, trusted};
use crate::{
    App, Change, Error, Result,
    db::{Db, ReceiptKey},
};
use miso_projects::Error as ProjectError;
use miso_protocol::{
    FileList, FileMatches, FileSaved, FileState, FileText, Grant, ListFiles, ReadFile, SearchFiles,
    WatchFile, WriteFile,
};
use std::sync::{Arc, MutexGuard};

impl Access<'_> {
    pub(crate) fn list_files(&self, p: ListFiles) -> Result<FileList> {
        let root = trusted(self, &p.project_id, p.thread_id.as_deref(), false)?;
        Ok(root.list_files(p.path, p.limit)?)
    }

    pub(crate) fn read_file(&self, p: ReadFile) -> Result<FileText> {
        let root = trusted(self, &p.project_id, p.thread_id.as_deref(), false)?;
        Ok(root.read_file(&p.path)?)
    }

    pub(crate) fn watch_file(&self, p: WatchFile) -> Result<FileState> {
        let root = trusted(self, &p.project_id, p.thread_id.as_deref(), false)?;
        Ok(root.watch_file(p.path, p.version)?)
    }

    pub(crate) fn search_files(&self, p: SearchFiles) -> Result<FileMatches> {
        let root = trusted(self, &p.project_id, p.thread_id.as_deref(), false)?;
        Ok(root.search_files(p.path, &p.query, p.limit)?)
    }
}

/// A filesystem exchange cannot participate in a SQLite transaction. The
/// reservation survives a crash between the rename and the confirmation.
pub(crate) fn write_file(
    app: &Arc<App>,
    db: MutexGuard<'_, Db>,
    grant: &Grant,
    p: WriteFile,
    key: &ReceiptKey<'_>,
) -> Result<FileSaved> {
    let access = Access {
        db: &db,
        grant,
        terminals: &app.terminals,
    };
    let checkout = trusted(&access, &p.project_id, p.thread_id.as_deref(), true)?;
    key.insert(&db, &serde_json::Value::Null)?;
    let result = match checkout.write_file(&p.path, &p.version, &p.text) {
        Ok(saved) => key
            .complete(&db, &saved)
            .map(|()| saved)
            .map_err(|_| uncertain()),
        Err(err @ (ProjectError::FileRecovery | ProjectError::FileUncertain)) => Err(err.into()),
        // Validation failed or the original file was safely put back.
        Err(err) => {
            key.release_pending(&db).map_err(|_| uncertain())?;
            return Err(err.into());
        }
    };
    app.notify(Change::Project(p.project_id));
    result
}

pub(crate) fn uncertain() -> Error {
    ProjectError::FileUncertain.into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Providers, open};
    use miso_store::kinds;
    use miso_store::testing::Faults;
    use serde_json::json;
    use std::fs;
    use tempfile::tempdir;

    #[tokio::test]
    async fn conversations_without_project_access_never_reserve_a_checkout() {
        let tmp = tempdir().unwrap();
        let root = tmp.path().join("project");
        fs::create_dir(&root).unwrap();
        fs::write(root.join("note.txt"), "original").unwrap();
        let (_runtime, _, control) = open(
            &tmp.path().join("profile"),
            "isolated file test",
            Providers::default(),
            None,
            false,
        )
        .await
        .unwrap();
        let app = control.app();
        let call = |method, params| app.execute(app.owner, method, params).unwrap();
        let project = call(
            "project.register",
            json!({"requestId":"add","path":root,"trusted":true}),
        )["projectId"]
            .clone();
        let chat = call(
            "thread.start",
            json!({"requestId":"chat","agent":"fake","prompt":"wait"}),
        );
        let grouped = call(
            "thread.start",
            json!({"requestId":"grouped","projectId":project,"agent":"fake","prompt":"wait"}),
        );
        for turn in [&chat, &grouped] {
            let thread = &turn["threadId"];
            let snapshot = call("thread.read", json!({"threadId":thread}));
            assert_eq!(snapshot["thread"]["access"], "none");
            assert_eq!(snapshot["thread"]["status"], "running");
            assert!(snapshot["thread"]["path"].is_null());
            assert!(
                app.lock()
                    .unwrap()
                    .read_local(kinds::CHECKOUT, thread.as_str().unwrap())
                    .unwrap()
                    .is_none()
            );
            let read = json!({"projectId":project,"threadId":thread,"path":"note.txt"});
            assert!(app.execute(app.owner, "file.read", read).is_err());
        }

        let file = call("file.read", json!({"projectId":project,"path":"note.txt"}));
        call(
            "file.write",
            json!({
                "requestId":"save","projectId":project,"path":"note.txt",
                "version":file["version"],"text":"saved"
            }),
        );
        assert_eq!(fs::read_to_string(root.join("note.txt")).unwrap(), "saved");
        control.shutdown().await;
    }

    #[tokio::test]
    async fn a_save_requires_a_durable_request_before_replacing_the_file() {
        let tmp = tempdir().unwrap();
        let root = tmp.path().join("checkout");
        fs::create_dir(&root).unwrap();
        let file = root.join("example.c");
        fs::write(&file, "original").unwrap();
        let profile = tmp.path().join("profile");
        let pass = "disposable save test";
        let (runtime, _, control) = open(&profile, pass, Providers::default(), None, false)
            .await
            .unwrap();
        let app = control.app();
        let call = |method, params| app.execute(app.owner, method, params);
        let project = call(
            "project.register",
            json!({"requestId":"register","path":root,"trusted":true}),
        )
        .unwrap()["projectId"]
            .clone();
        let input = json!({"projectId":project,"path":"example.c"});
        let save = |request: &str, version: &serde_json::Value, text: &str| {
            json!({"requestId":request,"projectId":project,"path":"example.c",
                   "version":version,"text":text})
        };
        let original = call("file.read", input.clone()).unwrap();
        let first = save("before", &original["version"], "first save");
        let mut events = app.bus.subscribe();
        app.lock().unwrap().fail_receipt_writes(true).unwrap();
        assert_eq!(
            call("file.write", first.clone()).unwrap_err().code,
            "internal"
        );
        assert_eq!(call("file.read", input).unwrap(), original);
        assert!(events.try_recv().is_err());
        app.lock().unwrap().fail_receipt_writes(false).unwrap();
        let saved = call("file.write", first.clone()).unwrap();
        assert!(matches!(events.try_recv(), Ok(Change::Project(id)) if id == project));

        let second = save("after", &saved["version"], "second save");
        app.lock().unwrap().fail_receipt_completion().unwrap();
        assert_eq!(
            call("file.write", second.clone()).unwrap_err().code,
            "file_uncertain"
        );
        assert_eq!(fs::read_to_string(&file).unwrap(), "second save");
        assert!(matches!(events.try_recv(), Ok(Change::Project(id)) if id == project));
        control.shutdown().await;
        drop((runtime, app));

        fs::write(&file, "other editor").unwrap();
        let (_runtime, _, control) = open(&profile, pass, Providers::default(), None, false)
            .await
            .unwrap();
        let app = control.app();
        assert_eq!(app.execute(app.owner, "file.write", first).unwrap(), saved);
        assert_eq!(
            app.execute(app.owner, "file.write", second)
                .unwrap_err()
                .code,
            "file_uncertain"
        );
        assert_eq!(fs::read_to_string(&file).unwrap(), "other editor");
        control.shutdown().await;
    }
}
