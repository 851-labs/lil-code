//! Device-local, opt-in access to reviewed project skills and plugin metadata.
//! Neither reading nor enabling a package grants its declared permissions.
//! The server stores only path and digest in this device's encrypted profile.
use crate::{App, Change, Error, Result, api::Call, checkout};
use lil_code_protocol::*;
use rustix::fs::{Dir, Mode, OFlags, open, openat};
use serde::{Deserialize, de::IgnoredAny};
use std::{collections::BTreeMap, fs::File, io::Read, os::unix::fs::MetadataExt, sync::Arc};

const KIND: &str = "extensions";
const MAX_COUNT: usize = 64;
const MAX_BYTES: usize = 64 * 1024;
const SKILL: &str = "SKILL.md";
const PLUGINS: &[&str] = &[
    "plugin.json",
    ".codex-plugin/plugin.json",
    ".claude-plugin/plugin.json",
];
const ROOTS: &[(&str, &[&str])] = &[
    (".agents/skills", &[SKILL]),
    (".lil-code/skills", &[SKILL]),
    (".claude/skills", &[SKILL]),
    ("skills", &[SKILL]),
    (".lil-code/plugins", PLUGINS),
    ("plugins", PLUGINS),
];

type Approvals = BTreeMap<String, String>;

fn invalid() -> Error {
    Error::invalid("Unrecognized or oversized skill or plugin manifest")
}
fn stale() -> Error {
    Error::conflict(
        "extension_changed",
        "Inspect and review the current extension again",
    )
}
fn package_name(s: &str) -> bool {
    (1..=100).contains(&s.len())
        && !s.starts_with('.')
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}
fn package(path: &str) -> Result<(&str, ExtensionKind)> {
    for &(root, files) in ROOTS {
        if let Some((folder, file)) = path
            .strip_prefix(root)
            .and_then(|s| s.strip_prefix('/'))
            .and_then(|s| s.split_once('/'))
            && package_name(folder)
            && files.contains(&file)
        {
            return Ok((
                folder,
                if file == SKILL {
                    ExtensionKind::Skill
                } else {
                    ExtensionKind::Plugin
                },
            ));
        }
    }
    Err(Error::invalid(
        "Expected a project-relative skill or plugin path",
    ))
}

#[derive(Deserialize)]
struct Skill {
    name: String,
    description: String,
    #[serde(default, rename = "allowed-tools")]
    tools: Option<ToolHints>,
    compatibility: Option<String>,
}
#[derive(Deserialize)]
#[serde(untagged)]
enum ToolHints {
    Line(String),
    List(Vec<String>),
}
#[derive(Deserialize)]
struct Plugin {
    name: String,
    description: Option<String>,
    version: Option<String>,
    #[serde(flatten)]
    fields: BTreeMap<String, IgnoredAny>,
}

fn skill(source: &str, folder: &str) -> Result<(Skill, String)> {
    let normalized = source.replace("\r\n", "\n");
    let raw = normalized.strip_prefix("---\n").ok_or_else(invalid)?;
    let (header, body) = raw.split_once("\n---\n").ok_or_else(invalid)?;
    if header.len() > 16 * 1024 || body.trim().is_empty() {
        return Err(invalid());
    }
    // No external includes or property substitution. Bound parsing even for
    // nested mappings and fields ignored by the typed frontmatter reader.
    let options = serde_saphyr::options! {
        budget: serde_saphyr::budget! {
            max_documents: 1, max_events: 1024, max_nodes: 512, max_depth: 16,
            max_anchors: 0, max_aliases: 0, max_merge_keys: 0, flow_nesting_limit: 16,
            max_total_scalar_bytes: 16384,
        },
        reject_unsupported_tags: true,
        reject_tagged_field_names: true,
        duplicate_keys: serde_saphyr::DuplicateKeyPolicy::Error,
        merge_keys: serde_saphyr::MergeKeyPolicy::Error,
    };
    let info: Skill =
        serde_saphyr::from_str_with_options(header, options).map_err(|_| invalid())?;
    if info.name != folder
        || info.name.len() > 64
        || info.name.starts_with('-')
        || info.name.ends_with('-')
        || info.name.contains("--")
        || !info
            .name
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
        || info.description.trim().is_empty()
        || info
            .compatibility
            .as_ref()
            .is_some_and(|s| s.chars().count() > 500)
    {
        return Err(invalid());
    }
    Ok((info, body.to_owned()))
}

