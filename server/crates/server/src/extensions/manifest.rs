//! Accept only known project layouts. Parsing never opens files or follows
//! references from skill instructions or plugin settings.
use super::invalid;
use crate::{Error, Result};
use lil_code_protocol::{Extension, ExtensionContent, ExtensionKind};
use serde::{Deserialize, de::IgnoredAny};
use std::collections::BTreeMap;

const SKILL: &str = "SKILL.md";
const PLUGINS: &[&str] = &[
    "plugin.json",
    ".codex-plugin/plugin.json",
    ".claude-plugin/plugin.json",
];
pub(super) const ROOTS: &[(&str, &[&str])] = &[
    (".agents/skills", &[SKILL]),
    (".lil-code/skills", &[SKILL]),
    (".claude/skills", &[SKILL]),
    ("skills", &[SKILL]),
    (".lil-code/plugins", PLUGINS),
    ("plugins", PLUGINS),
];

pub(super) fn package_name(s: &str) -> bool {
    (1..=100).contains(&s.len())
        && !s.starts_with('.')
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

pub(super) struct ManifestPath<'a> {
    path: &'a str,
    folder: &'a str,
    kind: ExtensionKind,
}

impl<'a> ManifestPath<'a> {
    pub(super) fn new(path: &'a str) -> Result<Self> {
        for &(root, files) in ROOTS {
            if let Some((folder, file)) = path
                .strip_prefix(root)
                .and_then(|s| s.strip_prefix('/'))
                .and_then(|s| s.split_once('/'))
                && package_name(folder)
                && files.contains(&file)
            {
                let kind = if file == SKILL {
                    ExtensionKind::Skill
                } else {
                    ExtensionKind::Plugin
                };
                return Ok(Self { path, folder, kind });
            }
        }
        Err(Error::invalid(
            "Expected a project-relative skill or plugin path",
        ))
    }

    pub(super) fn path(&self) -> &'a str {
        self.path
    }

    pub(super) fn parse(
        self,
        source: &str,
        digest: String,
        enabled: bool,
    ) -> Result<ExtensionContent> {
        let path = self.path.to_owned();
        let kind = self.kind;
        let (extension, instructions) = match kind {
            ExtensionKind::Skill => {
                let (info, body) = skill(source, self.folder)?;
                let extension = Extension {
                    path,
                    kind,
                    digest,
                    enabled,
                    name: info.name,
                    description: info.description,
                    version: None,
                    compatibility: info.compatibility,
                    requested_tools: requested_tools(info.tools)?,
                    components: vec![],
                };
                (extension, Some(body))
            }
            ExtensionKind::Plugin => {
                let info = plugin(source)?;
                let extension = Extension {
                    path,
                    kind,
                    digest,
                    enabled,
                    name: info.name,
                    description: info.description.unwrap_or_default(),
                    version: info.version,
                    compatibility: None,
                    requested_tools: vec![],
                    components: info
                        .fields
                        .into_keys()
                        .filter(|k| COMPONENTS.contains(&k.as_str()))
                        .collect(),
                };
                (extension, None)
            }
        };
        if extension.description.chars().count() > 1024 {
            return Err(invalid());
        }
        Ok(ExtensionContent {
            extension,
            instructions,
        })
    }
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

fn requested_tools(hints: Option<ToolHints>) -> Result<Vec<String>> {
    let tools = match hints {
        Some(ToolHints::Line(line)) => vec![line],
        Some(ToolHints::List(list)) => list,
        None => vec![],
    };
    if tools.len() > 64 || tools.iter().any(|s| s.len() > 1024) {
        return Err(invalid());
    }
    Ok(tools)
}

#[derive(Deserialize)]
struct Plugin {
    name: String,
    description: Option<String>,
    version: Option<String>,
    #[serde(flatten)]
    fields: BTreeMap<String, IgnoredAny>,
}

// Return only known section names in sorted order. Values may contain private
// configuration, executable hooks or paths outside this project.
const COMPONENTS: &[&str] = &[
    "agents",
    "apps",
    "commands",
    "env",
    "extensions",
    "hooks",
    "install",
    "lspServers",
    "mcp",
    "mcpServers",
    "permissions",
    "scripts",
    "settings",
    "skills",
    "userConfig",
];

fn plugin(source: &str) -> Result<Plugin> {
    let info: Plugin = serde_json::from_str(source).map_err(|_| invalid())?;
    if !package_name(&info.name)
        || info
            .version
            .as_ref()
            .is_some_and(|v| v.len() > 96 || v.chars().any(char::is_control))
    {
        return Err(invalid());
    }
    Ok(info)
}
