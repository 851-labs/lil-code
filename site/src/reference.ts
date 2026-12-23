import { BookMarked } from 'lucide-react'
import type { Guide } from './guides.ts'
import catalog from './methods.json' with { type: 'json' }

export type Method = typeof catalog[number]
export function methodId(name: string) {
  return name.replaceAll('.', '-')
}

function group(id: string, title: string, prefixes: string[], guide: string) {
  return {
    id, title, blocks: [guide],
    methods: catalog.filter(method => prefixes.some(prefix => method.name.startsWith(prefix + '.'))),
  }
}

export const reference: Guide = {
  path: '/api',
  title: 'API reference',
  icon: BookMarked,
  group: 'Developers',
  badge: 'Development build',
  lead: 'Browse ' + catalog.length + ' methods from the development server. Your installed build may differ. Open a method to see its inputs and result keys or copy the command to inspect it on your server.',
  sections: [
    {
      id: 'overview', title: 'Before you call', blocks: [
        'Use [HTTP and SSE](/protocol) to connect. [Check compatibility](/compatibility#discovery) with `api.list` on the target server before relying on a method. Each row shows the base [grant](/access#client-grants). An owner token has `admin`. Every authenticated client has `discover`.',
        'Substitute real IDs and use a fresh `requestId` for each mutation. Reuse it only for an identical retry. Result fields may be optional. Use the full schema for types and nested values.',
      ],
    },
    group('discovery', 'Discovery and access', ['server', 'api', 'client'], 'Check capabilities, [issue or revoke a token](/access) and [limit a reader to one account](/access#sidebar).'),
    group('agents', 'Agents and accounts', ['account', 'agent', 'preferences'], 'List [saved accounts](/accounts) and [check a sign-in](/accounts#checking-agent-readiness) on the computer running the turn. See [what syncs](/accounts#storage) before saving a key.'),
    group('projects', 'Projects and threads', ['project', 'thread', 'session'], 'Choose a [checkout](/projects-and-threads) or [import reviewed text](/turns#import-selected-native-sessions).'),
    group('sidebar', 'Sidebar and sections', ['sidebar', 'section'], 'Use [shared ordering](/protocol#organize) with an unfiltered grant. Move individual conversations with [thread.update](/api#thread-update).'),
    group('turns', 'Turns and attachments', ['turn', 'attachment', 'interaction', 'approval', 'question'], 'See [Manage turns](/turns) for file limits, approvals, steering and questions.'),
    group('queue', 'Queues and delegation', ['queue', 'subagent'], 'Review [queued prompts](/turns#queue-and-steer) and [read-only child turns](/turns#delegate-a-read-only-turn) on the execution owner.'),
    group('files', 'Files and terminals', ['file', 'terminal'], 'Read [file access](/project-tools#work-with-project-files) and the [host shell warning](/terminal) before granting access.'),
    group('git', 'Git and reviews', ['git', 'changes', 'pull', 'worktree'], 'Use a current [Git review](/project-tools#review-and-commit-with-git) before changing the index or publishing a pull request.'),
    group('devices', 'Devices and remote work', ['device', 'remote'], 'Review [full device access](/pairing) before issuing an invitation or starting a remote turn.'),
    group('tools', 'Tools and packages', ['mcp', 'extension'], 'Approve [MCP tools](/mcp) separately from [skills and plugin metadata](/extensions). Discovery runs the MCP program.'),
    group('tasks', 'Local tasks', ['task'], 'The owner controls [task dispatch](/tasks) for this profile.'),
  ],
}
