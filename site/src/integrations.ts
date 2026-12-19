import { PackageOpen, Plug, ServerCog } from 'lucide-react'
import type { Guide } from './guides.ts'
import { shell, call } from './examples.ts'

const linux: Guide = {
  path: '/linux',
  title: 'Linux service',
  group: 'Server',
  icon: ServerCog,
  lead: 'Run Lil Code under your own Linux account and let systemd start it with your user session. The authenticated HTTP API stays on loopback. You can get started without a provider login.',
  sections: [
    {
      id: 'install',
      title: 'Install',
      blocks: [
        'Sign in as an ordinary user and run these commands without `sudo`. Use systemd 256 or later with a working user manager and user credential encryption. You need a private `$XDG_RUNTIME_DIR`, a home directory you own and installation directories other users can’t write to. Keep the default configuration directory at `~/.config`.',
        'Use a verified local binary or build from `server/` with the [server prerequisites](/server).',
        shell('cargo build --release --locked', 'export PATH="$PWD/target/release:$PATH"'),
        'Choose an absolute, private profile path on persistent storage outside projects, runtime files and installation directories. For an existing profile, stop its foreground server first and reuse its passphrase. Choose any [provider and pairing options](/linux#providers-and-pairing) before installing.',
        shell('lil-code service install --profile "$HOME/.local/share/lil-code/profile"'),
        'Enter a strong passphrase at the hidden prompt and keep a separate recovery copy. The installer enables and starts `~/.config/systemd/user/lil-code.service`. Check for `healthy: true` and API version 1.',
        shell('lil-code service status', 'lil-code service api call server.hello', 'lil-code service api list'),
        'On a headless machine, the user manager may stop at logout. Ask the administrator about enabling lingering if the service needs to stay up. Lil Code leaves that policy unchanged.',
      ],
    },
    {
      id: 'credentials',
      title: 'Protect the profile',
      blocks: [
        'The installer keeps a private executable, configuration and encrypted startup credential under `~/.local/lib/lil-code/`. The credential belongs to this machine and user. Protect the account and host. Processes running as your user and host administrators are inside the trust boundary.',
        'Use one line of 12–4,096 UTF-8 bytes. For automation, send it through a private pipe with `--passphrase-stdin`. Keep the passphrase out of arguments, environment variables, files and logs.',
        'The installer sends the passphrase directly to `systemd-creds --user` for encryption. On startup the service pipes the encrypted credential to `systemd-creds --user decrypt` and reads the result into memory. This also works when the user manager on Debian 13 lacks direct access to the host key. Encryption or decryption failure stops setup.',
      ],
    },
    {
      id: 'providers-and-pairing',
      title: 'Providers and pairing',
      blocks: [
        'Linux workers require Bubblewrap and unprivileged user namespaces. Add only the options you need to `lil-code service install`.',
        {
          caption: 'Optional Linux service settings',
          columns: ['Install option', 'Effect'],
          rows: [
            ['--codex, --claude or --opencode', 'Select a trusted provider executable by absolute path.'],
            ['--provider-network', 'Allow provider processes to use the network.'],
            ['--gh', 'Select a trusted GitHub CLI by absolute path. GitHub operations also need provider networking.'],
            ['--peer-bind PRIVATE_IPV4:PORT', 'Listen for direct device connections on a stable private IPv4 address and UDP port.'],
          ],
        },
        'For Claude Code, sign in as the service user with the native CLI and `CLAUDE_CONFIG_DIR` set to `$HOME/.local/share/lil-code/claude`. Keep that directory private and outside your projects and profiles. The service uses this dedicated sign-in. [Connect the account](/accounts#using-a-local-sign-in) on each device.',
        'A new profile defaults to loopback for sync. Set the peer address at initial installation. Paired profiles retain their address across restarts. Keep `lil-code service pair invite` output secret. Every full member automatically receives all supported accounts, including accounts you add later. Review [pairing](/pairing) before inviting a device.',
      ],
    },
    {
      id: 'operate',
      title: 'Operate',
      blocks: [
        'Here, `lil-code service api` and `lil-code service stop` target the installed Linux service. A [managed profile](/server-lifecycle#service-api) uses both `--profile` and `--instance` instead.',
        'The manager waits for an authenticated API check on every start. Check the unit state and API health, then read recent lifecycle messages. The log command accepts 1–500 lines and filters out other journal entries.',
        shell('lil-code service status', 'lil-code service logs --lines 50'),
        'The service writes its temporary address and owner token to `$XDG_RUNTIME_DIR/lil-code/ready.json` with mode `0600` inside a `0700` directory. Keep it private. The owner token rotates on restart. The `service api`, `service pair` and `service terminal` commands read it directly. Issue [limited grants](/access) to other apps.',
        'To open a [host shell](/terminal), replace `p1` with a trusted project ID and run `lil-code service terminal open p1`. Use **Ctrl-]** to detach. The shell keeps running until you close it.',
        {
          caption: 'Manage the installed service',
          columns: ['Command', 'Effect'],
          rows: [
            ['lil-code service restart', 'Stop an idle service and start it again.'],
            ['lil-code service stop', 'Stop the service while keeping the installation.'],
            ['lil-code service start', 'Start the installed service and verify API health.'],
            ['lil-code service uninstall', 'Remove the executable, unit, configuration and encrypted startup credential. The profile and its contents remain.'],
          ],
        },
        'Stop, restart and uninstall refuse while a local turn, approval, terminal, pairing operation or other request is active. Wait, close finished shells or explicitly cancel the turn. A direct systemd stop, shutdown or termination signal can interrupt work.',
      ],
    },
    {
      id: 'diagnose-a-host',
      title: 'Diagnose a host',
      blocks: [
        shell('lil-code service diagnostics'),
        'Check the CLI and service versions, authenticated API health, unit match, private encrypted credential and suggested fixes. The report omits logs, paths, profile contents, tokens and device IDs.',
        'The Bubblewrap probe runs `/usr/bin/true` in isolated namespaces. It checks basic sandbox support without launching a provider. The API can work even if the sandbox is missing. A passing probe covers only the basics. Check individual provider requirements separately.',
        'If startup fails, check the login session, permissions, profile passphrase and lock. A quick restart briefly retries a busy peer port, then fails if it remains occupied. Check `systemctl --user status lil-code.service` privately and avoid sharing raw journal output.',
      ],
    },
    {
      id: 'upgrade-or-roll-back',
      title: 'Upgrade or roll back',
      blocks: [
        'Back up the profile and start a healthy, [idle service](/server-lifecycle#safe-stop). Set `LOCAL_BINARY` to a compatible local executable and `TRUSTED_SHA256` to its independently verified digest. A checksum computed from an untrusted download alone cannot establish authenticity. The digest authorizes running that executable as your user.',
        shell(
          'lil-code service upgrade --artifact "$LOCAL_BINARY" --sha256 "$TRUSTED_SHA256"',
          'lil-code service status',
        ),
        'The installer verifies a private copy and checks service, profile and API compatibility before stopping the old process. It retains one previous executable with its digest, replaces the active file atomically and verifies authenticated startup. There is no automatic download or background update.',
        'If startup fails, the installer tries to restore and start the retained copy. It reports the failed upgrade even if recovery succeeds. Check status before deciding whether to switch back manually.',
        shell('lil-code service rollback', 'lil-code service status'),
        'Rollback changes the executable only. The [profile and database changes](/server-lifecycle#profile), unit and encrypted credential remain in place. The retained copy depends on the security of your local account.',
      ],
    },
  ],
}

