import { CalendarClock, FolderSearch, MessagesSquare, SquareTerminal } from 'lucide-react'
import type { Guide } from './guides.ts'
import { shell, call } from './examples.ts'

export const operations: Guide[] = [
  {
    path: '/turns',
    title: 'Manage turns',
    group: 'Operations',
    icon: MessagesSquare,
    lead: 'Follow a prompt, answer a question or line up the next turn. Work on the device running the thread. A paired computer may show an older status while that device is offline.',
    sections: [
      {
        id: 'send-attachments',
        title: 'Send attachments',
        blocks: [
          'Replace `p1`, `t1` and `u1` with your project, thread and turn IDs from the [CLI walkthrough](/cli). Give every new action a fresh `requestId`.',
          '**Every full member receives even unused uploads and embedded metadata.** Remove secrets and location data first. With a project-scoped `run` grant or the owner token, upload “Hello” as standard padded base64. Supply a filename without folders and the exact media type. For sensitive input, use private stdin.',
          shell(call('attachment.upload', {
            requestId: 'note-upload-1', projectId: 'p1', name: 'note.txt',
            mediaType: 'text/plain', dataBase64: 'SGVsbG8=',
          })),
          'Use attachments only in a thread for that project. Include the returned ID in `attachmentIds` with a nonblank prompt in `thread.start`, `turn.start` or `queue.add`. Limit turns to four distinct project files and 768 KiB total, including at most 128 KiB of text.',
          {
            caption: 'Supported attachment formats',
            columns: ['Format', 'Limits'],
            rows: [
              ['UTF-8 text/plain', '64 KiB per file. Every agent receives the named text after the prompt.'],
              ['Static PNG or JPEG', '512 KiB per file and 2,048 pixels per side. Send image/png or image/jpeg. Only Codex receives images. Check model support.'],
            ],
          },
          'Identical uploads reuse IDs within a project and device. Transcripts hold metadata. Use `read` to fetch bytes with `attachment.read` or reuse another client’s upload. Refresh replicas after files arrive.',
        ],
      },
      {
        id: 'plans-tool-activity-and-questions',
        title: 'Follow a plan and answer a question',
        blocks: [
          'Try the fake agent’s `question` prompt. With `read`, refresh both snapshots on [stream updates](/protocol). These calls show the latest turn.',
          shell(
            call('thread.read', { threadId: 't1', limit: 1 }),
            call('interaction.read', { threadId: 't1' }),
          ),
          'Replace the activity snapshot and replay its events in order. Each `planUpdated` replaces the checklist. Match `toolStarted`, `toolUpdated` and `toolEnded` by `toolId`. Progress updates can merge. Read filtered output in the transcript.',
          'With `run`, substitute the IDs from `pending`. Send one exact label per field. When `allowText` is true, you can send nonblank UTF-8 text up to 4,096 bytes instead.',
          shell(call('question.respond', {
            requestId: 'brief-answer-1', threadId: 't1', turnId: 'u1',
            questionId: 'q1', answers: [{ fieldId: '1', value: 'Brief' }],
          })),
          'To skip, send the same IDs to `question.dismiss` with a new request ID and no answers. Questions expire within five minutes. Refresh on `stale_question`. Answers sync with history and never grant tool permissions. Omit secrets.',
          'Codex supports ordinary questions with portable keys. A [subscription chat](/subscriptions) with no project access runs without project tools. Secret and app permission requests are declined. OpenCode shows plans and tool activity.',
        ],
      },
      {
        id: 'approve-continue-or-stop',
        title: 'Approve, continue or stop',
        blocks: [
          'Check the agent, directory, exact command or file preview, choices and expiry in `thread.read`. With `approve`, call `approval.respond` using the pending thread, turn and approval IDs. Send `deny` to decline. Only send `allowOnce` with explicit consent for a known action scoped to `once`.',
          'For a [subscription project](/subscriptions#review), only the owner or a fully paired computer can answer. Approved edits affect the selected checkout. Commands run in a [temporary offline copy](/subscriptions#offline-tests).',
          'One decision wins. Disconnecting leaves the request pending. It expires after five minutes or on cancellation, withdrawal, replacement or worker loss. Refresh on a stale reply. See [pairing](/pairing) for remote decisions.',
          'With `run`, send the thread and turn IDs to `turn.cancel`. Running, waiting and stopping are active. Call `turn.start` only after completion, cancellation, failure or interruption. Inspect history after a restart.',
        ],
      },
      {
        id: 'queue-and-steer',
        title: 'Queue or steer',
        blocks: [
          '**Development server.** Check the current permission before queuing. A queued prompt uses the access in effect when you add it. If you want less access, wait and [send a new turn](/protocol#follow-up) with that choice instead.',
          'Try the fake prompt `wait`. With `run`, queue a follow-up during a running or waiting turn. The returned `queueId` reserves its turn ID.',
          shell(
            call('queue.add', {
              requestId: 'queue-tests-1', threadId: 't1', turnId: 'u1', prompt: 'Summarize the tests.',
            }),
            call('queue.list', { threadId: 't1' }),
          ),
          'Refresh `queue.list` on changes and reconnects. Listing requires `read`. For a named account you also need [permission to run that thread](/access#client-grants). Use the owner token for a subscription. Up to 32 prompts and 1 MiB of text stay encrypted locally.',
          'Only the submitter or owner may call `queue.update`, `queue.remove` or `queue.resume`. Positions start at 1. Clear files with `attachmentIds: []`. Dispatch rechecks the grant, account, access and checkout. If access changed, remove the stale prompt and review it before submitting again.',
          'Failure, cancellation, interruption or uncertain steering pauses dispatch. Check `pausedReason`. Resume with the thread, latest finished turn and first queue IDs, or remove queued prompts before `turn.start`. After revocation, the owner can remove and resubmit under valid access.',
          'Use `turn.steer` with a running fake or Codex turn’s IDs and a prompt. Check `queue.list` for a matching `steerId` marked `applied`. After `interrupted`, delivery is uncertain. Restarting the server never resends it.',
        ],
      },
      {
        id: 'retry-fork-or-rewind',
        title: 'Retry, fork or rewind',
        blocks: [
          'For a lost response, [recover the original receipt](/protocol#receipts). Use `turn.retry` only when you intend to run the prompt again. With `run`, select an idle thread’s turn. Guard against newer turns with `expectedHeadTurnId`.',
          {
            caption: 'Ways to continue from an earlier turn',
            columns: ['Action', 'Result'],
            rows: [
              ['turn.retry', 'Run the chosen prompt with the lower of its original permission and the thread’s current permission.'],
              ['thread.fork', 'Copy history through that turn. Start with no project access and wait for a new prompt.'],
              ['thread.rewind', 'Fork with no project access and archive the original. Clear any paused queue first.'],
            ],
          },
          'Each returns new thread and turn IDs plus `origin`. The account stays the same. No files are restored. Approvals and queued prompts stay with the original. Find it via `thread.list` with `includeArchived: true`.',
        ],
      },
      {
        id: 'import-selected-native-sessions',
        title: 'Import a session',
        blocks: [
          'The owner can preview one Codex or Claude Code JSONL file matching a trusted project. Use paths relative to `~/.codex/sessions` or `~/.claude/projects`, or an absolute path under `~/.codex/archived_sessions`. Choose a file you own up to 16 MiB, without links or group or public write access. Replace the sample path below.',
          shell(call('session.preview', {
            projectId: 'p1', source: 'codex', path: '2026/01/02/rollout-example.jsonl',
          })),
          'Preview creates no thread. Tools, reasoning, attachments and login metadata are excluded. Review every message for missed secrets. **Every paired member receives the imported text**, up to 1,024 messages and 512 KiB.',
          'After confirmation, call `session.import` with the same selection, `origin.previewDigest` as `previewDigest` and `confirmShared: true`. Identical imports reuse the thread. Changes require review and cannot overwrite it. Imported transcripts carry no path, account or session. Further turns and branches return `history_only`.',
        ],
      },
      {
        id: 'delegate-a-read-only-turn',
        title: 'Delegate a read-only turn',
        blocks: [
          'During a running turn, use `run` and matching account access to call `subagent.start`. Supply `parentThreadId`, `parentTurnId`, the same agent and a prompt. Up to four children share the account, model and effort. Each starts fresh with only its prompt and may incur charges.',
          'On the development server a child gets no checkout access if the parent has none. Otherwise the child gets read-only access to the parent’s checkout.',
          'Children have separate questions and approvals. They cannot edit, delegate, branch or continue. With `read`, use `subagent.list` or `subagent.wait` for up to 30 seconds. Check `complete`, status and `truncated` before trusting 8 KiB previews. Open `thread.read` for full results. Parent links sync. The live list stays local.',
          'To stop one child, pass both thread and turn IDs for the parent and child to `subagent.cancel`. Cancelling the parent stops active children. Natural completion lets them finish.',
        ],
      },
    ],
  },
  {
    path: '/project-tools',
    title: 'Project tools',
    group: 'Operations',
    icon: FolderSearch,
    lead: 'Find a file, inspect a change and decide what to keep. Replace p1 with your trusted project ID. Add a local thread ID to work in its checkout instead of the registered folder.',
    sections: [
      {
        id: 'work-with-project-files',
        title: 'Work with project files',
        blocks: [
          'Use [fileRead access](/access). Omit `path` for the root. Replace `src/main.rs` with a relative path using forward slashes.',
          shell(
            call('file.list', { projectId: 'p1' }),
            call('file.search', { projectId: 'p1', query: 'fn main' }),
            call('file.read', { projectId: 'p1', path: 'src/main.rs' }),
          ),
          '`file.list` expands one directory. Literal search scans up to 8 MiB. Check `truncated` on both. Hidden entries, common credential names, links and special files are excluded. Source can still contain secrets.',
          'Read UTF-8 files up to 256 KiB. Poll `file.watch` with the latest `version`, including after reconnects. Check `changed`, `exists` and the new version. Omit the version for a previously absent file. Edits may merge between polls.',
          'With `fileWrite`, send `file.write` the existing path, version, fresh request ID and complete replacement text. Ordinary permissions survive. Extended attributes and access control lists may be lost.',
          {
            caption: 'Recover from an unsuccessful save',
            columns: ['Error', 'Next step'],
            rows: [
              ['file_changed', 'Read again, merge the edits and save with a new request ID.'],
              ['file_recovery', 'Preserve the hidden backup and inspect both files.'],
              ['busy', 'Wait for overlapping turns to finish. Check the version again.'],
            ],
          },
          'Rebinding, directory replacement or trust changes revoke tokens with checkout access.',
        ],
      },
      {
        id: 'review-and-commit-with-git',
        title: 'Review and commit with Git',
        blocks: [
          'With `git`, check the branch, HEAD, working files and index. Include the same `threadId` throughout a [worktree](/projects-and-threads) review.',
          shell(call('git.branch.list', { projectId: 'p1' }), call('git.status', { projectId: 'p1' })),
          'Pass the latest `state` as `expectedState` with a fresh request ID per Git write. Refresh after each change. Use `git.stage` or `git.unstage` for up to 128 exact changed paths.',
          'Review the entire `stagedPatch` before committing. Resolve `blocked`, `truncated` or `stale_git_state` first. Status may exclude private paths and aliases. Protected staged entries suppress the patch and block commits.',
          '**A local commit includes the entire index.** Supply `git.commit` with a message, `authorName` and `authorEmail`. The same identity is used for the committer. Hooks and signing are disabled.',
          '`git.branch.create` creates a branch at HEAD. `git.branch.switch` needs a clean checkout. Ignored files or another worktree can block switching. Neither pushes.',
        ],
      },
      {
        id: 'review-a-saved-patch',
        title: 'Read a saved patch',
        blocks: [
          'With `read`, substitute thread and turn IDs for `t1` and `u1`. Omit `turnId` for the latest turn. Reviews survive checkout removal.',
          shell(call('changes.diff', { threadId: 't1', turnId: 'u1' })),
          'Concurrent edits may appear. A file marked `preexisting` was already dirty when the turn began. Its preview shows changes relative to the start of the turn where possible. If `available` is false, comparison failed, possibly after HEAD changed.',
          'Check `truncated` on each file and the last entry for a shortened list. `omitted` flags protected exclusions and defaults to false. Limits are 128 files, 96 KiB per patch and about 512 KiB total. Keep separate backups.',
        ],
      },
      {
        id: 'restore-a-reviewed-file-or-remove-a-managed-worktree',
        title: 'Restore a file or clean up a worktree',
        blocks: [
          'On the execution owner with `git`, call `changes.preview` with project, thread and turn IDs and an exact path. Review the forward patch and reversal action (`replace`, `recreate` or `remove`). Confirm before sending the same selection, returned `expectedState` and fresh request ID to `changes.restore`.',
          'Restore preserves the index. It requires matching checkout, file and index state, a complete patch, compatible text up to 96 KiB and a local checkpoint. Only 128 nonempty checkpoints are kept. Refresh after `stale_state`. Inspect retained `.lil-restore-` files on `restore_conflict`.',
          'Inspect `worktree.list` and `affectedThreadIds`. Only clean, idle, detached managed worktrees at their original commit get `expectedState`. Queues, ignored or untracked files, commits and unsupported Git state can block cleanup.',
          'Stop outside edits. Send the project and thread IDs, fresh state and new request ID to `worktree.remove`. Threads lose local paths and keep history.',
        ],
      },
      {
        id: 'github-pull-requests',
        title: 'GitHub pull requests',
        blocks: [
          'Only the owner can access pull requests. Start the [server](/server) with `--gh /absolute/path/to/gh` and `--provider-network`. Keep the trusted GitHub CLI outside the profile and projects. It uses its local github.com account with inherited tokens and proxy overrides cleared.',
          'Use one matching HTTPS or SSH origin for fetch and push. Substitute your repository and a positive pull request number. Add `threadId` to select a checkout.',
          shell(
            call('pull.list', { projectId: 'p1', repository: 'example/sample' }),
            call('pull.read', { projectId: 'p1', repository: 'example/sample', number: 42 }),
          ),
          '`pull.list` shows up to 20 recent open requests. Filter by `head` and check `headRepository` for forks. `pull.read` includes the body, decision, up to 50 checks or statuses and 20 review threads with five comments each. Missing `checkState` means no combined status. Treat text as untrusted. Check `truncated`. Calls fail above 2 MiB or 20 seconds.',
          '**Confirm before publishing.** The current branch must already match the reviewed commit on the writable origin. `pull.create` never pushes. Supply project, repository, fresh request ID, `head`, `base`, full lowercase 40-character SHA as `expectedHead` and a title of 1–256 bytes.',
          'Branch names allow ASCII letters, digits, dots, dashes, underscores and slashes up to 250 bytes. The optional body allows 64 KiB. Set `draft: true` for drafts. Publication requires `publish: true`.',
          'If `headMatches` is false, another push may have intervened. Inspect the published commit. On `publication_unknown`, check GitHub and `pull.list` before a new request. Reusing the ID never publishes twice.',
        ],
      },
    ],
  },
  {
    path: '/terminal',
    title: 'Local terminal',
    group: 'Operations',
    icon: SquareTerminal,
    lead: 'Open a shell in a trusted project, detach while a command runs and return to the same session. Terminal output and keystrokes stay on this machine and out of thread history.',
    sections: [
      {
        id: 'use-a-local-terminal',
        title: 'Open and reconnect',
        blocks: [
          '**A terminal can run arbitrary commands as the host user, even outside the project.** The project sets the starting directory for `/bin/sh` and coordinates edits. The owner can open a shell or issue a separate [token](/access) with `terminal`, `projectId` and `allowHostShell: true`. Only the creator and owner have access.',
          'In an interactive terminal, substitute your project ID for `p1`. Append `--thread-id t1` with your thread ID for its checkout.',
          shell('lil-code terminal open p1'),
          '**Ctrl-]** detaches without stopping the shell. Use the printed `lil-code terminal attach TERMINAL_ID --cursor N` to reconnect while the server lives. **Ctrl-C** reaches the foreground job. The [Linux service](/linux) supports `lil-code service terminal open p1` and `lil-code service terminal attach TERMINAL_ID`.',
        ],
      },
      {
        id: 'read-and-write',
        title: 'Read and write terminal bytes',
        blocks: [
          'Call `terminal.open` with a fresh request ID, project ID and optional thread ID. Set `columns` and `rows` at creation or via `terminal.resize`. Replace `pt1` with a session ID from `terminal.list`.',
          shell(call('terminal.list'), call('terminal.read', { terminalId: 'pt1', cursor: 0 })),
          'Decode `dataBase64` as untrusted bytes, including control sequences. Poll with `nextCursor` for up to 64 KiB per read. The buffer retains 256 KiB. If `truncated` is true, output before `startCursor` expired.',
          'Use private stdin with `lil-code api call terminal.input -`. Pass `requestId`, `terminalId` and `dataBase64` with 1–16,384 bytes in standard padded base64. An acknowledgement confirms queuing. Check output to see what ran.',
        ],
      },
      {
        id: 'close-a-session',
        title: 'Close a session',
        blocks: [
          'Check the foreground job before calling `terminal.close` with the session ID and a fresh request ID to release one of 16 slots. Client revocation or project rebinding closes affected shells.',
          'Shutdown ends managed shell groups. Detached processes can survive. Old receipts remain valid after a restart. Check `terminal.list` before opening another shell with a fresh request ID.',
        ],
      },
    ],
  },
  {
    path: '/tasks',
    title: 'Local tasks',
    group: 'Operations',
    icon: CalendarClock,
    lead: 'Start a new thread on a schedule or in response to an event. Only the owner can manage tasks. Keep the server running on the computer that should run them.',
    sections: [
      {
        id: 'run-local-tasks',
        title: 'Review and enable tasks',
        blocks: [
          'Dispatch starts disabled. **Enabling it affects the entire profile**, including unpaused schedules. Review existing tasks first. Use a disposable profile here.',
          shell(call('task.list')),
          'To opt in, call `task.configure` with a fresh request ID and `enabled: true`. This setting, up to 64 definitions, event IDs and receipts stay local. Resulting threads [sync normally](/what-syncs).',
          'Select an explicit agent. Use `fake` for testing. Codex and OpenCode require a [portable API-key account](/accounts). OpenCode also needs an `openai/` model. Tasks cannot use native sign-ins or approve their own work.',
        ],
      },
      {
        id: 'trigger-an-event',
        title: 'Try a named event',
        blocks: [
          'Replace `p1` with your trusted project ID. Start paused for review. The test agent echoes the prompt.',
          shell(call('task.create', {
            requestId: 'build-task-1', projectId: 'p1', agent: 'fake',
            prompt: 'Build finished', trigger: { kind: 'event', eventType: 'build.done' },
            paused: true,
          }), call('task.list')),
          'Replace `k1` with the returned `taskId`. Resume and send a literal event name explicitly. There is no webhook or prompt substitution.',
          shell(
            call('task.pause', { requestId: 'build-resume-1', taskId: 'k1', paused: false }),
            call('task.trigger', {
              requestId: 'build-event-1', taskId: 'k1', eventType: 'build.done', eventId: 'build-42',
            }),
          ),
          'Use a stable `eventId` of 1–128 bytes per occurrence. While the definition exists, an accepted ID returns the original run, even when paused or disabled. Retry rejected launches after fixing the cause.',
        ],
      },
      {
        id: 'set-a-schedule',
        title: 'Set a schedule',
        blocks: [
          'For a timed task, use `{"kind":"schedule","dueAt":2000000000000}` as the trigger. Substitute your start time in Unix milliseconds. Omit `repeat` to run once.',
          'For three hourly attempts, add `"repeat":{"intervalSeconds":3600,"maxRuns":3}` inside the trigger. Intervals range from 60 seconds to one year with 2–1,000 attempts. Blocked attempts count. Only the latest missed slot runs on resume.',
        ],
      },
      {
        id: 'review-and-stop',
        title: 'Review and stop runs',
        blocks: [
          'Each launch checks trust, original checkout identity, availability and account access. A busy checkout can block launch. A task creates a new Local thread with its configured access. On the development server, omitted `access` defaults to `none`.',
          shell(call('task.runs', { taskId: 'k1', limit: 10 })),
          'Follow the thread and turn IDs or inspect a blocked schedule’s failure code. Pass `before` for older runs, 1–100 per page.',
          'To stop one active run, call `task.cancel` with `taskId`, `runNumber` and a new request ID. Pausing, disabling dispatch and `task.delete` affect future starts. Deletion preserves run history.',
        ],
      },
    ],
  },
]
