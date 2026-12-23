import { Fingerprint, KeyRound, Network, Server } from 'lucide-react'
import { call, examples, shell } from './examples.ts'
import type { Guide } from './guides.ts'

export const server: Guide = {
  path: '/server',
  title: 'Run the server',
  group: 'Server',
  badge: 'Development build',
  icon: Server,
  lead: 'Run the Rust server in one terminal and connect from another. The built-in test agent works without a provider account, a subscription or the Mac app.',
  sections: [
    {
      id: 'run-locally',
      title: 'Build from source',
      blocks: [
        'Start at the root of the [Lil Code repository](https://github.com/851-labs/lil-code). Install a recent stable Rust toolchain, a C compiler, OpenSSL development libraries and Git. These commands build the server and CLI as one executable.',
        examples.build,
        'This changes the search path in the current shell only. To install the executable for your user account, run the following optional command from `server/`.',
        shell('cargo install --locked --path crates/cli'),
        'The steps below run a foreground server. A client launcher can [find or start a managed profile](/server-lifecycle#discover). To start automatically on Linux, use the [Linux service](/linux).',
      ],
    },
    {
      id: 'profile',
      title: 'Start with a fresh profile',
      blocks: [
        'This example uses `mktemp` to create a private test profile. Check that your temporary directory is outside all projects. Keep real accounts and important work out of this profile. Never pair it with your everyday devices.',
        examples.serve,
        'Enter a strong passphrase of at least 12 UTF-8 bytes at the prompt. Keep it private. You need the same passphrase after a restart and there is no reset service.',
        'Every run of the block creates a new profile. The system can remove temporary directories. For work you want to keep, choose a separate private folder outside all projects. An existing folder must belong to you and have mode `0700`. Only one process can open a profile at a time.',
        '**Changing builds?** Use a fresh test profile. The [API and database schema](/compatibility) can change. Never point a development server at the Mac preview’s data.',
        'The server prints its loopback URL and a private owner token in the terminal. Leave it running. SQLCipher encrypts the profile database. Checkouts and provider session files live outside that database.',
        'If you intend to [pair two computers](/pairing), choose the peer address on the first start. The HTTP API always listens on `127.0.0.1`.',
      ],
    },
    {
      id: 'connect',
      title: 'Connect the CLI',
      blocks: [
        'In a second private Bash or Zsh terminal, start at the repository root. Copy the block, then enter the URL and token at the prompts. The token stays out of shell history. Keep this shell private because child processes can inherit its environment.',
        shell('export PATH="$PWD/server/target/debug:$PATH"', examples.inspect.code),
        'Look for `version: 1` and the `sse` capability. The CLI connects only to loopback, ignores HTTP proxies and refuses redirects. Use the [CLI walkthrough](/cli#account) to try the test agent before adding a project.',
        'For another app, issue a [limited client token](/access). A launcher can check an [existing external session](/server-lifecycle#external) or start a foreground process with `serve --profile PATH --port 0 --passphrase-stdin --print-token`. Write a single passphrase line to private stdin and read one JSON line with `url` and `token` from private stdout. Keep both pipes out of logs.',
      ],
    },
    {
      id: 'restart',
      title: 'Stop and reconnect',
      blocks: [
        'Closing a client leaves the server and its work running. Use `unset LIL_CODE_TOKEN LIL_CODE_URL` in the client shell when finished. Wait for active work to finish before pressing **Control-C** in the server terminal. See [Server lifecycle](/server-lifecycle) for safe updates.',
        'To reopen the test profile with the same build, run `lil-code serve --profile "$profile"` in the original server shell while the directory still exists. Enter the original passphrase. Reconnect with the new URL and owner token. The port may change and the owner token rotates on every start. Issued client tokens survive on this device until revoked.',
        'On startup the server marks unfinished local turns as `interrupted` and drops pending approvals. Read the latest thread before deciding whether to retry. The server never resends the original prompt automatically.',
      ],
    },
  ],
}