const mcp: Guide = {
  path: '/mcp',
  title: 'Local MCP tools',
  group: 'Operations',
  icon: Plug,
  lead: 'Approve a local Model Context Protocol program and selected read-only tools for one trusted project. Registrations stay in this device’s encrypted profile. Review programs separately on each paired device.',
  sections: [
    {
      id: 'review-and-register',
      title: 'Review and register',
      blocks: [
        '**Discovery runs the program.** Read it or verify its source first. Use the absolute path to a self-contained executable outside the profile. It must belong to you or root and be at most 32 MiB. The server rejects a final symlink, hard links, set-ID files and group- or world-writable binaries.',
        'Run discovery as the owner. Replace `p1` with your trusted project ID and `/opt/tools/echo` with your reviewed program throughout. The server accepts no launch arguments, command strings or custom environment settings. Discovery and tool calls run in a fresh sandbox without network access.',
        {
          caption: 'MCP program access during discovery and calls',
          columns: ['Access', 'What the program can read'],
          rows: [
            ['isolated', 'Tool input in an empty working directory.'],
            ['projectRead', 'The entire trusted project, including ignored files. The caller could receive any of those contents.'],
          ],
        },
        shell(call('mcp.discover', { projectId: 'p1', executable: '/opt/tools/echo', access: 'isolated' })),
        'Treat descriptions and output as untrusted data. Review each name, input schema and annotation. For `mcp.register`, reuse the same project, executable and access. Replace `PROGRAM_DIGEST` with the returned `programDigest` and replace the example `tools` array with the exact selected objects from discovery, including their versions. Choose a short unique registration name and a fresh request ID.',
        shell(call('mcp.register', {
          requestId: 'mcp-register-1',
          projectId: 'p1',
          executable: '/opt/tools/echo',
          access: 'isolated',
          name: 'local-echo',
          programDigest: 'PROGRAM_DIGEST',
          tools: [{ name: 'echo', version: 'TOOL_VERSION', inputSchema: { type: 'object' } }],
        })),
        'Keep the returned `serverId`. Starting a provider session never attaches these tools automatically. An ordinary `read` or `run` grant gives no tool access.',
      ],
    },
    {
      id: 'call-and-revoke',
      title: 'Call and revoke',
      blocks: [
        'Use the owner connection or a client with the project’s `mcp` grant. That grant covers **every approved tool in the project**. Use the [CLI](/cli) or the same methods over [HTTP](/protocol). Replace `s1`, the tool name and the arguments with your approved values.',
        shell(
          call('mcp.list', { projectId: 'p1' }),
          call('mcp.call', { projectId: 'p1', serverId: 's1', tool: 'echo', arguments: { message: 'Hello' } }),
        ),
        'Check the tool’s `isError` flag. The result contains an array of text parts in `text` and may include `structuredContent`. Only text content blocks are supported. Private MCP metadata stays out of the result.',
        'Each call starts a fresh sandbox with a private home, no inherited environment or account keys, no outbound network and no project writes. The server checks the executable and tool descriptor, then checks permission before sending arguments and again before returning output. Temporary data disappears after a normal run. Discovery and calls have no durable receipt.',
        'If you plan to [try the bridge](/mcp#connect-an-outside-agent-over-stdio), keep the tool enabled until you finish. As owner, revoke a tool by name or omit `tool` to remove the whole registration. Replace the request ID for each new change.',
        shell(call('mcp.revoke', { requestId: 'mcp-revoke-1', projectId: 'p1', serverId: 's1', tool: 'echo' })),
        'Revocation interrupts a running tool but cannot retract input already delivered. If the program or tool changes, or you need more permissions, revoke the old registration and review the new version before registering the selected tools again.',
      ],
    },
    {
      id: 'connect-an-outside-agent-over-stdio',
      title: 'Connect an outside agent over stdio',
      blocks: [
        'The Python bridge lets an outside agent use selected tools from one registration. It needs Python 3.9 or later and no extra packages. Download the script, review it and save it in a folder you control.',
        { download: 'mcp_stdio.py' },
        'From a trusted launcher, use the owner connection to issue a project token with only the `mcp` scope. Capture the reply privately, keep the `clientId` for revocation and give the token only to the bridge process. Anyone who reads the token can bypass the bridge’s selection and call all approved tools in that project.',
        shell(call('client.issue', { requestId: 'mcp-bridge-1', projectId: 'p1', scopes: ['mcp'] })),
        'Set `LIL_CODE_MCP_TOKEN` privately for that process and `LIL_CODE_URL` to `http://127.0.0.1:PORT`. Keep tokens out of command lines, checked-in settings and logs. The bridge rejects an inherited `LIL_CODE_TOKEN` and verifies the exact project and scope with `client.current`.',
        'From the folder containing the download, the command below starts the bridge for project `p1`, registration `s1` and tool `echo`. Replace all three with your values. The process waits for MCP requests on standard input.',
        shell('python3 -I -S -B ./mcp_stdio.py p1 s1 echo'),
        'In the agent’s stdio settings, use the absolute path to the reviewed script and pass each argument separately. After initialization, `tools/list` refreshes approvals and `tools/call` invokes only a selected tool. The server checks every call. To disable this client, use [client.revoke](/access#revoke) with the saved client ID.',
      ],
    },
    {
      id: 'supported-protocol',
      title: 'Supported protocol',
      blocks: [
        'The stdio handshake offers `2025-11-25` and accepts replies using that version, `2025-06-18` or `2025-03-26`. Only tool listing and calls are supported. Server-initiated prompts, sampling, network transports and persistent tool sessions are unsupported.',
        {
          caption: 'MCP limits',
          columns: ['Resource', 'Limit'],
          rows: [
            ['Profile', 'Four concurrent MCP sessions.'],
            ['Project', '16 registrations totaling at most 512 KiB.'],
            ['Program', '10 seconds, eight catalog pages and 512 KiB of output per subprocess.'],
            ['Catalog', '64 tools and 128 KiB of serialized tool descriptions.'],
            ['Arguments', 'A JSON object up to 64 KiB.'],
            ['Bridge', 'One request at a time. An incomplete line or a line over 128 KiB closes the bridge. Replies are capped at 512 KiB.'],
          ],
        },
      ],
    },
  ],
}

