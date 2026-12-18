//! Project-scoped, read-only MCP tools. The owner reviews a discovery
//! response and registers only the exact tools that may be called later.
//! Both the executable and each tool description are checked on every use.
//! No registration, arguments, runtime output or process travels to peers.
mod stdio;

use crate::{App, Change, Error, Result, api::Call, checkout, db::Db, threads, uid};
use lil_code_protocol::*;
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    sync::Arc,
};

const KIND: &str = "mcp";
const MAX_TOOLS: usize = 64;
const MAX_SERVER_BYTES: usize = 128 * 1024;

#[derive(Clone, Serialize, Deserialize)]
struct Registration {
    server: McpServer,
    executable: PathBuf,
    digest: String,
    identity: (u64, u64),
}

fn registrations(db: &Db, project: &str) -> Result<Vec<Registration>> {
    Ok(db.local(KIND, project)?.unwrap_or_default())
}

fn valid_symbol(s: &str) -> bool {
    (1..=128).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

fn valid_digest(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn validate_tools(tools: &[McpTool]) -> Result<()> {
    let mut names = HashSet::new();
    if tools.len() > MAX_TOOLS
        || serde_json::to_vec(tools)?.len() > MAX_SERVER_BYTES
        || tools.iter().any(|t| {
            !valid_symbol(&t.name)
                || !names.insert(&t.name)
                || !valid_digest(&t.version)
                || t.input_schema.get("type").and_then(|v| v.as_str()) != Some("object")
        })
    {
        return Err(Error::invalid(
            "Expected a bounded set of distinct, versioned MCP tools with object inputs",
        ));
    }
    Ok(())
}

fn changed() -> Error {
    Error::conflict(
        "mcp_changed",
        "Review and register the program and tool descriptions again",
    )
}

impl Call<'_> {
    fn save_mcp(&mut self, project: String, entries: Vec<Registration>) -> Result<()> {
        if entries.len() > 16 || serde_json::to_vec(&entries)?.len() > 512 * 1024 {
            return Err(Error::invalid("Too many local MCP registrations"));
        }
        self.db.remember(KIND, &project, &entries)?;
        self.changed = Some(Change::Project(project));
        Ok(())
    }

    pub(crate) fn mcp_register(&mut self, p: McpRegister) -> Result<McpServer> {
        let root = checkout::resolve(self, &p.project_id, None, false)?;
        let identity = threads::identity(&root)?;
        if !valid_symbol(&p.name)
            || !valid_digest(&p.program_digest)
            || !Path::new(&p.executable).is_absolute()
            || p.tools.is_empty()
        {
            return Err(Error::invalid(
                "Select a reviewed executable, name and tools from mcp.discover",
            ));
        }
        validate_tools(&p.tools)?;
        let mut entries = registrations(self.db, &p.project_id)?;
        if entries.iter().any(|e| e.server.name == p.name) {
            return Err(Error::conflict(
                "already_registered",
                "Revoke the old MCP registration first",
            ));
        }
        let server = McpServer {
            server_id: uid(),
            name: p.name,
            access: p.access,
            tools: p.tools,
        };
        entries.push(Registration {
            server: server.clone(),
            executable: p.executable.into(),
            identity,
            digest: p.program_digest,
        });
        self.save_mcp(p.project_id, entries)?;
        Ok(server)
    }

    pub(crate) fn mcp_revoke(&mut self, p: McpRevoke) -> Result<Ack> {
        // Revocation must work even when the original checkout is gone.
        let mut entries = registrations(self.db, &p.project_id)?;
        let i = entries
            .iter()
            .position(|e| e.server.server_id == p.server_id)
            .ok_or_else(Error::missing)?;
        if let Some(tool) = p.tool {
            let tools = &mut entries[i].server.tools;
            let j = tools
                .iter()
                .position(|t| t.name == tool)
                .ok_or_else(Error::missing)?;
            tools.remove(j);
        } else {
            entries.remove(i);
        }
        self.save_mcp(p.project_id, entries)?;
        Ok(Ack { ok: true })
    }

    pub(crate) fn mcp_list(&self, p: McpList) -> Result<McpServers> {
        if self.grant.allows("admin") {
            return Ok(McpServers {
                servers: registrations(self.db, &p.project_id)?
                    .into_iter()
                    .map(|r| r.server)
                    .collect(),
            });
        }
        let root = checkout::resolve(self, &p.project_id, None, false)?;
        let identity = threads::identity(&root)?;
        Ok(McpServers {
            servers: registrations(self.db, &p.project_id)?
                .into_iter()
                .filter(|e| e.identity == identity && !e.server.tools.is_empty())
                .map(|e| e.server)
                .collect(),
        })
    }
}

struct Context {
    root: PathBuf,
    identity: (u64, u64),
    profile: PathBuf,
    project: String,
    registration: Option<Registration>,
}

impl App {
    // These methods run outside the transaction. Check the stored grant,
    // checkout identity and approval again before sending data or returning it.
    fn mcp_context(
        self: &Arc<Self>,
        grant: &Grant,
        project: &str,
        request: Option<&McpCall>,
    ) -> Result<Context> {
        let db = self.lock()?;
        if self.shutdown.is_cancelled() {
            return Err(Error::conflict("stopping", "Server is stopping"));
        }
        if grant.client_id != "owner" {
            let key = db
                .local::<String>("clientId", &grant.client_id)?
                .ok_or_else(Error::auth)?;
            let current = db.local::<Grant>("client", &key)?.ok_or_else(Error::auth)?;
            if request.is_none()
                || !current.allows("mcp")
                || current.project_id.as_deref() != Some(project)
            {
                return Err(Error::forbidden());
            }
        }
        let call = Call {
            app: self,
            db: &db,
            grant,
            changed: None,
            effect: None,
            welcome: None,
            session: None,
        };
        let root = checkout::resolve(&call, project, None, false)?;
        let identity = threads::identity(&root)?;
        let registration = if let Some(p) = request {
            Some(
                registrations(&db, project)?
                    .into_iter()
                    .find(|e| {
                        e.server.server_id == p.server_id
                            && e.identity == identity
                            && e.server.tools.iter().any(|t| t.name == p.tool)
                    })
                    .ok_or_else(Error::forbidden)?,
            )
        } else {
            None
        };
        Ok(Context {
            root,
            identity,
            project: project.into(),
            profile: db.profile.clone(),
            registration,
        })
    }

    pub(crate) fn mcp_discover(
        self: &Arc<Self>,
        grant: &Grant,
        p: McpDiscover,
    ) -> Result<McpCatalog> {
        let _slot = self.mcp_slots.try_acquire().map_err(|_| threads::busy())?;
        let ctx = self.mcp_context(grant, &p.project_id, None)?;
        let (catalog, _) = stdio::run(self, grant, &ctx, Path::new(&p.executable), p.access, None)?;
        Ok(catalog)
    }

    pub(crate) fn mcp_call(self: &Arc<Self>, grant: &Grant, p: McpCall) -> Result<McpResult> {
        let _slot = self.mcp_slots.try_acquire().map_err(|_| threads::busy())?;
        if serde_json::to_vec(&p.arguments)?.len() > 64 * 1024 {
            return Err(Error::invalid("MCP arguments exceed 64 KiB"));
        }
        let ctx = self.mcp_context(grant, &p.project_id, Some(&p))?;
        let registration = ctx.registration.as_ref().ok_or_else(Error::forbidden)?;
        let (_, result) = stdio::run(
            self,
            grant,
            &ctx,
            &registration.executable,
            registration.server.access,
            Some(&p),
        )?;
        result.ok_or_else(Error::internal)
    }
}
