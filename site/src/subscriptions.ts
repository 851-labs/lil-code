import { UserRoundCheck } from 'lucide-react'
import { shell } from './examples.ts'
import type { Guide } from './guides.ts'

export const subscriptions: Guide = {
  path: '/subscriptions',
  title: 'Subscription access',
  group: 'Server',
  icon: UserRoundCheck,
  lead: 'Sign in through the provider’s command-line tool on the computer that runs your thread. Check that your plan and any organization policies allow the tool.',
  sections: [
    {
      id: 'project-access',
      title: 'Work in a trusted project',
      blocks: [
        'Sign in with [ChatGPT for Codex](/subscriptions#chatgpt) or [Claude.ai for Claude Code](/subscriptions#claude). Your plan covers subscription turns. A [Codex API account](/accounts#portable-key) uses separate billing.',
        '**Mac preview 0.1.0 (8).** In [Set Up Lil Code](/mac-preview#setup), choose **Project Coding** and the matching subscription. Start a new thread in a trusted project. An existing Local Chat stays isolated. [Local build 5](/subscriptions#build-five) supports subscription chat only.',
        '**Development builds.** [Choose a harness in the composer](/mac-dev#accounts) or connect with the [CLI](/accounts#using-a-local-sign-in). Codex and Claude Code share one [thread list](/mac-dev#threads). Choose [project access](/projects-and-threads#access) before sending.',
        {
          caption: 'What subscription project access allows',
          columns: ['Action', 'What happens'],
          rows: [
            ['Read files', 'The agent can list, search and read visible project text without asking each time. File contents can go to the provider.'],
            ['Edit a file', 'Review the full change. Each approval covers one new or updated text file in the selected checkout. A newer edit blocks a stale save.'],
            ['Run a command', 'Review each command. It runs offline in a temporary project copy. The output can reach the provider. Changes in that copy disappear.'],
          ],
        },
        'The sign-in stays with the isolated CLI. Lil Code handles [file and command requests](/subscriptions#review). Check plan limits and paid credits before sending.',
        '**Subscription checks.** We ran six turns with the signed [Mac 0.1.0 (8) helper](/mac-preview#build-eight). Codex and Claude Code each made an approved edit and ran an offline Node test. Neither wrote files after a denial or interruption. Each profile could read only its own project, and saved reviews matched after restart.',
      ],
    },
    {
      id: 'build-five',
      title: 'Local preview build 5',
      blocks: [
        'In Mac preview 0.1.0 build 5, ChatGPT and Claude.ai subscriptions support **Local Chat** only. Trusting a folder doesn’t give a chat access to its files.',
        {
          caption: 'Access and billing in the local Mac preview, build 5',
          columns: ['Mode', 'What happens'],
          rows: [
            ['Local Chat', 'Codex or Claude Code receives your messages in an empty folder. It can’t read your checkout or run commands. Usage counts toward your plan.'],
            ['Project Coding', 'Choose a Codex API account to work in a project. API usage is billed separately from ChatGPT.'],
          ],
        },
        'Check your plan’s usage limits and any paid credits before sending. To use an API key, [choose the account to bill](/mac-preview#add-codex-account) and start a new thread.',
      ],
    },
    {
      id: 'chatgpt',
      title: 'Sign in with ChatGPT',
      blocks: [
        'Install the native Codex CLI. Run `codex login` and choose **Sign in with ChatGPT**. Use `codex login status` to check the sign-in method.',
        'For project work, use a CLI that confirms support for [isolated dynamic tools](https://github.com/openai/codex/blob/rust-v0.179.0/codex-rs/app-server/README.md#isolated-dynamic-tools-experimental). This feature is experimental in Codex 0.179.0. A working chat alone can’t confirm project support. If the CLI can’t isolate the tools, update Codex before trying again.',
        'Lil Code requires the default private `~/.codex/auth.json` file. Only its owner should have access. A symlink, a different Codex home or a login kept only in Keychain won’t work. Check [OpenAI’s credential storage options](https://learn.chatgpt.com/docs/auth) and follow your organization’s policy.',
        'Choose **Codex · ChatGPT** in [Mac preview build 8](/mac-preview#setup), or **Codex** in build 5. For a development server, [bind the sign-in](/accounts#using-a-local-sign-in) with `agent` set to `codex`.',
      ],
    },
    {
      id: 'claude',
      title: 'Sign in with Claude.ai',
      blocks: [
        'Install the official Claude Code CLI. On macOS, use the signed native executable and unlock the login Keychain. On Linux, first set the [dedicated configuration directory](/linux#providers-and-pairing) as the service user.',
        'For project work, the CLI must support [restricted mode](https://code.claude.com/docs/en/cli-reference) and accept tools from Lil Code. The built-in shell and file tools stay disabled.',
        'Run `claude auth login --claudeai` and complete [Anthropic’s sign-in](https://code.claude.com/docs/en/authentication) in the browser. Check the account with `claude auth status --text`. A Console login uses API billing.',
        'Choose **Claude Code** in [Mac preview build 8](/mac-preview#setup). For a development server, [bind the sign-in](/accounts#using-a-local-sign-in) with `agent` set to `claude`. Use [your own account with the unmodified CLI](https://code.claude.com/docs/en/legal-and-compliance). Never paste session tokens into Lil Code.',
      ],
    },
    {
      id: 'execution-device',
      title: 'Which computer runs the turn?',
      blocks: [
        'If you ask a [paired Mac mini](/pairing#run-on-a-paired-machine) to run a turn from your laptop, the mini must be online and signed in. The turn uses the mini’s subscription and, for project work, its trusted checkout. Your laptop can review requests and receive the reply without receiving the login.',
        'The [account, thread and results sync](/what-syncs). The checkout and native sign-in stay on the computer running the provider. A [portable API key](/accounts#portable-key) goes to every current and future fully paired computer.',
      ],
    },
    {
      id: 'reconnect',
      title: 'Reconnect a sign-in',
      blocks: [
        'If [Mac preview build 8](/mac-preview#setup) asks you to update the server for Project Coding, an older server may still be running. [Restart it from setup](/mac-preview#stop-local-server) when idle. You can keep using the same subscription.',
        '**Claude Code shows you’re signed in.** If Lil Code still reports `reauth_required`, try a short text-only request in the official Claude Code CLI on the same computer. For example, ask “Reply with OK.” This uses your plan. Once it replies, start a new turn in Lil Code. This worked in our Mac test.',
        'If the error persists or your sign-in expired, sign in again through the same CLI on the computer running the thread. Confirm the intended account and [check readiness](/accounts#checking-agent-readiness) there. A binding follows the current CLI login, even if you switch users.',
        'An existing thread keeps its billing method. To switch accounts, start a new thread. On the development server, you can [change access between turns](/protocol#start-a-thread) in the same project. Check the last reply before [retrying a message](/compatibility#retry).',
      ],
    },
    {
      id: 'client-checks',
      title: 'Use a subscription in a development client',
      blocks: [
        'As owner, [bind the subscription](/accounts#using-a-local-sign-in) where the turn runs. An issued client token can’t spend a subscription or approve its actions. Check for `conversationAccess` and inspect both methods before sending.',
        shell('lil-code api call server.hello', 'lil-code api describe thread.start --json', 'lil-code api describe turn.start --json'),
        'Choose one example. Replace `a1` with your bound account ID and use a fresh request ID. Pass the JSON to `lil-code api call thread.start -` on standard input. **Sending a prompt uses your plan.** For an offline exercise, use the [test agent](/cli#account).',
        '**Chat without a folder.** The account chooses the agent. No project or file access is needed.',
        {
          language: 'JSON',
          code: JSON.stringify({
            requestId: 'start-chat', accountId: 'a1', access: 'none',
            prompt: 'Explain what a Git worktree is.',
          }, null, 2),
        },
        '**Read a project.** [Register a trusted project](/cli#register) first. Replace `p1` with its ID. Check the folder and commit before sending. This example reads a separate worktree without allowing edits or commands.',
        {
          language: 'JSON',
          code: JSON.stringify({
            requestId: 'start-project', accountId: 'a1', projectId: 'p1',
            location: { kind: 'newWorktree', base: 'HEAD' }, access: 'read',
            prompt: 'Find the first command in the README and explain it.',
          }, null, 2),
        },
        'Save the returned `threadId` and `turnId`. To request a change, [send a follow-up](/protocol#start-a-thread) with `edit` in that project. For a [paired computer](/pairing#run-on-a-paired-machine), check both servers and add the destination’s `ownerId`. If the request fails, keep the draft and account choice. Never switch to a key or drop the permission to make a retry succeed.',
      ],
    },
    {
      id: 'review',
      title: 'Review changes and tests',
      blocks: [
        'Check pending actions in `thread.read`. Review the path and contents of a `fileChange` or the exact `command`. [Approve once or decline](/turns#approve-continue-or-stop) each request. If a file changed while you were reviewing it, ask the agent to read it again.',
        'If an edit leaves the text unchanged, Lil Code skips the write and the approval prompt. It rejects paths and commands with line breaks, control characters or hidden formatting before review.',
        'For a command, `cwd` identifies the source checkout. Look for `isolatedCopy: true` and `network: false`. Check [what’s in the test copy](/subscriptions#offline-tests) before relying on the result.',
        'If the controlling device is revoked or the account is disconnected in Lil Code, the project turn is interrupted. Pending approvals disappear. Refresh the thread before deciding what to do next.',
        'Check the [saved patch](/project-tools#review-a-saved-patch) after the turn. Stopping a turn leaves earlier saves in place. If a reply is lost, [check before retrying](/compatibility#retry).',
        'Continue with `turn.start` or `remote.turn.start` using the thread ID. Project follow-ups include text from up to 32 completed turns in this branch, limited to 96 KiB of history. Restate important details from older messages.',
      ],
    },
    {
      id: 'offline-tests',
      title: 'What an offline test can use',
      blocks: [
        'Each approved command runs in a fresh copy. Use a system-installed runner such as `node --test` or a project script such as `./check`. Text scripts keep the owner’s execute permission. A New Worktree needs its own installed dependencies.',
        'Lil Code prepares the copy before asking for approval. It discards the copy when the command finishes or if you decline or cancel. After a crash, Lil Code checks for abandoned copies the next time the [server profile](/server-lifecycle#profile) unlocks.',
        {
          caption: 'Limits for subscription project commands',
          columns: ['Item', 'Limit'],
          rows: [
            ['Project files', 'Visible UTF-8 text and PNG, JPEG, GIF or WebP images up to 256 KiB each. The copy allows 8,192 entries and 32 MiB.'],
            ['Installed packages', 'In node_modules, regular .js, .cjs, .mjs and .json files up to 2 MiB each. Packages share a separate limit of 8,192 entries and 16 MiB.'],
            ['Paths', 'Up to 16 parts and 1,024 bytes per relative path. Hidden and protected files, links, Git metadata, target and __pycache__ stay out.'],
            ['Command', 'One line of up to 4,096 bytes. The command times out after 120 seconds. Standard output and standard error are each limited to 32 KiB.'],
          ],
        },
        'If the project exceeds its limit, the command can’t start. If installed packages exceed their limit, the command runs without them. Native add-ons and linked executables are excluded. A test that needs these files or network access may need to run separately in a trusted environment.',
        'In the command result, `sources` reports `files`, `bytes`, `dependencyFiles` and `omittedEntries`. A skipped directory counts once. These counts appear after the command runs.',
      ],
    },
  ],
}