const skillPath = '.agents/skills/review/SKILL.md'

const extensions: Guide = {
  path: '/extensions',
  title: 'Skills and plugins',
  group: 'Operations',
  icon: PackageOpen,
  lead: 'Share reviewed skill instructions and plugin metadata with clients of one trusted project. The owner approves specific versions in this device’s encrypted profile.',
  sections: [
    {
      id: 'discover-packages',
      title: 'Discover packages',
      blocks: [
        'As owner, replace `p1` with your trusted project ID. The server looks one package directory below each supported location.',
        shell(call('extension.list', { projectId: 'p1' })),
        {
          caption: 'Supported project package locations',
          columns: ['Project directories', 'File inside each package'],
          rows: [
            ['.agents/skills, .lil-code/skills, .claude/skills, skills', 'SKILL.md'],
            ['.lil-code/plugins, plugins', 'plugin.json, .codex-plugin/plugin.json or .claude-plugin/plugin.json'],
          ],
        },
        'Each entry includes a relative `path`, a `digest` and an `enabled` flag. The list holds up to 64 entries. If `truncated` is true, the scan stopped early.',
      ],
    },
    {
      id: 'review-and-grant-access',
      title: 'Review and grant access',
      blocks: [
        'Inspect the project-relative manifest path from the list. This example uses a skill named `review`.',
        shell(call('extension.inspect', { projectId: 'p1', path: skillPath })),
        'Treat the text as untrusted. Read the skill instructions and tool requests, or review the plugin description and declared components. Only enable content you are willing to share with every client holding the project’s `extension` grant.',
        'As owner, replace `REVIEWED_DIGEST` with the digest of the version you inspected. Use a fresh request ID for each change.',
        shell(call('extension.enable', {
          requestId: 'extension-enable-1', projectId: 'p1', path: skillPath, digest: 'REVIEWED_DIGEST',
        })),
        'Issue a project-specific [client grant](/access) from a private owner session. Protect the returned token and save its client ID for revocation.',
        shell(call('client.issue', { requestId: 'extension-reader-1', projectId: 'p1', scopes: ['extension'] })),
        'The client can list and inspect approved versions and choose when to use the instructions. Enabling a package never inserts text into prompts, runs scripts or hooks, invokes a plugin, loads provider settings or grants [MCP tool access](/mcp).',
      ],
    },
    {
      id: 'revoke-access',
      title: 'Revoke access',
      blocks: [
        'An edit invalidates approval. Review again after changes or after binding the project to a different checkout. To withdraw an approval, use the original path. The owner’s `stale` list includes paths for missing or edited manifests.',
        shell(call('extension.revoke', { requestId: 'extension-revoke-1', projectId: 'p1', path: skillPath })),
      ],
    },
    {
      id: 'manifest-requirements',
      title: 'Check a missing package',
      blocks: [
        'Discovery skips unsupported and malformed packages. As owner, call `extension.inspect` on a recognized path to see the error. Each manifest can use up to 64 KiB. Symlinks in the path, files with multiple hard links and paths outside the supported layouts are rejected.',
        '**Skills** use the Agent Skills format. Include a nonempty Markdown body and up to 16 KiB of YAML frontmatter. The `name` must be a lowercase slug matching the package directory. Include a description and optionally `compatibility` and `allowed-tools`. External includes, duplicate keys, merge keys and aliases are rejected.',
        '**Plugins** need a JSON manifest with a name and optional description and version. The reader recognizes root, Codex and Claude manifests. It lists declarations such as commands, hooks and MCP mappings without following their paths or returning private settings.',
      ],
    },
  ],
}

export const integrations: Guide[] = [linux, mcp, extensions]