export const access: Guide = {
  path: '/access',
  title: 'Client access',
  group: 'Developers',
  badge: 'Development build',
  icon: KeyRound,
  lead: 'Give each client its own token with just the permissions it needs. A reader for one project can follow threads without permission to start work or see other projects.',
  sections: [
    {
      id: 'issue',
      title: 'Issue a project token',
      blocks: [
        'In the [owner terminal](/server#connect), replace `p1` with a real ID from `project.list`. Choose a fresh `requestId`. The server returns a `clientId` for revocation and a secret `token` for the client.',
        shell(call('client.issue', { requestId: 'issue-project', projectId: 'p1', scopes: ['read'] })),
        'Pass only the new token through a private prompt or pipe. Keep it out of command arguments, configuration in Git and logs. If [advertised by the server](/compatibility#discovery), run `lil-code api call client.current` with that token to verify the scopes, project and account restrictions. The response omits the token.',
        'The token works only on the issuing device, including after restart. It never adds a paired computer. Use [pairing](/pairing) only when the other computer can be trusted with all shared data.',
      ],
    },
    {
      id: 'sidebar',
      title: 'Limit a read-only sidebar',
      blocks: [
        'A `read` token can reveal full messages and tool results. Decide whose conversations the client should see before you call `client.issue`.',
        {
          caption: 'Which conversations a read token can open',
          columns: ['Filters on the token', 'Visible history'],
          rows: [
            ['accountId', 'Only this account’s chats without a project.'],
            ['accountId and projectId', 'Only this account’s threads in this project.'],
            ['projectId', 'Every account’s threads in this project.'],
            ['No filters', 'The whole profile, including chats without a project.'],
          ],
        },
        'For example, replace `acct1` with an ID from `account.list` in the owner terminal. This client can follow that account’s chats without a project.',
        shell(call('client.issue', { requestId: 'read-chats', scopes: ['read'], accountId: 'acct1' })),
        'To give a different client access to just one project for that account, include both IDs. Replace `p1` with the project ID.',
        shell(call('client.issue', { requestId: 'read-project-chats', scopes: ['read'], accountId: 'acct1', projectId: 'p1' })),
        'Only unfiltered readers can list accounts, read preferences or read shared section names and positions with `sidebar.read`. An account filter also limits attachments to uploads by that client or files referenced in a visible conversation. Knowing a file ID is insufficient.',
        'Check `client.current` with the new token before you [load the sidebar](/protocol#workspace). If an older server rejects the grant, keep the filters and update the server. Never add `run` to make a reader work.',
      ],
    },
    {
      id: 'client-grants',
      title: 'Choose the smallest grant',
      blocks: [
        {
          caption: 'Permissions for API clients',
          columns: ['Grant', 'What the client can do'],
          rows: [
            ['discover', 'Any authenticated client can inspect its grant, API version, methods and schemas.'],
            ['read', 'Read accessible projects, threads, actions, agents, patches, attachments and events. Global account metadata and preferences need unrestricted read.'],
            ['organize', 'Include read. Rename, pin or archive conversations within the grant. Only unfiltered organizers can move them between sections or edit shared groups.'],
            ['run', 'Start and stop turns, upload files, queue prompts, steer and answer questions. Named accounts have additional restrictions.'],
            ['approve', 'Answer one pending action on the execution owner. Include read to inspect it. Subscription actions require owner or full paired access.'],
            ['fileRead', 'List, search, read and watch files in one trusted project.'],
            ['fileWrite', 'Replace an existing file at a known version in one trusted project. Include fileRead to open it.'],
            ['git', 'Inspect and change branches or the index, commit, restore files and remove managed worktrees in one trusted project.'],
            ['terminal', 'Run arbitrary commands as the host user, even outside the project. Requires a trusted project and allowHostShell set to true.'],
            ['mcp', 'Call every approved tool in one trusted project.'],
            ['extension', 'Read approved skill instructions and plugin metadata in one trusted project.'],
            ['admin', 'Owner only. Manage grants, registration, trust, accounts, preferences, tasks and membership. Clients cannot receive this scope.'],
          ],
        },
        'The [method reference](/api) shows the base grant for each method. Discovery never grants permission to execute one. `discover` is automatic. Choose explicit scopes such as `read` when issuing a token.',
        '**Development builds.** A client’s grants and a turn’s [project access](/projects-and-threads#access) are separate. A token with `read` can read permitted history. It doesn’t let the agent open files.',
        'With an `accountId`, request `read` alone, `read` with `organize`, or include `run`. To run turns with a named account, the client needs that account’s ID on its grant. The same [project restrictions](/access#sidebar) apply.',
        'For API-key turns with file access, add `fileRead` for a read turn or both `fileRead` and `fileWrite` for an edit turn. Issued tokens can’t change an existing thread’s access, spend a subscription or send remote commands.',
      ],
    },
    {
      id: 'revoke',
      title: 'Revoke a client',
      blocks: [
        'In the owner terminal, replace `c1` with the saved client ID. Use a new request ID for each revocation.',
        shell(call('client.revoke', { requestId: 'revoke-project', clientId: 'c1' })),
        'The stream closes and future calls with that token return HTTP 401. Check any work already running and explicitly cancel it if needed. Revocation closes affected [terminals](/terminal). Changing the project binding or trust also revokes tokens with checkout access.',
      ],
    },
  ],
}

