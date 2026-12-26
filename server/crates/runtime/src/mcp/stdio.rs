//! MCP 2025-11-25, one stdio session per request. Only initialization,
//! paged tool discovery and a single read-only invocation are supported.
use super::{Context, MAX_TOOLS, changed, validate_tools};
use crate::{App, Change, Error, Result, sandbox};
use miso_protocol::{Grant, McpAccess, McpCall, McpCatalog, McpResult, McpTool};
use serde_json::{Value, json};
use std::{
    fs::{File, OpenOptions},
    io::{Read, Write},
    os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt},
    path::Path,
    process::Stdio,
    sync::Arc,
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    process::{ChildStdin, ChildStdout},
    time::timeout,
};

const MAX_PROGRAM: u64 = 32 * 1024 * 1024;
const VERSION: &str = "2025-11-25";

fn failed() -> Error {
    Error::conflict(
        "mcp_failed",
        "MCP server unavailable or returned an unsupported response",
    )
}

// Copy a bounded standalone program once, hashing and running exactly the
// same bytes. Never evaluate a shell command, accept environment settings,
// or resolve an executable on the project's PATH.
fn stage(ctx: &Context, path: &Path, access: McpAccess, destination: &Path) -> Result<String> {
    if !path.is_absolute() || sandbox::overlaps(&ctx.profile, path).unwrap_or(true) {
        return Err(Error::invalid(
            "Choose an absolute program path outside the profile",
        ));
    }
    let file = File::options()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .map_err(|_| failed())?;
    let meta = file.metadata().map_err(|_| failed())?;
    let uid = rustix::process::geteuid().as_raw();
    if !meta.is_file()
        || meta.len() > MAX_PROGRAM
        || meta.nlink() != 1
        || ![0, uid].contains(&meta.uid())
        || meta.mode() & 0o111 == 0
        || meta.mode() & 0o6022 != 0
    {
        return Err(Error::invalid(
            "Use a self-contained executable owned by this user or root without shared write access",
        ));
    }
    let mut output = OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o500)
        .open(destination)
        .map_err(|_| failed())?;
    let mut digest = blake3::Hasher::new();
    digest.update(&serde_json::to_vec(&(
        &ctx.project,
        ctx.identity,
        path,
        access,
    ))?);
    let mut file = file.take(MAX_PROGRAM + 1);
    let mut buffer = [0u8; 16384];
    let mut size = 0;
    loop {
        let n = file.read(&mut buffer).map_err(|_| failed())?;
        if n == 0 {
            break;
        }
        size += n as u64;
        if size > MAX_PROGRAM {
            return Err(failed());
        }
        digest.update(&buffer[..n]);
        output.write_all(&buffer[..n]).map_err(|_| failed())?;
    }
    Ok(digest.finalize().to_string())
}

pub(super) fn run(
    app: &Arc<App>,
    grant: &Grant,
    ctx: &Context,
    path: &Path,
    access: McpAccess,
    request: Option<&McpCall>,
) -> Result<(McpCatalog, Option<McpResult>)> {
    let private = |parent: &Path| {
        tempfile::Builder::new()
            .prefix("tool-")
            .permissions(std::fs::Permissions::from_mode(0o700))
            .tempdir_in(parent)
            .map_err(|_| failed())
    };
    let temp = private(&ctx.profile)?;
    let executable = temp.path().join(path.file_name().ok_or_else(failed)?);
    let digest = stage(ctx, path, access, &executable)?;
    if ctx
        .registration
        .as_ref()
        .is_some_and(|r| r.digest != digest)
    {
        return Err(changed());
    }
    let home = private(temp.path())?;
    let empty = private(temp.path())?;
    let cwd = match access {
        McpAccess::Isolated => empty.path(),
        McpAccess::ProjectRead => &ctx.root,
    };
    let mut cmd = sandbox::command(&executable, sandbox::Launch::Mcp, cwd, home.path())
        .map_err(|_| failed())?;
    if cmd.as_std().get_current_dir() != Some(cwd) {
        return Err(changed());
    }
    #[cfg(target_os = "macos")]
    cmd.process_group(0);
    let validate = || {
        let current = app.mcp_context(grant, &ctx.project, request)?;
        if current.root != ctx.root || current.identity != ctx.identity {
            return Err(changed());
        }
        Ok(())
    };
    let mut events = app.bus.subscribe();
    validate()?;
    let perform = async {
        let mut child = cmd
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .map_err(|_| failed())?;
        #[cfg(target_os = "macos")]
        let _group =
            miso_agents::Group::watch(child.id().ok_or_else(failed)?).map_err(|_| failed())?;
        let mut peer = Peer {
            input: child.stdin.take().ok_or_else(failed)?,
            output: BufReader::new(child.stdout.take().ok_or_else(failed)?),
            left: 512 * 1024,
            next: 1,
        };
        let catalog = McpCatalog {
            program_digest: digest,
            tools: peer.discover().await?,
        };
        let result = if let Some(request) = request {
            let old = ctx
                .registration
                .as_ref()
                .and_then(|r| r.server.tools.iter().find(|t| t.name == request.tool))
                .ok_or_else(changed)?;
            let new = catalog
                .tools
                .iter()
                .find(|t| t.name == request.tool)
                .ok_or_else(changed)?;
            if serde_json::to_value(old)? != serde_json::to_value(new)? {
                return Err(changed());
            }
            validate()?;
            Some(peer.invoke(request).await?)
        } else {
            None
        };
        drop(peer);
        let _ = child.kill().await;
        Ok((catalog, result))
    };
    let result = tokio::runtime::Handle::current().block_on(async {
        let task = timeout(Duration::from_secs(10), perform);
        tokio::pin!(task);
        loop {
            tokio::select! {
                _ = app.shutdown.cancelled() => break Err(failed()),
                out = &mut task => break out.map_err(|_| {
                    Error::conflict("mcp_timeout", "The MCP server did not finish in time")
                })?,
                change = Change::recv_non_text(&mut events) => {
                    // Revocation also interrupts a slow or unresponsive peer.
                    match change {
                        Ok(Change::Thread { project, .. }) if project.as_ref() != Some(&ctx.project) => {}
                        Ok(Change::Project(id)) if id != ctx.project => {}
                        _ => validate()?,
                    }
                },
            }
        }
    })?;
    validate()?;
    Ok(result)
}

