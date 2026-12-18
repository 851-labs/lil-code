//! Authenticate each request before resolving its handler. Local writes and
//! deduplication receipts commit together, then the server publishes effects.

mod registry;

use registry::{Handler, METHODS, Route, method_by_name};
use std::sync::{Arc, MutexGuard};

use crate::{
    App, Change,
    db::Db,
    error::{Error, Result},
    token, uid,
};
use lil_code_protocol::*;
use rusqlite::{OptionalExtension, params};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::Value;
use subtle::ConstantTimeEq;

pub const MAX_BODY: usize = 1024 * 1024;
const VERSION: u8 = 1;

/// Offline reference for the methods compiled into this server binary.
/// The entries in both arrays share the order returned by `api.list`.
#[derive(Serialize)]
pub struct ApiReference {
    pub version: u8,
    pub methods: Vec<Info>,
    pub descriptions: Vec<Description>,
}

/// Export the same types and examples used by the HTTP handlers, without
/// unlocking a profile, opening a listener or contacting a provider.
pub fn api_reference() -> ApiReference {
    ApiReference {
        version: VERSION,
        methods: catalog().methods,
        descriptions: METHODS.iter().map(Route::describe).collect(),
    }
}

fn catalog() -> Catalog {
    Catalog {
        methods: METHODS.iter().map(|method| method.info.clone()).collect(),
    }
}

pub struct Call<'a> {
    pub app: &'a Arc<App>,
    pub db: &'a Db,
    pub grant: &'a Grant,
    pub welcome: Option<crate::devices::Signed>,
    pub session: Option<crate::imports::Draft>,
    pub changed: Option<Change>,
    pub effect: Option<crate::threads::Effect>,
}

fn decode<I: DeserializeOwned>(value: Value) -> Result<I> {
    serde_json::from_value(value).map_err(|_| Error::invalid("Request does not match input schema"))
}

pub(crate) fn owner_grant() -> Grant {
    Grant {
        client_id: "owner".into(),
        scopes: vec!["admin".into()],
        project_id: None,
        account_id: None,
    }
}

pub fn authenticate(db: &Db, owner: &[u8; 32], hash: &[u8; 32]) -> Result<Grant> {
    if bool::from(owner.ct_eq(hash)) {
        return Ok(owner_grant());
    }
    db.local::<Grant>("client", &blake3::Hash::from_bytes(*hash).to_string())?
        .ok_or_else(Error::auth)
}