struct Local {
    dir: File,
    identity: (u64, u64),
    approved: Approvals,
    owner: bool,
}

impl Local {
    fn open(call: &Call<'_>, project: &str) -> Result<Self> {
        let root = checkout::resolve(call, project, None, false)?;
        let identity = call
            .db
            .local::<(u64, u64)>("bindingIdentity", project)?
            .ok_or_else(stale)?;
        let dir = File::from(
            open(
                &root,
                OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
                Mode::empty(),
            )
            .map_err(|_| stale())?,
        );
        let meta = dir.metadata().map_err(|_| stale())?;
        if (meta.dev(), meta.ino()) != identity {
            return Err(stale());
        }
        Ok(Self {
            dir,
            identity,
            approved: call.db.local(KIND, project)?.unwrap_or_default(),
            owner: call.grant.allows("admin"),
        })
    }
    // Every path component is checked against the fixed layout before use.
    // Resolve each separately under a pinned directory fd with no symlinks.
    fn file(&self, path: &str, directory: bool) -> Result<File> {
        let mut current = self.dir.try_clone().map_err(|_| Error::internal())?;
        let mut parts = path.split('/').peekable();
        while let Some(part) = parts.next() {
            let mut flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::NONBLOCK;
            if directory || parts.peek().is_some() {
                flags |= OFlags::DIRECTORY
            }
            current = File::from(
                openat(&current, part, flags, Mode::empty()).map_err(|_| Error::missing())?,
            );
        }
        Ok(current)
    }

    fn inspect(&self, path: &str) -> Result<ExtensionContent> {
        if !self.owner && !self.approved.contains_key(path) {
            return Err(Error::forbidden());
        }
        let (folder, kind) = package(path)?;
        let file = self.file(path, false)?;
        let meta = file.metadata().map_err(|_| invalid())?;
        if !meta.is_file() || meta.nlink() != 1 || meta.len() > MAX_BYTES as u64 {
            return Err(invalid());
        }
        let mut source = String::new();
        file.take((MAX_BYTES + 1) as u64)
            .read_to_string(&mut source)
            .map_err(|_| invalid())?;
        if source.len() > MAX_BYTES || source.contains('\0') {
            return Err(invalid());
        }
        let digest =
            blake3::hash(&serde_json::to_vec(&(self.identity, path, &source))?).to_string();
        let enabled = self.approved.get(path) == Some(&digest);
        if !self.owner && !enabled {
            return Err(stale());
        }
        let mut entry = Extension {
            path: path.into(),
            kind,
            enabled,
            digest,
            name: String::new(),
            description: String::new(),
            version: None,
            components: vec![],
            requested_tools: vec![],
            compatibility: None,
        };
        let instructions = match kind {
            ExtensionKind::Skill => {
                let (info, body) = skill(&source, folder)?;
                entry.name = info.name;
                entry.description = info.description;
                entry.compatibility = info.compatibility;
                entry.requested_tools = match info.tools {
                    Some(ToolHints::Line(line)) => vec![line],
                    Some(ToolHints::List(list)) => list,
                    None => vec![],
                };
                if entry.requested_tools.len() > 64
                    || entry.requested_tools.iter().any(|s| s.len() > 1024)
                {
                    return Err(invalid());
                }
                Some(body)
            }
            ExtensionKind::Plugin => {
                let info: Plugin = serde_json::from_str(&source).map_err(|_| invalid())?;
                if !package_name(&info.name)
                    || info
                        .version
                        .as_ref()
                        .is_some_and(|v| v.len() > 96 || v.chars().any(char::is_control))
                {
                    return Err(invalid());
                }
                entry.name = info.name;
                entry.description = info.description.unwrap_or_default();
                entry.version = info.version;
                // Never follow component paths or return arbitrary configuration
                // values (for example hooks, MCP arguments or environment data).
                entry.components = info
                    .fields
                    .into_keys()
                    .filter(|k| {
                        matches!(
                            k.as_str(),
                            "skills"
                                | "hooks"
                                | "commands"
                                | "mcp"
                                | "mcpServers"
                                | "agents"
                                | "scripts"
                                | "install"
                                | "lspServers"
                                | "env"
                                | "userConfig"
                                | "permissions"
                                | "extensions"
                                | "settings"
                                | "apps"
                        )
                    })
                    .collect();
                None
            }
        };
        if entry.description.chars().count() > 1024 {
            return Err(invalid());
        }
        Ok(ExtensionContent {
            extension: entry,
            instructions,
        })
    }