export const accounts: Guide = {
  path: '/accounts',
  title: 'Agent accounts',
  group: 'Server',
  badge: 'Development build',
  icon: Fingerprint,
  lead: 'Save an account once and reuse it across projects. The computer running the turn needs its own working sign-in or a supported API key.',
  sections: [
    {
      id: 'accounts-and-preferences',
      title: 'Choose an agent',
      blocks: [
        'A harness is the tool that runs your conversation, such as Codex or Claude Code. The API calls it an `agent`. [Choose an account in Lil Code Dev](/mac-dev#accounts) or run these checks in an [owner terminal](/server#connect).',
        shell(call('agent.list'), call('account.list')),
        '`agent.list` reports the server’s configured tools. It doesn’t search your disk. Lil Code Dev can find a tool on your Mac that the running server hasn’t been configured to use.',
        '`account.list` shows saved accounts and each one’s `credentialStatus` on this computer. Neither list tests a login. A fresh profile can have tools and no accounts.',
        'Match the `agent` and `auth` before reusing an `accountId`. A [local subscription](/accounts#using-a-local-sign-in) and a [separately billed API key](/accounts#portable-key) use different accounts. Existing threads keep their original agent and billing method.',
      ],
    },
    {
      id: 'storage',
      title: 'Where account data lives',
      blocks: [
        'The server stores account records in its encrypted profile database. [Fully paired computers](/what-syncs) receive existing and future accounts over a direct, encrypted connection.',
        {
          caption: 'Account storage and device pairing',
          columns: ['Item', 'Where it lives'],
          rows: [
            ['Account details', 'The ID, name, agent and billing method sync to every full member. Each computer reports its own credential status.'],
            ['Portable API key', 'Stored separately from the name in the encrypted database. It syncs with the group. Account lists and save replies omit the key.'],
            ['Subscription sign-in', 'Codex uses its private login file. Claude Code uses the Mac login Keychain or a dedicated directory on Linux. These logins stay on that computer.'],
            ['Device binding', 'The local server profile records which account uses each provider’s current sign-in. This link stays on the device.'],
            ['Mac app settings', 'The app keeps local account choices, tool paths and folder selections in Application Support.'],
            ['Mac app access', 'The login Keychain holds the local server passphrase, control key and client tokens. These stay on this Mac.'],
          ],
        },
        'For example, a paired Mac mini can list your ChatGPT account while showing `reauthenticationRequired`. To run a turn there, [sign in and bind that account](/accounts#using-a-local-sign-in) on the mini. A [remote turn](/pairing#run-on-a-paired-machine) uses the destination’s login.',
        '[Find the account files on your Mac](/mac-dev#account-files) for the signed preview, a regular Dev build or an isolated copy.',
      ],
    },
    {
      id: 'providers',
      title: 'Configure a provider',
      blocks: [
        'The [test agent](/cli#account) runs without a key. For providers, give `serve` the trusted absolute path to each native executable and enable `--provider-network`. Provider tools can use the network, while [subscription project commands](/subscriptions#review) run offline. Real turns can incur charges.',
        {
          caption: 'Supported provider authentication',
          columns: ['Agent', 'Authentication and capabilities'],
          rows: [
            ['Codex', 'Portable OpenAI API key or a local ChatGPT login. The local login supports text and model-dependent inline images.'],
            ['OpenCode v2', 'Use --opencode with the native executable and a separate OpenAI API account. Choose an openai/<id> model the tool advertises at startup.'],
            ['Claude Code', 'Local Claude.ai login with the signed native CLI and an unlocked Keychain on macOS, or a separate sign-in on Linux.'],
            ['Gemini CLI and Antigravity', 'Each needs its own API account with a Gemini key and an explicit model. Local text chats only, without a project or tools.'],
          ],
        },
        'Gemini CLI and Antigravity appear in `agent.list` only when configured with `--gemini` or `--antigravity`. Both require explicit `auth` set to `apiKey`. Antigravity can also request a title, which may cost extra.',
        'Providers require a working sandbox. Linux uses Bubblewrap with unprivileged user namespaces. You can use [files and Git](/project-tools) or a [terminal](/terminal) with the right Lil Code permissions, independently of any model API key.',
        'A [turn’s access](/projects-and-threads#access) controls whether the provider can work in the checkout. Tools may inherit the OpenAI key in OpenCode. Its adapter disables project configuration and the title agent and declines persistent grants or ambiguous edits. No worker receives the owner token or device identity keys.',
      ],
    },
    {
      id: 'portable-key',
      title: 'Save or rotate a portable key',
      blocks: [
        '**Every fully paired computer receives portable keys**, including accounts added later. Use a key authorized on all those devices. Check membership with `device.list` before adding one.',
        'API use is billed separately from a subscription. In [Mac preview build 8](/mac-preview#add-codex-account), add a Codex API account during Project Coding setup. For the development CLI, choose `auth` set to `apiKey`. Only send a `credential` when supplying a key.',
        'Send a JSON object to `lil-code api call account.save -` through private stdin. Keep the key out of shell history, arguments and logs. This example shows the input shape only.',
        { language: 'JSON', code: JSON.stringify({ requestId: 'save-key', name: 'Work', agent: 'codex', auth: 'apiKey', credential: 'EXAMPLE_ONLY' }, null, 2) },
        'Save the returned `accountId`. To rename the account or rotate the key, send that ID, the same agent and auth, the desired name and a fresh request ID. Omit `credential` to keep the key. `account.list` returns metadata and status only. A configured key can still fail at runtime.',
        'Use `clearCredential: true` with `account.save` to clear a portable key as devices sync. `account.remove` retires the account ID permanently. Create a new account to reconnect. Rotate an exposed key with the provider separately.',
      ],
    },
    {
      id: 'using-a-local-sign-in',
      title: 'Use a local sign-in',
      blocks: [
        'On the computer that runs the turn, sign in with [ChatGPT](/subscriptions#chatgpt) or [Claude.ai](/subscriptions#claude). For Codex, start the server with `--codex /absolute/path/to/codex --provider-network`. For Claude Code, use `--claude /absolute/path/to/claude --provider-network` and set `agent` to `claude` in both calls below that name the agent.',
        'As owner, create the subscription account only if it’s missing. Use `auth` set to `subscription` and omit `credential`.',
        shell(call('account.save', { requestId: 'new-login', name: 'Personal', agent: 'codex', auth: 'subscription' })),
        'Replace `a1` with the account ID. Bind it to the local CLI sign-in on this computer, then check readiness. Binding alone doesn’t verify the login or send a prompt.',
        shell(call('account.bind', { requestId: 'bind-login', accountId: 'a1', connected: true }), call('agent.inspect', { agent: 'codex', accountId: 'a1' })),
        'A `localLogin` status means the binding exists. Look for both `ready: true` and `status: "ready"` in the [inspection result](/accounts#checking-agent-readiness) before [starting a thread](/subscriptions#client-checks). Check the current user in the provider CLI if you switch logins.',
        'Only one subscription per provider can be bound in a profile at a time. If you see `login_in_use`, check the existing binding before changing it. Codex and Claude Code can each have a binding.',
        'After the last turn, setting `connected` to `false` disconnects just this profile. The provider CLI stays signed in.',
        shell(call('account.bind', { requestId: 'disconnect-login', accountId: 'a1', connected: false })),
      ],
    },
    {
      id: 'checking-agent-readiness',
      title: 'Check agent readiness',
      blocks: [
        'Only the owner can call `agent.inspect`. Without `accountId` it checks the program. With a [bound subscription](/accounts#using-a-local-sign-in), it may contact the provider. It never starts a model turn.',
        shell(call('agent.inspect', { agent: 'codex' })),
        '**What the server checks.** Codex must report a ChatGPT sign-in and return its model list. Claude Code must report a signed-in Claude.ai session. The server rechecks the local binding before returning success. The provider can still reject a later turn.',
        {
          caption: 'Interpreting an agent inspection',
          columns: ['Result', 'What it means'],
          rows: [
            ['available', 'The configured tool passed the version check or the agent is built in. Check ready and status separately.'],
            ['accountRequired', 'Choose an account and include its ID to check a subscription.'],
            ['ready', 'The native login check passed or the agent is built in.'],
            ['keyConfigured', 'A portable key is present but untested. Ready stays false.'],
            ['reauthenticationRequired', 'Check the sign-in and binding on this device. For an API account, check whether the key is missing.'],
            ['credentialConflict', 'Stop and check the account’s billing method, key and local binding. Never switch billing automatically.'],
            ['networkDisabled', 'Check the provider network flag.'],
            ['notConfigured or invalidExecutable', 'Check the trusted absolute executable path.'],
            ['unsupportedPlatform', 'Choose a supported operating system and sign-in method.'],
            ['timedOut or probeFailed', 'Check the local CLI and sandbox before trying again.'],
          ],
        },
        'Use `models[].id` for the model and choose an optional `effort` from the model’s `reasoningEfforts` or `cliReasoningEfforts`. Effort persists across turns. Check `inputModalities` before sending images. Claude aliases may be incomplete. Key-backed Codex and OpenCode probes supply no model catalog, quota or usage.',
        'For a sign-in check, leave usage off. To ask for limits and token usage separately, replace `a1` with a bound Codex subscription account ID.',
        shell(call('agent.inspect', { agent: 'codex', accountId: 'a1', includeUsage: true })),
        'An empty `limits` array or missing `usage` means there’s no estimate available. Quota windows report `usedPercent` and optional `resetsAt` in Unix seconds. For `reauth_required`, renew the sign-in with the provider or supply an authorized replacement key.',
      ],
    },
    {
      id: 'preferences',
      title: 'Set shared defaults',
      blocks: [
        'Inspect `preferences.read` for `theme`, `defaultAgent`, `defaultModel`, `defaultAccountId` and `shortcuts`. If the owner or a fully paired device omits both `agent` and `accountId`, a [new thread](/protocol#start-a-thread) can use a default subscription.',
        '**API billing requires an explicit choice.** If the default uses an API key, `thread.start` and `remote.thread.start` return `invalid_params` instead of spending against it. Show the billing method and send the chosen `accountId`. Changing a default leaves existing threads on their original account.',
        shell(call('preferences.read'), call('preferences.set', { requestId: 'theme-dark', key: 'theme', value: 'dark' })),
        'Themes are `system`, `light` and `dark`. Use individual keys such as `shortcut.stop` to change a shortcut. Send `null` as the value with a new request ID to reset a preference.',
      ],
    },
  ],
}