impl App {
    pub fn execute(self: &Arc<Self>, auth: [u8; 32], name: &str, params: Value) -> Result<Value> {
        let db = self.lock()?;
        let grant = authenticate(&db, &self.owner, &auth)?;
        self.dispatch(db, grant, name, params)
    }
    pub(crate) fn dispatch<'a>(
        self: &'a Arc<Self>,
        mut db: MutexGuard<'a, Db>,
        grant: Grant,
        name: &str,
        params: Value,
    ) -> Result<Value> {
        if self.shutdown.is_cancelled() {
            return Err(Error::conflict("stopping", "Server is stopping"));
        }
        // Keep service maintenance from stopping between short database
        // transactions in one accepted request, including remote I/O.
        let _dispatch = self
            .dispatches
            .try_read()
            .map_err(|_| crate::threads::busy())?;
        let method = method_by_name(name)?;
        if !grant.allows(&method.info.grant) {
            return Err(Error::forbidden());
        }
        // Check the owner and project before opening any file. Release the DB
        // for bounded disk I/O, then recheck trust and receipts under the lock.
        let session = if let Some(source) = crate::imports::select(&db, name, &params)? {
            drop(db);
            let draft = source.read()?;
            db = self.lock()?;
            if self.shutdown.is_cancelled() {
                return Err(Error::conflict("stopping", "Server is stopping"));
            }
            Some(draft)
        } else {
            None
        };
        if !method.info.mutation {
            let run = match &method.run {
                Handler::Local(run) => run,
                Handler::External(run) => {
                    drop(db);
                    return run(self, &grant, params, None);
                }
                Handler::Remote(parse) => return self.forward(db, parse(params)?, None),
            };
            let mut call = Call {
                db: &db,
                app: self,
                grant: &grant,
                changed: None,
                effect: None,
                welcome: None,
                session,
            };
            return run(&mut call, params);
        }
        let request = params
            .get("requestId")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty() && s.len() <= 128)
            .ok_or(Error::invalid("Provide requestId of 1 to 128 bytes"))?
            .to_owned();
        let hash = blake3::hash(&zeroize::Zeroizing::new(serde_json::to_vec(&(
            name, &params,
        ))?));
        let saved = db
            .conn
            .query_row(
                "SELECT fingerprint,result FROM receipts WHERE client=? AND request=?",
                params![grant.client_id, request],
                |r| Ok((r.get::<_, Vec<u8>>(0)?, r.get::<_, String>(1)?)),
            )
            .optional()?;
        if let Some((h, value)) = saved {
            if h != hash.as_bytes() {
                return Err(Error::conflict(
                    "request_conflict",
                    "This requestId already has different parameters",
                ));
            }
            if value == "null" && name == "pull.create" {
                return Err(crate::pulls::uncertain());
            }
            return Ok(serde_json::from_str(&value)?);
        }
        // A join or remote command drops the database lock to contact a peer.
        // These reservations belong only to this profile's local owner.
        if grant.client_id == "owner" {
            for kind in ["joining", "forwarded"] {
                let reserved: Option<[u8; 32]> = db.local(kind, &request)?;
                if reserved.is_some_and(|digest| digest != *hash.as_bytes()) {
                    return Err(Error::conflict(
                        "request_conflict",
                        "This requestId is reserved for another command",
                    ));
                }
            }
        }
        let run = match &method.run {
            Handler::Local(run) => run,
            Handler::External(run) => {
                drop(db);
                return run(self, &grant, params, Some(hash));
            }
            Handler::Remote(parse) => {
                return self.forward(db, parse(params)?, Some((&request, hash.as_bytes())));
            }
        };
        let _pairing;
        let welcome = if name == "device.join" {
            let input = decode::<Join>(params.clone())?;
            _pairing = self
                .pairing
                .try_lock()
                .map_err(|_| crate::threads::busy())?;
            crate::devices::can_join(&db)?;
            let id = db.id();
            db.remember("joining", &request, hash.as_bytes())?;
            drop(db);
            let signed =
                tokio::runtime::Handle::current().block_on(self.redeem(&id, input.code))?;
            db = self.lock()?;
            Some(signed)
        } else {
            if name == "device.invite" {
                _pairing = self
                    .pairing
                    .try_lock()
                    .map_err(|_| crate::threads::busy())?;
            }
            None
        };
        let tx = db.conn.unchecked_transaction()?;
        let mut call = Call {
            db: &db,
            app: self,
            grant: &grant,
            changed: None,
            effect: None,
            welcome,
            session,
        };
        let out = run(&mut call, params)?;
        if name == "device.join" {
            tx.execute(
                "DELETE FROM private WHERE kind='joining' AND id=?",
                [&request],
            )?;
        }
        tx.execute(
            "INSERT INTO receipts VALUES(?,?,?,?)",
            params![
                grant.client_id,
                request,
                hash.as_bytes(),
                serde_json::to_string(&out)?
            ],
        )?;
        tx.commit()?;
        if let Some(effect) = call.effect {
            effect.run(self)
        }
        if let Some(change) = call.changed {
            self.notify(change)
        }
        Ok(out)
    }
}

