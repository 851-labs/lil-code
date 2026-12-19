import { UserRoundCheck } from 'lucide-react'
import { shell } from './examples.ts'
import type { Guide } from './guides.ts'

export const subscriptions: Guide = {
  path: '/subscriptions',
  title: 'Subscription access',
  group: 'Server',
  icon: UserRoundCheck,
  lead: 'Sign in through the provider’s own command-line tool on the computer that runs your thread. Your plan and workspace must allow that tool.',
  sections: [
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
        'Lil Code requires the default private `~/.codex/auth.json` file. Only its owner should have access. A symlink, a different Codex home or a login kept only in Keychain won’t work. Check [OpenAI’s credential storage options](https://learn.chatgpt.com/docs/auth) and follow your workspace policy.',
        'Choose **Codex** in [Mac setup](/mac-preview#setup). For a standalone server, [bind the sign-in](/accounts#using-a-local-sign-in) with `agent` set to `codex`.',
      ],
    },
    {
      id: 'claude',
      title: 'Sign in with Claude.ai',
      blocks: [
        'Install the official Claude Code CLI. On macOS, use the signed native executable and unlock the login Keychain. On Linux, first set the [dedicated configuration directory](/linux#providers-and-pairing) as the service user.',
        'Run `claude auth login --claudeai` and complete [Anthropic’s sign-in](https://code.claude.com/docs/en/authentication) in the browser. Check the account with `claude auth status --text`. A Console login uses API billing.',
        'Choose **Claude Code** in [Mac setup](/mac-preview#setup). For a standalone server, [bind the sign-in](/accounts#using-a-local-sign-in) with `agent` set to `claude`. Use [your own account with the unmodified CLI](https://code.claude.com/docs/en/legal-and-compliance). Never paste session tokens into Lil Code.',
      ],
    },
    {
      id: 'execution-device',
      title: 'Which computer runs the turn?',
      blocks: [
        'If you ask a [paired Mac mini](/pairing#run-on-a-paired-machine) to run a chat turn from your laptop, the mini must be online and signed in. The turn uses the mini’s subscription. The laptop can receive the reply without receiving the login.',
        'The [account, thread and results sync](/what-syncs). The checkout and native sign-in stay on the computer running the provider. A [portable API key](/accounts#portable-key) goes to every current and future fully paired computer.',
      ],
    },
    {
      id: 'reconnect',
      title: 'Reconnect a sign-in',
      blocks: [
        'If the server reports `reauth_required`, sign in again through the same CLI on the computer running the thread. Confirm the intended account and [check readiness](/accounts#checking-agent-readiness) there. A binding follows the current CLI login, even if you switch users.',
        'An existing thread keeps its sign-in method. To change access or billing, start a new thread and choose the account explicitly. Check the last reply before [retrying a message](/mac-preview#relaunch).',
      ],
    },
    {
      id: 'client-checks',
      title: 'Request a subscription in a client',
      blocks: [
        'As owner, [bind the sign-in](/accounts#using-a-local-sign-in) on the computer running the turn. An issued client token can’t use a subscription, even with a `run` grant for that account.',
        'Check the running server before sending a prompt. These commands only inspect support.',
        shell('lil-code api call server.hello', 'lil-code api describe thread.start --json'),
        'Look for `subscriptionMode` in the input schema. Set it to `chat` for read-only Local Chat. Include the matching `agent` and `accountId` so a missing sign-in stops the request. This example shows the request body only. Sending it uses your plan.',
        {
          language: 'JSON',
          code: JSON.stringify({
            requestId: 'start-chat', projectId: 'p1', agent: 'codex', accountId: 'a1',
            subscriptionMode: 'chat', location: { kind: 'local' }, access: 'read',
            prompt: 'Explain what a Git worktree is.',
          }, null, 2),
        },
        'A server can recognize `project` and still reject it. Keep project coding disabled unless the execution computer lists `codexSubscriptionProjects` or `claudeSubscriptionProjects` for the chosen agent in `server.hello` capabilities.',
        'For a [paired computer](/pairing#run-on-a-paired-machine), also check `remote.thread.start` on the controller and add the destination’s `ownerId`. If either side lacks support, keep the draft. Never retry by removing `subscriptionMode`. Older requests that omit it keep their original behavior.',
        'Continue with `turn.start` or `remote.turn.start` using the thread ID. The sign-in method belongs to the thread.',
      ],
    },
  ],
}