struct Peer {
    input: ChildStdin,
    output: BufReader<ChildStdout>,
    left: usize,
    next: u16,
}

impl Peer {
    async fn send(&mut self, value: Value) -> Result<()> {
        let mut encoded = serde_json::to_vec(&value)?;
        encoded.push(b'\n');
        self.input.write_all(&encoded).await.map_err(|_| failed())
    }
    async fn rpc(&mut self, method: &str, params: Value) -> Result<Value> {
        let id = self.next;
        self.next += 1;
        self.send(json!({"jsonrpc":"2.0","id":id,"method":method,"params":params}))
            .await?;
        for _ in 0..32 {
            let mut line = Vec::new();
            let n = (&mut self.output)
                .take(self.left.min(160 * 1024) as u64)
                .read_until(b'\n', &mut line)
                .await
                .map_err(|_| failed())?;
            self.left -= n;
            if line.last() != Some(&b'\n') {
                return Err(failed());
            }
            let response: Value = serde_json::from_slice(&line).map_err(|_| failed())?;
            if response["jsonrpc"] != "2.0" || response.get("error").is_some() {
                return Err(failed());
            }
            if response.get("method").is_some() {
                if response.get("id").is_none()
                    && response.get("result").is_none()
                    && matches!(
                        response["method"].as_str(),
                        Some("notifications/message" | "notifications/progress")
                    )
                {
                    continue;
                }
                // No server-initiated files, credentials, forms or sampling.
                return Err(failed());
            }
            if response["id"] != id || !response["result"].is_object() {
                return Err(failed());
            }
            return Ok(response["result"].clone());
        }
        Err(failed())
    }
    async fn discover(&mut self) -> Result<Vec<McpTool>> {
        let init = self
            .rpc(
                "initialize",
                json!({
                    "protocolVersion":VERSION,"capabilities":{},
                    "clientInfo":{"name":"miso","version":env!("CARGO_PKG_VERSION")}
                }),
            )
            .await?;
        if !matches!(
            init["protocolVersion"].as_str(),
            Some(VERSION | "2025-06-18" | "2025-03-26")
        ) || !init["capabilities"]["tools"].is_object()
            || !init["serverInfo"]["name"].is_string()
            || !init["serverInfo"]["version"].is_string()
        {
            return Err(failed());
        }
        self.send(json!({"jsonrpc":"2.0","method":"notifications/initialized"}))
            .await?;
        let mut tools = Vec::new();
        let mut params = json!({});
        for _ in 0..8 {
            let page = self.rpc("tools/list", params).await?;
            for tool in page["tools"].as_array().ok_or_else(failed)? {
                if tools.len() >= MAX_TOOLS {
                    return Err(failed());
                }
                tools.push(McpTool {
                    name: tool["name"].as_str().ok_or_else(failed)?.into(),
                    description: serde_json::from_value(tool["description"].clone())
                        .map_err(|_| failed())?,
                    input_schema: serde_json::from_value(tool["inputSchema"].clone())
                        .map_err(|_| failed())?,
                    annotations: serde_json::from_value(tool["annotations"].clone())
                        .map_err(|_| failed())?,
                    version: blake3::hash(&serde_json::to_vec(tool)?).to_string(),
                });
            }
            if page["nextCursor"].is_null() {
                validate_tools(&tools).map_err(|_| failed())?;
                return Ok(tools);
            }
            let cursor = page["nextCursor"]
                .as_str()
                .filter(|c| !c.is_empty() && c.len() <= 4096)
                .ok_or_else(failed)?;
            params = json!({"cursor":cursor});
        }
        Err(failed())
    }
    async fn invoke(&mut self, request: &McpCall) -> Result<McpResult> {
        let result = self
            .rpc(
                "tools/call",
                json!({"name":request.tool,"arguments":request.arguments}),
            )
            .await?;
        let text = result["content"]
            .as_array()
            .ok_or_else(failed)?
            .iter()
            .map(|part| {
                if part["type"] != "text" {
                    return Err(failed());
                }
                Ok(part["text"].as_str().ok_or_else(failed)?.to_owned())
            })
            .collect::<Result<_>>()?;
        Ok(McpResult {
            text,
            structured_content: serde_json::from_value(result["structuredContent"].clone())
                .map_err(|_| failed())?,
            is_error: match result.get("isError") {
                None => false,
                Some(value) => value.as_bool().ok_or_else(failed)?,
            },
        })
    }
}