impl Call<'_> {
    fn current(&self, _: Empty) -> Result<Grant> {
        Ok(self.grant.clone())
    }
    fn hello(&self, _: Empty) -> Result<Hello> {
        let mut capabilities = vec![
            "sse".into(),
            "newWorktree".into(),
            "approvals".into(),
            "terminals".into(),
            "promptQueue".into(),
            "turnSteer".into(),
            "attachments".into(),
            "interactions".into(),
            "localTasks".into(),
        ];
        if self.app.net.is_some() {
            capabilities.push("directSync".into());
            capabilities.push("remoteCommands".into())
        }
        Ok(Hello {
            version: VERSION,
            device_id: self.db.id(),
            max_request_bytes: MAX_BODY,
            capabilities,
        })
    }
    fn catalog(&self, _: Empty) -> Result<Catalog> {
        Ok(catalog())
    }
    fn describe(&self, p: Describe) -> Result<Description> {
        Ok(method_by_name(&p.method)?.describe())
    }
    fn issue(&mut self, p: Issue) -> Result<Issued> {
        if p.scopes.is_empty() {
            return Err(Error::invalid("Choose at least one client permission"));
        }
        if p.scopes.iter().any(|scope| {
            matches!(
                scope,
                Scope::FileRead
                    | Scope::FileWrite
                    | Scope::Git
                    | Scope::Terminal
                    | Scope::Mcp
                    | Scope::Extension
            )
        }) {
            let project = p
                .project_id
                .as_deref()
                .ok_or_else(|| Error::invalid("Checkout access requires projectId"))?;
            crate::checkout::resolve(self, project, None, false)?;
        }
        if p.scopes.contains(&Scope::Terminal) != p.allow_host_shell {
            return Err(Error::invalid(
                "Choose allowHostShell only when granting full host-user shell access",
            ));
        }
        if let Some(id) = &p.project_id {
            self.db.get::<Project>("project", id)?;
        }
        if let Some(id) = &p.account_id {
            if p.project_id.is_none() || !p.scopes.contains(&Scope::Run) {
                return Err(Error::invalid(
                    "Provider execution requires a project and run scope",
                ));
            }
            crate::accounts::agent(self.db, id)?;
        }
        let token = token();
        let client_id = uid();
        let hash = blake3::hash(token.as_bytes()).to_string();
        self.db.remember(
            "client",
            &hash,
            &Grant {
                client_id: client_id.clone(),
                scopes: p
                    .scopes
                    .into_iter()
                    .map(|s| s.as_str().to_owned())
                    .collect(),
                project_id: p.project_id,
                account_id: p.account_id,
            },
        )?;
        self.db.remember("clientId", &client_id, &hash)?;
        Ok(Issued { token, client_id })
    }
    fn revoke(&mut self, p: Revoke) -> Result<Ack> {
        let hash = self
            .db
            .local::<String>("clientId", &p.client_id)?
            .ok_or_else(Error::missing)?;
        self.db
            .conn
            .execute("DELETE FROM private WHERE kind='client' AND id=?", [hash])?;
        self.terminal_effect(crate::terminal::Effect::Revoke(p.client_id));
        self.changed = Some(Change::Access);
        Ok(Ack { ok: true })
    }
    fn register(&mut self, p: Register) -> Result<ProjectId> {
        let path = self.folder(&p.path)?;
        let name = p.name.unwrap_or_else(|| {
            std::path::Path::new(&path)
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned()
        });
        if name.trim().is_empty() || name.len() > 200 {
            return Err(Error::invalid("Choose a short nonempty project name"));
        }
        for project in self.db.list::<Project>("project")? {
            if self
                .db
                .local::<Binding>("binding", &project.project_id)?
                .is_some_and(|b| b.path == path)
            {
                return Err(Error::conflict(
                    "already_registered",
                    "Use project.bind to update a registered folder",
                ));
            }
        }
        let project_id = uid();
        self.db.put(
            "project",
            &project_id,
            &Project {
                project_id: project_id.clone(),
                name,
            },
        )?;
        self.set_binding(project_id, path, p.trusted)
    }
    fn bind(&mut self, p: Bind) -> Result<ProjectId> {
        self.db.get::<Project>("project", &p.project_id)?;
        crate::threads::ensure_idle(self.db, &p.project_id)?;
        self.set_binding(p.project_id, self.folder(&p.path)?, p.trusted)
    }
    fn folder(&self, path: &str) -> Result<String> {
        let p = std::path::Path::new(path);
        if !p.is_absolute() {
            return Err(Error::invalid("An absolute directory path is required"));
        }
        let p = p
            .canonicalize()
            .map_err(|_| Error::invalid("Cannot open that directory"))?;
        if !p.is_dir() || crate::sandbox::overlaps(&p, &self.db.profile).unwrap_or(true) {
            return Err(Error::invalid(
                "Choose a directory outside the server profile",
            ));
        }
        p.into_os_string()
            .into_string()
            .map_err(|_| Error::invalid("Expected UTF-8 path"))
    }
    fn set_binding(
        &mut self,
        project_id: String,
        path: String,
        trusted: bool,
    ) -> Result<ProjectId> {
        let identity = crate::threads::identity(std::path::Path::new(&path))?;
        let previous = self.db.local::<Binding>("binding", &project_id)?;
        if previous.is_some_and(|b| b.trusted != trusted || b.path != path)
            || self
                .db
                .local::<(u64, u64)>("bindingIdentity", &project_id)?
                != Some(identity)
        {
            self.terminal_effect(crate::terminal::Effect::Rebind(project_id.clone()));
            // Checkout permissions apply to a specific trusted binding.
            // Reissuing a mixed grant is explicit even if a path is reused.
            self.db.conn.execute(
                "DELETE FROM private WHERE kind='client' AND json_extract(body,'$.projectId')=?1
                 AND EXISTS (SELECT 1 FROM json_each(body,'$.scopes')
                             WHERE value NOT IN ('read','run','approve'))",
                [&project_id],
            )?;
        }
        self.db
            .remember("bindingIdentity", &project_id, &identity)?;
        self.db
            .remember("binding", &project_id, &Binding { path, trusted })?;
        self.changed = Some(Change::Project(project_id.clone()));
        Ok(ProjectId { project_id })
    }
    fn projects(&self, _: Empty) -> Result<Projects> {
        let mut projects = vec![];
        for p in self.db.list::<Project>("project")? {
            if !self.grant.permits(&p.project_id) {
                continue;
            }
            let b = self.db.local::<Binding>("binding", &p.project_id)?;
            projects.push(ProjectView {
                project_id: p.project_id,
                name: p.name,
                trusted: b.as_ref().is_some_and(|v| v.trusted),
                path: b.map(|v| v.path),
            });
        }
        Ok(Projects { projects })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::collections::BTreeSet;

    #[test]
    fn every_discovered_method_has_valid_schemas_and_a_typed_example() {
        let mut names = BTreeSet::new();
        for m in METHODS.iter() {
            assert!(names.insert(&m.info.name));
            let (input, result) = (m.schemas)();
            assert_eq!(input["type"], "object", "{}", m.info.name);
            assert_eq!(result["type"], "object", "{}", m.info.name);
            assert!((m.accepts)(m.example.clone()), "{}", m.info.name);
            assert_eq!(m.info.mutation, m.example.get("requestId").is_some());
            assert_eq!(
                m.info.mutation,
                input["required"]
                    .as_array()
                    .is_some_and(|fields| fields.iter().any(|field| field == "requestId"))
            );
        }
    }

    #[test]
    fn public_samples_match_serde_and_the_runtime_registry() {
        let discovery: Value =
            serde_json::from_str(include_str!("../../../fixtures/discovery.json")).unwrap();
        let thread: Value =
            serde_json::from_str(include_str!("../../../fixtures/thread.json")).unwrap();
        for request in discovery["requests"].as_array().unwrap() {
            let method = method_by_name(request["method"].as_str().unwrap()).unwrap();
            assert!((method.accepts)(request["params"].clone()));
        }
        for name in [
            "thread.start",
            "approval.respond",
            "turn.start",
            "turn.cancel",
        ] {
            let m = method_by_name(name).unwrap();
            assert!((m.accepts)(thread[name].clone()));
            assert_eq!(thread[name], m.example);
        }
        fn check<T: DeserializeOwned + Serialize>(value: &Value) {
            let typed: T = serde_json::from_value(value.clone()).unwrap();
            assert_eq!(&serde_json::to_value(typed).unwrap(), value);
        }
        check::<Failure>(&discovery["unauthorized"]);
        check::<Projects>(&discovery["project.list"]);
        check::<Receipt>(&thread["receipt"]);
        check::<Snapshot>(&thread["thread.read"]);
        check::<Patch>(&thread["changes.diff"]);
        check::<Refresh>(&json!({}));
        check::<Refresh>(&json!({"projectId":"p1"}));
    }
}