export const pairing: Guide = {
  path: '/pairing',
  title: 'Pair devices',
  group: 'Server',
  icon: Network,
  lead: 'Pair two computers you control to exchange projects, history and supported accounts directly. A paired machine can use shared credentials and start work on its peers.',
  sections: [
    {
      id: 'pair-and-replicate',
      title: 'Prepare both computers',
      blocks: [
        '**Pair only fully trusted devices.** Each member automatically receives existing and future accounts, portable keys, attachments and shared history. If another app needs access to only one project, use a [client grant](/access) instead.',
        'To test pairing, use matching development builds and a [fresh test profile](/server#profile) on each computer. Pair only the two test profiles. For lasting use, choose separate private folders outside temporary storage. The joining profile must be new.',
        'Choose a stable unicast IPv4 address on a private network and a UDP port reachable from the other device. Substitute each computer’s address for `192.168.1.20` in its terminal.',
        examples.servePeer,
        'The authenticated, encrypted QUIC connection is separate from HTTP. Keep HTTP on loopback. Without `--peer-bind` the peer address also defaults to loopback. The profile remembers its peer address. A quick restart retries a busy port briefly and fails if it remains busy. Use `--offline` to unlock an initialized profile without a peer listener.',
      ],
    },
    {
      id: 'invite',
      title: 'Invite the second device',
      blocks: [
        'Connect an owner terminal to each local server. On the founding device, create a single-use invitation. The QR image and code contain the same private information. The latest invitation replaces earlier ones and expires in five minutes.',
        shell('lil-code pair invite'),
        'On the joining computer, run the next command and paste the code at the hidden prompt. Check the membership on both computers. Each has its own identity key.',
        shell('lil-code pair join', 'lil-code api call device.list'),
        'The invitation pins the founder’s identity. A private launcher can use `pair invite --code-only` and `pair join --code-stdin`, or call `device.invite` and `device.join`. Never put the code in arguments, shared screenshots or logs. A Linux service uses `lil-code service pair` and `lil-code service api`.',
        'A group supports 64 active members. Only the founder can change membership. The `lastSync` time is local to each computer and updates at most once every 30 seconds.',
      ],
    },
    {
      id: 'bind',
      title: 'Connect a local checkout',
      blocks: [
        'Check [what syncs](/what-syncs) before looking for a repository. A new device can read synced threads without a checkout. To start new local work, get a separate copy of the repository, inspect it, and bind its absolute path on that computer. Replace the sample project ID, path and request ID.',
        shell(call('project.list'), call('project.bind', { requestId: 'bind-project', projectId: 'p1', path: '/tmp/demo', trusted: true })),
        'A local binding never moves existing work. Each thread keeps its original execution owner. Native provider logins, trust decisions, client tokens, process state and identity keys stay on their own computers. Transcripts and patches may still mention paths or contain private text.',
      ],
    },
    {
      id: 'run-on-a-paired-machine',
      title: 'Run on a paired machine',
      blocks: [
        '**Development builds.** Only a local owner can send remote commands. Both servers must be connected and support `remoteCommands` and `conversationAccess`. A full member can use the destination’s [subscription](/subscriptions#client-checks) or spend a shared account’s budget there.',
        'For file access, check the trusted project folder on the destination. A project ID identifies the project across devices, but local paths can differ. If you see `reauth_required`, reconnect the account on the destination.',
        'Replace `device-b` with the destination’s `deviceId` from `device.list` and `acct1` with a synced [test account ID](/cli#account). This turn needs no project.',
        shell(call('remote.thread.start', { ownerId: 'device-b', requestId: 'remote-start', accountId: 'acct1', access: 'none', prompt: 'hello' })),
        'A receipt can arrive before the history. Follow `thread.read` and the [event stream](/protocol#events) on the controlling computer. Wait for completion. Substitute the thread ID for `t1` and the last turn ID for `u1`. To stop the follow-up, supply the new turn ID in place of `u2`.',
        shell(call('remote.turn.start', { ownerId: 'device-b', requestId: 'remote-follow', threadId: 't1', expectedHeadTurnId: 'u1', access: 'none', prompt: 'wait' })),
        shell(call('remote.turn.cancel', { ownerId: 'device-b', requestId: 'remote-stop', threadId: 't1', turnId: 'u2' })),
        'Commands never wait in a delivery queue for an offline or [incompatible peer](/compatibility#device-and-profile-versions). If a reply is lost, the turn may have run. Check the thread before retrying from the same controller with identical parameters and request ID. For `stale_group` wait for membership to converge. Resolve `queue_paused` on the execution owner. Imported history and single-turn children cannot take follow-ups.',
        'For a thread in a project, both remote start methods accept `attachmentIds`. Files must belong to that project and reach the owner first. For a known file returning `not_found`, wait for sync and retry the same request. Files from another project return `forbidden`.',
      ],
    },
    {
      id: 'respond-on-another-device',
      title: 'Review a remote approval',
      blocks: [
        'A synced thread may show `waiting` without a pending action. Ask the live owner for the current details. This reveals the working directory and exact action to the controlling member.',
        shell(call('remote.approval.list', { ownerId: 'device-b', threadId: 't1' })),
        'Show the target device, action, choices and expiry. Ask for an explicit decision. Substitute all IDs from the live response. The example declines one request. Use `allowOnce` only for the exact action the user approved.',
        shell(call('remote.approval.respond', { ownerId: 'device-b', requestId: 'remote-answer', threadId: 't1', turnId: 'u1', approvalId: 'a1', decision: 'deny' })),
        'After cancellation, expiry, a roster change or a stale decision, get a fresh list. A disconnect leaves the decision on the owner.',
      ],
    },
    {
      id: 'revoke',
      title: 'Remove a device',
      blocks: [
        'On the founder, review `device.list` and use `device.revoke` with the exact `deviceId` and a new `requestId`. Revocation takes effect when a peer learns the new roster. It cannot erase existing copies. Rotate any exposed provider keys separately.',
        'Forwarded changes retain their original signatures. Edits to different keys merge independently. For the same key, the larger logical clock wins, with writer ID breaking ties. Deleting an account overrides concurrent renames or key rotations. History from a removed writer requires a founder signature for the retained version.',
        'History remains available offline through the last exchange. The group does not provide a backup. Keep a separate copy of anything you need to recover.',
      ],
    },
  ],
}