    fn list(&self) -> Extensions {
        let mut entries = vec![];
        let mut stale = vec![];
        let mut truncated = false;
        for path in self.approved.keys() {
            match self.inspect(path) {
                Ok(content) if content.extension.enabled => entries.push(content.extension),
                item if self.owner => {
                    stale.push(path.clone());
                    if let Ok(content) = item {
                        entries.push(content.extension)
                    }
                }
                _ => {}
            }
        }
        // Scoped clients see no information about unapproved directories.
        if self.owner {
            let mut remaining = 256;
            'scan: for &(root, filenames) in ROOTS {
                let Ok(dir) = self.file(root, true) else {
                    continue;
                };
                let Ok(names) = Dir::new(dir) else { continue };
                for item in names {
                    if remaining == 0 {
                        truncated = true;
                        break 'scan;
                    }
                    remaining -= 1;
                    let Ok(item) = item else {
                        truncated = true;
                        break;
                    };
                    let Ok(folder) = item.file_name().to_str() else {
                        continue;
                    };
                    if !package_name(folder) {
                        continue;
                    }
                    for filename in filenames {
                        let path = format!("{root}/{folder}/{filename}");
                        if self.approved.contains_key(&path) {
                            continue;
                        }
                        if entries.len() == MAX_COUNT {
                            truncated = true;
                            break 'scan;
                        }
                        if let Ok(content) = self.inspect(&path) {
                            entries.push(content.extension);
                        }
                    }
                }
            }
        }
        entries.sort_unstable_by(|a, b| a.path.cmp(&b.path));
        Extensions {
            entries,
            stale,
            truncated,
        }
    }
}

impl App {
    fn extension_read<T>(
        self: &Arc<Self>,
        grant: &Grant,
        project: &str,
        read: impl FnOnce(&Local) -> Result<T>,
    ) -> Result<T> {
        let snapshot = || {
            let db = self.lock()?;
            if grant.client_id != "owner" {
                let key = db
                    .local::<String>("clientId", &grant.client_id)?
                    .ok_or_else(Error::auth)?;
                let current = db.local::<Grant>("client", &key)?.ok_or_else(Error::auth)?;
                if !current.allows("extension") || current.project_id.as_deref() != Some(project) {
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
            Local::open(&call, project)
        };
        let before = snapshot()?;
        let result = read(&before)?;
        let after = snapshot()?;
        if before.approved != after.approved || before.identity != after.identity {
            return Err(stale());
        }
        Ok(result)
    }
    pub(crate) fn extension_list(
        self: &Arc<Self>,
        grant: &Grant,
        p: ExtensionList,
    ) -> Result<Extensions> {
        self.extension_read(grant, &p.project_id, |local| Ok(local.list()))
    }
    pub(crate) fn extension_inspect(
        self: &Arc<Self>,
        grant: &Grant,
        p: ExtensionInspect,
    ) -> Result<ExtensionContent> {
        self.extension_read(grant, &p.project_id, |local| local.inspect(&p.path))
    }
}
impl Call<'_> {
    pub(crate) fn extension_enable(&mut self, p: ExtensionEnable) -> Result<Ack> {
        let mut local = Local::open(self, &p.project_id)?;
        if local.inspect(&p.path)?.extension.digest != p.digest {
            return Err(stale());
        }
        local.approved.insert(p.path, p.digest);
        if local.approved.len() > MAX_COUNT {
            return Err(Error::invalid("Too many enabled extensions"));
        }
        self.db.remember(KIND, &p.project_id, &local.approved)?;
        self.changed = Some(Change::Project(p.project_id));
        Ok(Ack { ok: true })
    }
    pub(crate) fn extension_revoke(&mut self, p: ExtensionRevoke) -> Result<Ack> {
        // Missing and moved manifests can still have their permission removed.
        let mut approved = self
            .db
            .local::<Approvals>(KIND, &p.project_id)?
            .unwrap_or_default();
        approved.remove(&p.path).ok_or_else(Error::missing)?;
        self.db.remember(KIND, &p.project_id, &approved)?;
        self.changed = Some(Change::Project(p.project_id));
        Ok(Ack { ok: true })
    }
}
