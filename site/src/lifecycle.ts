import { Power } from 'lucide-react'
import { call, serviceExamples, shell } from './examples.ts'
import type { Guide } from './guides.ts'

export const lifecycle: Guide = {
  path: '/server-lifecycle',
  title: 'Server lifecycle',
  group: 'Server',
  icon: Power,
  lead: 'Closing a client leaves the server running. Reconnect to check a turn or answer a pending approval. Finish active work before replacing the server.',
  sections: [
    {
      id: 'installation',
      title: 'How you run Lil Code',
      blocks: [
        'The CLI and server share one executable. [Build or install it from source](/server#run-locally) to run your own server. Only one server can open a profile at a time.',
        {
          caption: 'Who manages the server on this computer',
          columns: ['Setup', 'Who runs the server'],
          rows: [
            ['Managed profile', 'Your launcher can find or start one background server per private profile.'],
            ['Foreground', 'You run lil-code serve in one terminal and connect from another.'],
            ['Linux service', 'systemd manages a separate installed copy. Updating the CLI leaves that copy in place.'],
            ['Client only', 'Connect to a server somebody else started. They control its lifetime and updates.'],
          ],
        },
        '**Choose the target first.** Use both `--profile` and `--instance` to [call](/server-lifecycle#service-api) or [stop](/server-lifecycle#safe-stop) a managed server. Leaving both flags off targets the [installed Linux service](/linux#operate).',
      ],
    },
    {
      id: 'discover',
      title: 'Discover a managed profile',
      blocks: [
        'Use an absolute path outside your projects. This example creates a disposable directory for the built-in `fake` agent. Keep the same path for the rest of the walkthrough. For persistent work or [other providers](#providers), choose a private folder outside temporary storage.',
        '`lil-code service discover` checks the profile without starting a server or creating files.',
        serviceExamples.discover,
        {
          caption: 'What to do with the state returned by service discover',
          columns: ['State', 'Next step'],
          rows: [
            ['vacant', 'No server is using the profile. It may still contain saved work.'],
            ['starting', 'Another launcher may be starting up. Check again shortly.'],
            ['ready', 'Use ensure with the control key to authenticate and reuse this instance.'],
            ['occupied', 'Another process has the profile open. Use its external session if you have access.'],
            ['stale', 'An old registration remains. Let ensure verify the profile is free and clean it up.'],
          ],
        },
        'A timeout or failed check doesn’t mean the profile is free. Check the connection, credentials and version, then discover again. Never remove a lock or stop a process based on a port or process ID.',
      ],
    },
    {
      id: 'ensure',
      title: 'Start or reuse with ensure',
      blocks: [
        'Run `lil-code service ensure --profile PATH` from a trusted launcher. Pipe one private JSON line to standard input. Send only `controlKey` to reuse a running instance. Add a separate `passphrase` to allow a start. Concurrent launchers with the same profile, key and launch options share one server.',
        'For `controlKey`, generate 32 random bytes once per profile. Save them as unpadded base64url (43 characters) in your secret store. Use a different [profile passphrase](/server#profile). Keep both values out of command arguments, environment variables, logs and displayed output.',
        'The Python examples share this `service` function. It passes credentials through a pipe and captures the response privately.',
        serviceExamples.ensure,
        'Call `ready = ensure(profile, key, passphrase)` to allow a launch or `ready = ensure(profile, key)` to reconnect only. On success, `state` is `ready` and `started` is `true` for a new launch or `false` for reuse.',
        'The result includes the loopback `url`, API `version` and `deviceId`. Save the `instanceId` with the profile path. It identifies this particular run of the server.',
      ],
    },
    {
      id: 'providers',
      title: 'Optional providers',
      blocks: [
        'When `lil-code service ensure --profile DIR` starts a server, it loads no external providers by default. For [agent accounts](/accounts#accounts-and-preferences), add `--codex PATH`, `--claude PATH` (Claude Code) or `--opencode PATH` (OpenCode v2). You can combine these flags.',
        'Use an absolute path to each trusted executable. You or root must own the file. Only the owner may have write access.',
        'Provider network access is off by default. Add `--provider-network` to let providers and their tools use the network, then [check agent readiness](/accounts#checking-agent-readiness). [Subscription project commands](/subscriptions#review) still run offline. For [GitHub pull requests](/project-tools#github-pull-requests), include both `--gh PATH` and `--provider-network`.',
        'For [device pairing](/pairing#pair-and-replicate), `--peer-bind ADDRESS:PORT` sets the peer address separately. The HTTP API stays on loopback.',
        '**To reconnect**, send the control key as usual. Omit all launch options to keep the current settings, or supply the full matching set. The server compares resolved paths, so changing a symbolic link’s target counts as a change.',
        'If you started with `--codex PATH --provider-network`, passing just `--codex PATH` returns `different launch options`. The server keeps running unchanged. To change settings, [stop the exact instance when idle](#safe-stop). Include the paths and network flag on every new launch that needs them.',
      ],
    },
    {
      id: 'service-api',
      title: 'Call the service API',
      blocks: [
        'Run `lil-code service api` with `--profile PATH` and `--instance ID` from [ensure](/server-lifecycle#ensure). The first private line contains only `controlKey`. With `call METHOD -`, send the API request on the next line. This example sends `{}` to `server.hello`.',
        serviceExamples.api,
        'Call `hello(profile, ready["instanceId"], key)` to check the server. This runs as the owner. Use [client.issue](/access) to give other clients limited tokens. Keep the control key in the launcher. A bearer token alone cannot stop the server.',
      ],
    },
    {
      id: 'external',
      title: 'Reuse an external server',
      blocks: [
        'For a [foreground server](/server#connect), use `lil-code service discover --external` or `lil-code service ensure --external`. Both check an existing session. Supply a trusted loopback `url`, a scoped `token` and the expected `deviceId` on one private line using the [service helper](/server-lifecycle#ensure).',
        serviceExamples.external,
        'The check verifies the device, HTTP v1, `thread.list` and `thread.read`. It can verify read access up front only when the server reports your [grant](/compatibility#discovery). The server still authorizes each call.',
        'On success, `state` is `external`. Continue with the original [HTTP session](/protocol). Both commands leave startup and shutdown to the existing owner.',
      ],
    },
    {
      id: 'update-during-a-turn',
      title: 'Update during a turn',
      blocks: [
        'Suppose an edit is waiting for approval when you want to update. Leave the server running and use the matching client to finish the turn. For a managed profile, call `ensure(profile, key)` and check that the `instanceId` still matches. With a [foreground connection](/server#connect), run these checks using your thread ID in place of `t1`.',
        shell('lil-code api call server.hello', call('thread.read', { threadId: 't1' })),
        'For a managed instance, use [service api](/server-lifecycle#service-api) to make the same calls. If the edit is still in `pending`, [review its details](/turns#approve-continue-or-stop) before answering. Approvals can expire while you’re away. If it’s gone, check the result. Don’t resend the original prompt.',
        'Wait until the server is idle before replacing it. [Check the client and server builds](/compatibility#versions) before sending more work.',
      ],
    },
    {
      id: 'safe-stop',
      title: 'Stop and restart safely',
      blocks: [
        '**Mac preview build 8.** If setup reports different provider settings or missing Project Coding support, use [Stop Local Server… in setup](/mac-preview#stop-local-server) when offered. The app checks ownership and saves open drafts.',
        '**Managed profile.** Stop only on an explicit request. Run `lil-code service stop` with `--profile PATH` and `--instance ID` for the original instance. Pipe a JSON line containing only `controlKey` using the [service helper](/server-lifecycle#ensure).',
        serviceExamples.stop,
        'The server rechecks its identity and refuses to stop while busy. If a new turn starts first, it keeps running. Wait for active turns, approvals and pairing to finish, or [cancel a turn](/turns#approve-continue-or-stop) deliberately. Close finished shells. Detaching from a [terminal](/terminal) leaves it running and blocks shutdown.',
        'A confirmed stop returns `state` set to `stopped`. The next launch gets a new `instanceId`, even when `deviceId` stays the same. If the ID changed, leave the replacement running. After a lost reply, [discover again](/server-lifecycle#discover).',
        '**Linux service.** A bare `lil-code service stop` stops the installed user service when idle. Use `lil-code service restart` to restart that copy or follow the [upgrade steps](/linux#upgrade-or-roll-back) to replace it.',
        '**In the foreground**, wait for work to finish before pressing **Control-C** in the server terminal. This stops the process even when busy. A system shutdown can also interrupt work.',
        'After a restart, reconnect with the current URL and credentials. The owner token changes. The server marks any local turn still active in the saved profile as `interrupted` and clears pending approvals. Check the thread and working files before starting another turn.',
      ],
    },
    {
      id: 'profile',
      title: 'What the profile keeps',
      blocks: [
        'Reopen the same profile with its passphrase to find saved projects and threads. Device identity keys, checkout paths and request receipts [stay local](/what-syncs). A live terminal cannot resume across a server restart.',
        '**“This profile uses an earlier data format.”** The development server refuses a profile created by preview build 8. Keep the profile and its lock in place. Reopen it with its original build. Try the development server with a [fresh test profile](/server#profile) and a disposable checkout.',
        'Back up important data after a clean stop. There’s no guaranteed upgrade, downgrade or migration path. Rolling back an executable leaves database changes in place.',
      ],
    },
    {
      id: 'mac-helper',
      title: 'Bundled Mac helper',
      blocks: [
        'The [Mac preview](/mac-preview#setup) includes its Rust server. For a [local build](/mac-preview#build), [bundle a separate helper in Dev](/mac-dev#build) from the same checkout. The apps have separate profiles. Windows in one app share a server. The [Mac app tour](/mac-app) and Pixelbook use sample data and skip startup.',
        'Closing a window or quitting Lil Code leaves the server running. An [update](/mac-preview#updates) can stop the specific server the app manages after it verifies that the server is idle. It leaves external and remote servers running.',
      ],
    },
  ],
}
