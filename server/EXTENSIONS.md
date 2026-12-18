# Project skills and plugin metadata

A trusted project can expose reviewed skill instructions and plugin information to clients. The owner decides which versions each project may use on this machine. These approvals stay in the local encrypted profile.

## Discover packages

The owner calls `extension.list` with a `projectId`. The server looks one package directory below each location.

| Project directory | Files in each package |
| --- | --- |
| `.agents/skills`, `.lil-code/skills`, `.claude/skills`, `skills` | `SKILL.md` |
| `.lil-code/plugins`, `plugins` | `plugin.json`, `.codex-plugin/plugin.json` or `.claude-plugin/plugin.json` |

A skill uses the [Agent Skills format](https://agentskills.io/specification). This reader accepts a nonempty Markdown body and bounded YAML frontmatter with a lowercase slug matching its directory, a description and optional compatibility and tool requests. It rejects external includes, duplicate keys, merge keys and aliases.

A plugin uses a JSON manifest with a name and optional description and version. The reader recognizes both [root and Codex manifests](https://developers.openai.com/plugins/build/plugins) and [Claude manifests](https://code.claude.com/docs/en/plugins/manifest-reference). It lists known component declarations such as commands, hooks and MCP mappings without following their paths or returning their private settings.

## Review and grant access

1. Choose a package from `extension.list`. Each item includes a relative path, a digest and an `enabled` flag. The list is bounded to 64 entries. A true `truncated` flag means the scan stopped early.
2. Call `extension.inspect` with `projectId` and `path`. Read the skill instructions and requested tools or the plugin description and component declarations. Treat all supplied text as untrusted. Only review packages you are willing to share with every client holding that project’s `extension` grant.
3. Call `extension.enable` as owner with `projectId`, `path`, the reviewed `digest` and a new `requestId`. A changed package requires a fresh review.
4. Use `client.issue` to give a client the `extension` scope for this project. That client can list and inspect the approved versions and explicitly use the instructions it reads. Enabling metadata never runs a script, invokes a plugin, adds instructions to every prompt, grants tool access or loads a provider configuration.
5. To remove access, call `extension.revoke` with `projectId`, `path` and a new `requestId`. The owner can revoke a missing or edited manifest using the path in the `stale` list.

Each manifest is limited to 64 KiB and each skill header to 16 KiB. Symlinked path components, multiply linked files and paths outside these layouts are rejected. The scan skips unsupported or malformed packages. The owner can inspect a specific recognized path to get an error. A new binding to a different checkout requires a new review.

Run `cargo test --locked --test extensions` to exercise discovery, client authorization, stale content and independent approvals across paired profiles.
