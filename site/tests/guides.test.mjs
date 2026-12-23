import assert from 'node:assert/strict'
import { readdirSync } from 'node:fs'
import { test } from 'node:test'
import { guides } from '../src/guides.ts'
import { searchGuides, filterReference } from '../src/search.ts'
import { methodId, reference } from '../src/reference.ts'
import { macReleases, signedFeed } from '../src/releases.ts'
import catalog from '../src/methods.json' with { type: 'json' }
import { publicMethods } from '../scripts/import-api.mjs'
import { clientSource, examples, serviceExamples } from '../src/examples.ts'

const externalGuides = new Set([
  'https://github.com/851-labs/lil-code',
  'https://github.com/openai/codex/blob/rust-v0.179.0/codex-rs/app-server/README.md#isolated-dynamic-tools-experimental',
  'https://learn.chatgpt.com/docs/auth',
  'https://code.claude.com/docs/en/authentication',
  'https://code.claude.com/docs/en/cli-reference',
  'https://code.claude.com/docs/en/legal-and-compliance',
])

test('routes, sections and guide links resolve uniquely', () => {
  const paths = new Set(guides.map(guide => guide.path))
  assert.equal(paths.size, guides.length)
  assert.ok(paths.has('/'))
  for (const guide of guides) {
    const ids = new Set()
    for (const { id, blocks } of guide.sections) {
      assert.match(id, /^[a-z][a-z-]*$/)
      assert.ok(!ids.has(id), 'Duplicate section ' + id)
      ids.add(id)
      for (const block of blocks) {
        if (typeof block !== 'string') continue
        for (const [, target] of block.matchAll(/\]\(([^)]+)\)/g)) {
          if (target.startsWith('https://')) {
            assert.ok(externalGuides.has(target), 'Unexpected external link ' + target)
            continue
          }
          const [path, anchor] = target.split('#')
          const destination = guides.find(g => g.path === (path || guide.path))
          assert.ok(destination, 'Missing guide ' + target)
          if (anchor) assert.ok(destination.sections.some(s => s.id === anchor ||
            s.methods?.some(m => methodId(m.name) === anchor)), 'Missing section ' + target)
        }
      }
    }
  }
})

test('the sync overview distinguishes portable credentials and local state', () => {
  const sync = guides.find(guide => guide.path === '/what-syncs')
  const [table] = sync.sections[0].blocks
  assert.equal(table.rows.length, 9)
  assert.deepEqual(table.rows.filter(([, behavior]) => behavior !== 'Synced'), [
    ['Accounts and supported credentials', 'Synced, encrypted'],
    ['Local checkout paths', 'Machine-specific'],
    ['Running processes and terminals', 'Machine-specific'],
    ['Device identity keys', 'Machine-specific'],
  ])
})

test('the paired computer guide links to local bindings and shared accounts', () => {
  const sync = guides.find(g => g.path === '/what-syncs')
  const second = sync.sections.find(s => s.id === 'second-computer').blocks.join(' ')
  assert.ok(second.includes('](/accounts#storage)'))
  assert.ok(second.includes('](/accounts#using-a-local-sign-in)'))
  assert.ok(second.includes('](/mac-dev#threads)'))
  const accounts = guides.find(g => g.path === '/accounts')
  const { blocks } = accounts.sections.find(s => s.id === 'storage')
  const rows = Object.fromEntries(blocks.find(b => b.rows).rows)
  assert.match(rows['Portable API key'], /syncs.*omit the key/)
  assert.match(rows['Device binding'], /local.*stays on the device/)
  assert.match(rows['Subscription sign-in'], /Keychain.*Linux/)
  assert.match(rows['Mac app access'], /Keychain.*client tokens/)
})

test('subscription sign-in instructions keep build 5 and both provider logins findable', () => {
  const guide = guides.find(g => g.path === '/subscriptions')
  assert.notEqual(guide.badge, 'Development build')
  const access = guide.sections.find(s => s.id === 'project-access').blocks
  assert.deepEqual(access.find(b => b.rows).rows.map(([action]) => action), ['Read files', 'Edit a file', 'Run a command'])
  for (const provider of ['chatgpt', 'claude']) assert.ok(access.join(' ').includes(`](/subscriptions#${provider})`))
  assert.match(access.join(' '), /six turns.*signed.*Mac 0\.1\.0 \(8\) helper.*Codex and Claude Code.*approved edit.*offline Node test/)
  assert.match(access.join(' '), /denial or interruption.*own project.*after restart/)
  assert.ok(access.join(' ').includes('](/mac-preview#build-eight)'))
  const reconnect = guide.sections.find(s => s.id === 'reconnect').blocks.join(' ')
  assert.match(reconnect, /Claude Code.*reauth_required.*text-only request.*new turn in Lil Code/)
  const billing = guide.sections.find(s => s.id === 'build-five').blocks.find(block => block.rows)
  assert.deepEqual(billing.rows.map(([mode]) => mode), ['Local Chat', 'Project Coding'])
  assert.match(billing.rows[0][1], /can’t read your checkout/)
  assert.match(billing.rows[1][1], /billed separately/)
  for (const [query, hash] of [
    ['Subscription access', undefined], ['build 5', 'build-five'],
    ['codex login', 'chatgpt'], ['claude auth login', 'claude'],
    ['isolated dynamic tools', 'chatgpt'], ['Review changes and tests', 'review'],
    ['restricted mode', 'claude'], ['Work in a trusted project', 'project-access'],
    ['offline test', 'offline-tests'], ['dependencyFiles', 'offline-tests'],
    ['Which computer runs', 'execution-device'],
  ]) {
    const [result] = searchGuides(query)
    assert.equal(result.path, guide.path, query)
    assert.equal(result.hash, hash, query)
  }
  for (const path of ['/accounts', '/mac-preview']) {
    const text = guides.find(g => g.path === path).sections.flatMap(s => s.blocks).join('\n')
    for (const provider of ['chatgpt', 'claude']) assert.ok(text.includes(`](/subscriptions#${provider})`))
  }
})

function assertInput(name, input) {
  const method = catalog.find(item => item.name === name)
  assert.ok(method, 'Unknown method ' + name)
  for (const key of method.required) assert.ok(key in input, name + ' requires ' + key)
  for (const key of Object.keys(input)) assert.ok([...method.required, ...method.optional].includes(key), name + ' does not accept ' + key)
  return method
}

function payload(block, method) {
  return JSON.parse(block.code.split("call " + method + " '")[1].split("'")[0])
}

test('development subscriptions use the same saved account with and without a project', () => {
  const sections = path => guides.find(g => g.path === path).sections
  const { blocks } = sections('/subscriptions').find(s => s.id === 'client-checks')
  const [chat, project] = blocks.filter(b => b.language === 'JSON').map(b => JSON.parse(b.code))
  assert.deepEqual(Object.keys(chat).sort(), ['access', 'accountId', 'prompt', 'requestId'])
  assert.equal(chat.access, 'none')
  assert.ok(chat.accountId && project.accountId === chat.accountId)
  assert.ok(project.projectId && project.access === 'read')
  assert.deepEqual(project.location, { kind: 'newWorktree', base: 'HEAD' })
  assert.notEqual(chat.requestId, project.requestId)
  assert.ok(blocks.join(' ').includes('conversationAccess'))
  const reply = sections('/protocol').find(s => s.id === 'follow-up')
  const second = JSON.parse(reply.blocks.find(b => b.language === 'JSON').code)
  assert.ok(second.threadId && second.expectedHeadTurnId)
  assert.equal(second.access, 'none')
  for (const prefix of ['', 'remote.']) {
    const owner = prefix ? { ownerId: 'device-b' } : {}
    assertInput(prefix + 'thread.start', { ...owner, ...chat })
    assertInput(prefix + 'thread.start', { ...owner, ...project })
    assertInput(prefix + 'turn.start', { ...owner, ...second })
  }
})

test('account examples name the billing method and keep registration independent', () => {
  const accounts = guides.find(g => g.path === '/accounts')
  const section = id => accounts.sections.find(s => s.id === id).blocks
  const saved = section('using-a-local-sign-in').find(b => b.code?.includes('call account.save'))
  const subscription = payload(saved, 'account.save')
  const key = JSON.parse(section('portable-key').find(b => b.language === 'JSON').code)
  assert.equal(subscription.auth, 'subscription')
  assert.equal(key.auth, 'apiKey')
  assert.equal(key.credential, 'EXAMPLE_ONLY')
  assert.ok(!('credential' in subscription))
  for (const input of [subscription, key]) {
    assert.ok(!('projectId' in input))
    assertInput('account.save', input)
  }
  assert.doesNotMatch(examples.register.code, /accountId|agent|access/)
  assert.ok(!section('using-a-local-sign-in').some(b => b.code?.includes('includeUsage')))
  const usage = section('checking-agent-readiness').find(b => b.code?.includes('includeUsage'))
  assert.deepEqual(payload(usage, 'agent.inspect'), { agent: 'codex', accountId: 'a1', includeUsage: true })
})

test('account discovery is read-only and checking a subscription requires the owner', () => {
  const guide = guides.find(g => g.path === '/accounts')
  const lists = guide.sections[0].blocks.find(b => b.code)
  for (const name of ['agent.list', 'account.list']) {
    const method = assertInput(name, payload(lists, name))
    assert.equal(method.grant, 'read')
    assert.equal(method.mutation, false)
  }
  const login = guide.sections.find(s => s.id === 'using-a-local-sign-in')
  const check = login.blocks.find(b => b.code?.includes('call agent.inspect'))
  const binding = payload(check, 'account.bind')
  const inspect = payload(check, 'agent.inspect')
  assert.equal(binding.connected, true)
  assert.deepEqual(inspect, { agent: 'codex', accountId: binding.accountId })
  assert.equal(assertInput('agent.inspect', inspect).grant, 'admin')
  for (const [term, hash] of [
    ['device binding', 'storage'], ['localLogin', 'using-a-local-sign-in'],
    ['keyConfigured', 'checking-agent-readiness'], ['accountRequired', 'checking-agent-readiness'],
  ]) {
    const [first] = searchGuides(term)
    assert.equal(first.path, guide.path, term)
    assert.equal(first.hash, hash, term)
  }
})

test('the sidebar example reads the client grant and lists without running a turn', () => {
  const methods = ['client.current', 'agent.list', 'account.list', 'project.list', 'thread.list', 'sidebar.read']
  const code = examples.sidebar.code
  assert.deepEqual(Array.from(code.matchAll(/api call ([\w.]+)/g), m => m[1]), methods)
  for (const name of methods) {
    const input = payload(examples.sidebar, name)
    assert.deepEqual(input, name === 'thread.list' ? { includeArchived: true } : {})
    const method = assertInput(name, input)
    assert.equal(method.grant, name === 'client.current' ? 'discover' : 'read')
    assert.equal(method.mutation, false)
  }
})

test('sidebar changes use organize and leave the execution context alone', () => {
  const create = payload(examples.createSection, 'section.create')
  const move = payload(examples.moveConversation, 'thread.update')
  const grouping = payload(examples.moveConversation, 'sidebar.group')
  assert.equal(create.name, 'Review')
  assert.deepEqual(move.placement, { kind: 'section', sectionId: 's1' })
  assert.deepEqual(Object.keys(move).sort(), ['placement', 'requestId', 'threadId'])
  assert.equal(grouping.groupBy, 'project')
  assert.equal(new Set([create.requestId, move.requestId, grouping.requestId]).size, 3)
  for (const [method, input] of [['section.create', create], ['thread.update', move], ['sidebar.group', grouping]]) {
    assert.equal(assertInput(method, input).grant, 'organize')
  }
  assert.deepEqual(payload(examples.moveConversation, 'sidebar.read'), {})
  const section = guides.find(g => g.path === '/protocol').sections.find(s => s.id === 'organize')
  assert.ok(section.blocks.includes(examples.moveConversation))
  assert.ok(section.blocks.join(' ').includes('beforeThreadId'))
  assert.ok(section.blocks.join(' ').includes('beforeSectionId'))
})

test('read-only examples restrict one account to chats or a single project without adding run', () => {
  const sidebar = guides.find(g => g.path === '/access').sections.find(s => s.id === 'sidebar')
  const grants = sidebar.blocks.filter(b => b.code).map(b => payload(b, 'client.issue'))
  assert.deepEqual(grants.map(({ requestId, ...grant }) => grant), [
    { scopes: ['read'], accountId: 'acct1' },
    { scopes: ['read'], accountId: 'acct1', projectId: 'p1' },
  ])
  for (const grant of grants) assert.equal(assertInput('client.issue', grant).grant, 'admin')
  for (const [query, path, hash] of [
    ['List projects and conversations', '/cli', 'workspace'],
    ['shared sidebar', '/protocol', 'workspace'],
    ['read-only sidebar', '/access', 'sidebar'],
  ]) {
    assert.ok(searchGuides(query).some(hit => hit.path === path && hit.hash === hash), query)
  }
})

test('the CLI demo reuses the test account and explicitly reduces access on a follow-up', () => {
  const account = payload(examples.testAccount, 'account.save')
  const chat = payload(examples.chat, 'thread.start')
  const start = payload(examples.start, 'thread.start')
  const reply = payload(examples.followUp, 'turn.start')
  assert.equal(account.agent, 'fake')
  assert.equal(account.auth, 'none')
  assert.ok(!('projectId' in chat))
  assert.equal(chat.access, 'none')
  assert.equal(start.accountId, chat.accountId)
  assert.ok(start.projectId && start.access === 'edit')
  assert.equal(reply.expectedHeadTurnId, 'u1')
  assert.equal(reply.access, 'none')
  for (const slug of ['/cli', '/accounts', '/protocol', '/api']) {
    assert.equal(guides.find(g => g.path === slug).badge, 'Development build')
  }
})

test('project permissions are searchable and distinguish new threads from replies', () => {
  const project = guides.find(g => g.path === '/projects-and-threads')
  const { blocks } = project.sections.find(s => s.id === 'access')
  const choices = blocks.find(b => b.rows).rows.map(([choice]) => choice)
  assert.deepEqual(choices, ['No project access', 'Read only', 'Ask before edits and commands'])
  for (const term of ['Project permissions', ...choices]) {
    assert.ok(searchGuides(term).slice(0, 6).some(r => r.path === project.path && r.hash === 'access'), term)
  }
  const protocol = guides.find(g => g.path === '/protocol')
  const start = protocol.sections.find(s => s.id === 'start-a-thread')
  const defaults = Object.fromEntries(start.blocks.find(b => b.rows).rows)
  assert.match(defaults['thread.start'], /none/)
  assert.match(defaults['turn.start'], /keeps.*current permission/)
  for (const method of ['thread.start', 'turn.start', 'remote.thread.start', 'remote.turn.start']) {
    assert.ok(catalog.find(m => m.name === method).optional.includes('access'), method)
  }
})

test('offline command previews and results describe different stages', () => {
  const sections = guides.find(g => g.path === '/subscriptions').sections
  const review = sections.find(s => s.id === 'review').blocks.join('\n')
  const copy = sections.find(s => s.id === 'offline-tests').blocks
  const limits = copy.find(b => b.rows).rows
  assert.ok(review.includes('isolatedCopy: true') && review.includes('network: false'))
  assert.ok(review.includes('](/subscriptions#offline-tests)'))
  assert.ok(copy.some(b => typeof b === 'string' && b.includes('before asking for approval') && b.includes('](/server-lifecycle#profile)')))
  assert.deepEqual(limits.map(([item]) => item), ['Project files', 'Installed packages', 'Paths', 'Command'])
  for (const count of ['files', 'bytes', 'dependencyFiles', 'omittedEntries']) {
    assert.ok(copy.some(b => typeof b === 'string' && b.includes('`' + count + '`')))
  }
})

test('the Mac tour starts in simulation even in a build with live accounts', () => {
  const tour = guides.find(g => g.path === '/mac-app')
  assert.equal(tour.badge, 'Simulated')
  const commands = tour.sections.flatMap(s => s.blocks).filter(block => block.language === 'Shell')
  assert.deepEqual(commands.map(block => block.code), ['cd macos\nswift run lil-code --simulate'])
})

test('the Mac preview links to the Dev build and keeps the update exercise offline', () => {
  const guide = guides.find(g => g.path === '/mac-preview')
  assert.notEqual(guide.badge, 'Development build')
  assert.equal(guide.download, undefined)
  const blocks = guide.sections.flatMap(section => section.blocks)
  assert.ok(!blocks.some(block => block.download))
  const command = id => guide.sections.find(section => section.id === id)
    .blocks.find(block => block.language === 'Shell').code
  assert.equal(command('try-it'), 'cd macos\nswift run pixelbook server-access')
  const prose = blocks.filter(block => typeof block === 'string').join('\n')
  assert.doesNotMatch(prose, /\.(dmg|pkg|zip)\b|appcast\.xml|\/releases\/download\//i)
  assert.ok(prose.includes('](/server-lifecycle#safe-stop)'))
  assert.ok(prose.includes('](/compatibility#versions)'))
  for (const anchor of ['side-by-side', 'build', 'older-builds']) {
    assert.ok(prose.includes('](/mac-dev#' + anchor + ')'))
  }
})

test('Mac welcome, project permissions and recovery are findable separately from preview setup', () => {
  const dev = guides.find(g => g.path === '/mac-dev')
  const section = id => dev.sections.find(s => s.id === id).blocks.join(' ')
  assert.equal(dev.sections[0].id, 'first-run')
  assert.ok(section('first-run').includes('](/mac-preview#setup)'))
  assert.match(section('first-run'), /Get Started.*draft.*New Thread.*Choose Harness.*Send/)
  assert.match(section('first-run'), /lock.*No project access.*Select a project.*permission menu/)
  assert.doesNotMatch(section('first-run'), /Local Chat|Project Coding|API key|Continue with (Codex|Claude Code)/)
  assert.match(section('accounts'), /Codex.*ChatGPT.*Claude Code.*Claude.ai/)
  assert.match(section('settings'), /Manage Accounts….*Settings….*billed separately.*fully paired devices/)
  assert.match(section('settings'), /Codex API.*OpenCode v2.*openai\/.*Save Account.*Connect/)
  const connection = dev.sections.find(s => s.id === 'accounts').blocks.find(b => b.rows)
  assert.match(connection.rows.flat().join(' '), /Install….*Sign In to ChatGPT.*Sign In to Claude Code.*Cancel Sign-In/)
  const preview = guides.find(g => g.path === '/mac-preview').sections.find(s => s.id === 'setup')
  assert.deepEqual(preview.blocks.find(b => b.rows).rows.map(([mode]) => mode), ['Local Chat', 'Project Coding'])
  assert.doesNotMatch(JSON.stringify(preview.blocks), /Choose Harness|Get Started/)
  assert.match(section('add-project'), /Add Project….*No project access.*Read only/)
  assert.match(section('next-message'), /blank reply.*No project access.*draft/)
  assert.match(section('next-message'), /Folder.*Allow Once/)
  for (const [query, hash] of [
    ['Get Started', 'first-run'], ['Choose Harness', 'first-run'],
    ['Settings', 'settings'], ['Manage Accounts', 'settings'], ['Cancel Sign-In', 'accounts'],
    ['Use this separately billed API account', 'settings'],
    ['Manage Projects', 'add-project'], ['New messages arrived', 'next-message'],
    ['Welcome', 'first-run'], ['Switch accounts', 'settings'],
  ]) {
    const [result] = searchGuides(query)
    assert.equal(result.path, dev.path, query)
    assert.equal(result.hash, hash, query)
  }
  const retry = searchGuides('Message unconfirmed').slice(0, 2)
  assert.ok(retry.some(r => r.path === '/mac-preview' && r.hash === 'relaunch'))
  assert.ok(retry.some(r => r.path === dev.path && r.hash === 'next-message'))
})

test('Dev groups conversations independently of projects and reopens a thread with its original account', () => {
  const guide = guides.find(g => g.path === '/mac-dev')
  const threads = guide.sections.find(section => section.id === 'threads').blocks.join(' ')
  assert.match(threads, /sidebar.*across accounts, projects and hosts.*draft/)
  const organize = guide.sections.find(section => section.id === 'organize').blocks.join(' ')
  assert.match(organize, /Right-click.*Grouping.*None.*Project.*Host/)
  assert.match(organize, /New Section….*Drag.*Move to Section.*Archived.*Restore/)
  assert.match(organize, /insertion line.*Move Up.*Move Down/)
  assert.match(organize, /host, project, checkout and account stay the same.*no extra file access/)
  assert.match(organize, /Deleting a section keeps its threads/)
  const synced = guides.find(g => g.path === '/what-syncs').sections.find(s => s.id === 'second-computer')
  assert.match(synced.blocks.join(' '), /Grouping → Host.*read-only.*original computer/)
  const project = guide.sections.find(section => section.id === 'add-project').blocks.join(' ')
  assert.match(project, /New Thread.*Below the composer.*This Mac.*project picker.*Add Project….*Add Project/)
  assert.match(project, /Manage Projects….*hide or show.*this Mac.*threads and permissions/)
  assert.doesNotMatch(project, /Trust and Add/)
  assert.match(project, /No Project.*New Thread/)
  assert.doesNotMatch(JSON.stringify(guide), /in the sidebar to turn|Select .{0,2}Chats|New Thread in Current Project|Add a project in the sidebar/)
  assert.match(threads, /Codex.*New Chat with Claude Code.*Replies still go to Codex/)
  assert.ok(threads.includes('](/mac-dev#accounts)'))
  assert.match(threads, /Reopen Saved Draft.*composer.*Thread.*own window/)
  assert.match(threads, /same account.*trusted project folder.*No Project.*merged or sent/)
  for (const query of ['Return to a thread', 'Reopen Saved Draft']) {
    const [hit] = searchGuides(query)
    assert.equal(hit.path, guide.path, query)
    assert.equal(hit.hash, 'threads', query)
  }
})

test('Mac data paths separate the signed preview from regular and isolated Dev builds', () => {
  const dev = guides.find(g => g.path === '/mac-dev')
  const { blocks } = dev.sections.find(s => s.id === 'account-files')
  assert.deepEqual(blocks.find(b => b.rows).rows.map(([, file]) => file), [
    'Lil Code Dev/Accounts.json', 'Lil Code Preview <UUID>/Accounts.json', 'Lil Code/Workspace.json',
  ])
  const prose = blocks.join(' ')
  assert.ok(prose.includes('~/Library/Application Support/Lil Code Dev/'))
  assert.ok(prose.includes('Local Service/state.sqlite'))
  assert.ok(prose.includes('~/.codex/auth.json'))
  assert.match(prose, /Accounts\.json.*primaryEditorID.*main editor.*access choices.*Drafts\//)
  assert.ok(prose.includes('](/mac-dev#threads)'))
  for (const term of ['Accounts.json', 'Workspace.json', 'state.sqlite', 'primaryEditorID', 'Drafts/']) {
    const [first] = searchGuides(term)
    assert.equal(first.path, dev.path, term)
    assert.equal(first.hash, 'account-files', term)
  }
})

test('the Dev guide checks app identity and keeps the build separate from distribution', () => {
  const guide = guides.find(g => g.path === '/mac-dev')
  assert.equal(guide.badge, 'Development build')
  const blocks = id => guide.sections.find(s => s.id === id).blocks
  const command = id => blocks(id).find(b => b.language === 'Shell').code
  const joined = id => command(id).replace(/ \\\n +/g, ' ')
  const build = ['cd server &&', 'cargo build --locked -p lil-code &&',
    'helper="$PWD/target/debug/lil-code" &&', 'cd ../macos &&']
  assert.equal(joined('build'), [...build,
    'Scripts/build-preview "$helper" "$HOME/Downloads/Lil Code Test"',
  ].join('\n'))
  assert.equal(joined('regular-dev'), [...build,
    'Scripts/build-app lil-code-dev --local-helper "$helper"',
  ].join('\n'))
  assert.match(blocks('build').join(' '), /new folder.*Reopen this same copy.*old profile/)
  assert.match(blocks('regular-dev').join(' '), /`Scripts\/build-app lil-code` also builds \*\*Lil Code Dev\.app/)
  assert.match(blocks('side-by-side').join(' '), /\*\*DEV\*\* badge/)
  assert.match(blocks('older-builds').join(' '), /production identifier shares.*even if its name/)
  assert.equal(joined('older-builds'), [
    'app="/Applications/Lil Code.app"',
    'plutil -extract CFBundleIdentifier raw "$app/Contents/Info.plist"',
  ].join('\n'))
  assert.deepEqual(blocks('older-builds').find(b => b.rows).rows, [
    ['Lil Code.app', 'com.dylanplayer.lil-code'],
    ['Lil Code Dev.app', 'com.dylanplayer.lil-code.dev'],
    ['Isolated Dev copy', 'com.dylanplayer.lil-code.dev.preview.<UUID>'],
  ])
  const separate = blocks('side-by-side').find(b => b.rows).rows.flat().join(' ')
  for (const term of ['Application Support', 'Keychain', 'separate profile', 'Rebuild']) {
    assert.ok(separate.includes(term), term)
  }
  assert.match(blocks('shared-projects').join(' '), /same checkout.*same subscription/)
  for (const [query, hash] of [
    ['Lil Code Dev', undefined], ['side by side', 'side-by-side'],
    ['build-preview', 'build'], ['lil-code-dev', 'regular-dev'], ['bundle identifier', 'older-builds'],
  ]) {
    const [first] = searchGuides(query)
    assert.equal(first.path, '/mac-dev', query)
    assert.equal(first.hash, hash, query)
  }
})

test('the Mac download follows the published feed and stays separate from Dev', () => {
  const { sections, lead } = guides.find(g => g.path === '/mac-preview')
  const prose = id => sections.find(s => s.id === id).blocks.join('\n')
  assert.ok(signedFeed)
  const links = guides.flatMap(g => g.sections.filter(s => s.macRelease))
  assert.deepEqual(links, [sections.find(s => s.id === 'install')])
  assert.equal(links[0].macRelease, macReleases.find(r => r.build === signedFeed.build))
  assert.match(lead, /signed Mac app.*local server/)
  assert.ok(macReleases.some(r => r.version === '0.1.0' && r.build === 8))
  assert.ok(!macReleases.some(r => r.build === 7))
  assert.match(prose('build-eight'), /first public Mac preview/)
  assert.match(prose('build-eight'), /temporary offline copy/)
  assert.match(prose('build-eight'), /recovered a draft.*offline with a test provider/)
  assert.match(prose('build-eight'), /haven’t tested an upgrade between two notarized builds/)
  assert.match(prose('build-seven'), /internal testing only/)
  assert.ok(prose('build-seven').includes('](/mac-preview#build-eight)'))
  assert.match(prose('build-seven'), /bundled helper separately from the Mac interface.*six turns.*both subscription sign-ins/)
  assert.match(prose('install'), /Apple silicon and macOS 15 or later/)
  assert.match(prose('install'), /Open the disk image.*Applications/)
  assert.match(prose('install'), /Codex.*Claude Code.*sign in/)
  for (const target of ['setup', 'connect', 'updates']) {
    assert.ok(prose('install').includes('](/mac-preview#' + target + ')'))
  }
  assert.match(prose('install'), /first preview manually/)
  assert.match(prose('updates'), /Lil Code Dev.*omits \*\*Check for Updates…/)
  assert.match(prose('updates'), /Lil Code → Check for Updates….*Install and Relaunch/s)
})

test('Mac setup, updates and recovery have distinct searchable sections', () => {
  assert.equal(searchGuides('Mac app')[0].path, '/mac-app')
  for (const [query, hash] of [
    ['Mac preview', undefined], ['Pixelbook', 'try-it'], ['Mac setup', 'setup'],
    ['0.1.0 (8)', 'build-eight'], ['build 8', 'build-eight'], ['0.1.0 (7)', 'build-seven'],
    ['build 7', 'build-seven'], ['Install the Mac preview', 'install'],
    ['Download for Mac', 'install'], ['SHA-256 checksum', 'install'], ['DMG', 'install'],
    ['Apple silicon', 'install'], ['Local Chat', 'setup'], ['Project Coding', 'setup'],
    ['Codex · ChatGPT', 'setup'], ['Review and Allow', 'approvals'],
    ['Load Accounts', 'add-codex-account'], ['Add Codex Account', 'add-codex-account'],
    ['OpenAI API key', 'add-codex-account'], ['Reload Accounts', 'add-codex-account'],
    ['Save Account', 'add-codex-account'], ['Choose an account', 'connect'],
    ['Check for updates', 'updates'], ['Sparkle', 'updates'],
    ['After a relaunch', 'relaunch'], ['Message unconfirmed', 'relaunch'],
    ['Missing helper', 'recovery'], ['expired sign-in', 'recovery'],
    ['Stop Local Server', 'stop-local-server'], ['different provider settings', 'stop-local-server'],
  ]) {
    const [result] = searchGuides(query)
    assert.equal(result.path, '/mac-preview', query)
    assert.equal(result.hash, hash, query)
  }
})

test('Mac recovery offers a confirmed idle stop and a separate reconnect', () => {
  const section = (path, id) => guides.find(g => g.path === path).sections.find(s => s.id === id).blocks
  const steps = section('/mac-preview', 'stop-local-server')
  assert.ok(steps.every(step => typeof step === 'string'))
  const text = steps.join('\n')
  assert.match(text, /different provider settings or missing Project Coding support/)
  assert.match(text, /started this exact server/)
  assert.match(text, /\*\*Stop Local Server…\*\*.*\*\*Cancel\*\*.*\*\*Stop Local Server\*\*/s)
  assert.match(text, /saves open drafts.*busy.*\*\*Connect\*\*/s)
  assert.match(text, /\*\*Load Accounts\*\*.*select the account to bill/)
  assert.doesNotMatch(text, /controlKey|service stop|kill\s|security find-/)
  for (const [path, id] of [
    ['/mac-preview', 'recovery'], ['/subscriptions', 'reconnect'], ['/server-lifecycle', 'safe-stop'],
  ]) assert.ok(section(path, id).join('\n').includes('](/mac-preview#stop-local-server)'))
})

test('Mac setup separates subscriptions, key billing and one-time approval', () => {
  const guide = guides.find(g => g.path === '/mac-preview')
  const prose = id => guide.sections.find(s => s.id === id).blocks.filter(b => typeof b === 'string').join('\n')
  const setup = prose('setup')
  for (const label of ['Codex · ChatGPT', 'Claude Code', 'Codex API key']) assert.ok(setup.includes(label))
  assert.ok(setup.includes('](/subscriptions#build-five)'))
  assert.ok(setup.includes('](/mac-preview#connect)'))
  assert.ok(prose('add-codex-account').includes('**Codex API key**'))
  assert.match(prose('connect'), /Local Chat.*I trust this project folder.*Project Coding.*I trust this folder for project coding/)
  assert.match(prose('connect'), /Use this separately billed Codex API account on this Mac/)
  assert.match(prose('approvals'), /Review and Decline…/)
  assert.match(prose('approvals'), /temporary offline copy/)
  assert.ok(prose('recovery').includes('](/subscriptions#project-access)'))
})

test('the server update walkthrough reconnects without writing or approving work', () => {
  const guide = guides.find(guide => guide.path === '/server-lifecycle')
  assert.equal(searchGuides('server lifecycle')[0].path, guide.path)
  const update = guide.sections.find(section => section.id === 'update-during-a-turn')
  const commands = update.blocks.filter(block => block.language === 'Shell').map(block => block.code)
  assert.deepEqual(commands, ['lil-code api call server.hello\n' + examples.read.code])
  const helper = guide.sections.find(section => section.id === 'mac-helper')
  assert.equal(searchGuides('Mac helper')[0].hash, helper.id)
  const links = helper.blocks.join('\n')
  for (const anchor of ['build', 'setup', 'updates']) {
    assert.ok(links.includes(`](/mac-preview#${anchor})`))
  }
})

test('service commands lead to the correct profile, external or stop example', () => {
  const guide = guides.find(guide => guide.path === '/server-lifecycle')
  for (const [query, hash, example] of [
    ['service discover', 'discover', serviceExamples.discover],
    ['service ensure', 'ensure', serviceExamples.ensure],
    ['service api', 'service-api', serviceExamples.api],
    ['external server', 'external', serviceExamples.external],
    ['service stop', 'safe-stop', serviceExamples.stop],
  ]) {
    const [result] = searchGuides(query)
    assert.equal(result.path, guide.path, query)
    assert.equal(result.hash, hash, query)
    assert.ok(guide.sections.find(section => section.id === hash).blocks.includes(example))
  }
  const discovery = guide.sections.find(section => section.id === 'discover')
  const states = discovery.blocks.find(block => block.rows).rows.map(([state]) => state)
  assert.deepEqual(states.sort(), ['occupied', 'ready', 'stale', 'starting', 'vacant'])
})

test('profile helpers keep secrets on stdin and target one instance for calls and stops', () => {
  const { ensure, api, external, stop } = serviceExamples
  assert.match(ensure.code, /input=data, text=True,\s+capture_output=True/)
  assert.match(ensure.code, /\["ensure", "--profile", profile\],\s+auth/)
  for (const helper of [api, stop]) {
    assert.match(helper.code, /"--profile", profile,\s+"--instance", instance_id/)
    assert.ok(helper.code.includes('{"controlKey": key}'))
    assert.doesNotMatch(helper.code, /passphrase/)
  }
  assert.ok(api.code.includes('"call", "server.hello", "-"'))
  assert.ok(external.code.includes('["ensure", "--external"]'))
  assert.doesNotMatch(external.code, /--profile|--instance|controlKey/)
  for (const helper of [ensure, api, external, stop]) assert.doesNotMatch(helper.code, /print\(|shell=True/)
})

test('the compatibility guide distinguishes development builds, profiles and live discovery', () => {
  const guide = guides.find(guide => guide.path === '/compatibility')
  assert.equal(searchGuides('api compatibility')[0].path, guide.path)
  assert.equal(guide.sections[0].id, 'guarantees')
  assert.match(guide.lead, /API and database schema can change.*HTTP v1/)
  assert.match(guide.sections[0].blocks.join(' '), /no guarantee of backward compatibility or database migration/)
  const profile = guides.find(g => g.path === '/server-lifecycle').sections.find(s => s.id === 'profile')
  assert.match(profile.blocks.join(' '), /earlier data format.*preview build 8.*original build.*\(\/server#profile\)/)
  assert.equal(reference.badge, 'Development build')
  const [result] = searchGuides('OpenAPI')
  assert.equal(result.path, guide.path)
  assert.equal(result.hash, 'offline')
  const offline = guide.sections.find(section => section.id === 'offline')
  assert.deepEqual(offline.blocks.filter(block => block.language === 'Shell').map(block => block.code),
    ['lil-code api openapi', 'lil-code api export'])
})

test('development walkthroughs start in new directories and distinguish the installed preview', () => {
  for (const { code } of [examples.serve, examples.servePeer, serviceExamples.discover]) {
    assert.match(code, /^profile=\$\(mktemp -d .*\) &&\nlil-code .*--profile "\$profile"$/)
    assert.doesNotMatch(code, /\.local\/share|Application Support/)
  }
  const preview = guides.find(g => g.path === '/mac-preview')
  assert.match(preview.lead, /0\.1\.0 \(8\)/)
  const instructions = preview.sections.find(s => s.id === 'setup').blocks.join(' ')
  assert.match(instructions, /Set Up Lil Code\*\* on build 8/)
  assert.doesNotMatch(instructions, /Set Up Lil Code Dev/)
  assert.deepEqual(preview.sections.find(s => s.id === 'setup').blocks.find(b => b.rows).rows.map(row => row[0]),
    ['Local Chat', 'Project Coding'])
})

test('the compatibility walkthrough checks the steering contract without starting a turn', () => {
  const guide = guides.find(guide => guide.path === '/compatibility')
  const discovery = guide.sections.find(section => section.id === 'discovery')
  const calls = discovery.blocks.filter(block => block.language === 'Shell').flatMap(block => block.code.split('\n'))
  assert.deepEqual(calls, [
    'lil-code api call server.hello', 'lil-code api list --json',
    'lil-code api describe turn.steer --json', 'lil-code api call client.current',
  ])
  const steer = catalog.find(method => method.name === 'turn.steer')
  assert.equal(steer.grant, 'run')
  assert.ok(steer.mutation)
  for (const field of steer.required) assert.ok(discovery.blocks.join(' ').includes('`' + field + '`'), field)
})

test('CLI calls have valid JSON and each mutation has its own request ID', () => {
  const requests = new Set()
  const blocks = guides.flatMap(guide => guide.sections.flatMap(section => section.blocks))
  for (const block of blocks) {
    if (typeof block === 'string' || block.language !== 'Shell') continue
    for (const [, name, json] of block.code.matchAll(/lil-code api call ([\w.]+) '([^']+)'/g)) {
      const params = JSON.parse(json)
      const method = assertInput(name, params)
      if (!method.mutation) continue
      assert.ok(params.requestId && !requests.has(params.requestId), name)
      requests.add(params.requestId)
    }
  }
  assert.ok(requests.size > 0)
})

test('wire examples have the correct content length and SSE frame boundaries', () => {
  const [headers, body] = examples.describe.code.split('\n\n')
  assert.ok(headers.includes('Content-Length: ' + Buffer.byteLength(body)))
  assert.equal(JSON.parse(body).method, 'project.list')
  assert.ok(examples.events.code.endsWith('\n\n'))
  for (const frame of examples.events.code.trim().split('\n\n')) {
    const [event, data] = frame.split('\n')
    assert.match(event, /^event: (ready|changed)$/)
    JSON.parse(data.replace(/^data: /, ''))
  }
})

test('the downloadable client follows the same steps as the article', () => {
  assert.equal(guides.find(guide => guide.path === '/build-a-client').download, 'watch.py')
  const [result] = searchGuides('download watch.py')
  assert.equal(result.path, '/build-a-client')
  assert.equal(result.hash, undefined)
  assert.equal(examples.readClient.code.replace(/refresh\(\)$/, examples.watchClient.code) + '\n', clientSource)
})

test('each standalone download has a guide, a matching command and a searchable link', () => {
  const downloads = []
  for (const guide of guides) {
    for (const { id, blocks } of guide.sections) {
      for (const { download } of blocks) {
        if (!download) continue
        downloads.push(download)
        assert.ok(blocks.some(block => block.language === 'Shell' && block.code.includes('./' + download)))
        const [result] = searchGuides('download ' + download)
        assert.equal(result.path, guide.path)
        assert.equal(result.hash, id)
      }
    }
  }
  assert.ok(downloads.includes('mcp_stdio.py'))
  assert.deepEqual(downloads.sort(), readdirSync(new URL('../public/examples/', import.meta.url)).sort())
})

test('all exported methods have one searchable and addressable reference entry', () => {
  const methods = reference.sections.flatMap(section => section.methods ?? [])
  assert.equal(new Set(methods.map(method => methodId(method.name))).size, catalog.length)
  assert.deepEqual(methods.map(method => method.name).sort(), catalog.map(method => method.name).sort())
  const ids = new Set(reference.sections.map(section => section.id))
  for (const { name } of methods) {
    const hash = methodId(name)
    assert.ok(!ids.has(hash))
    const [result] = searchGuides(name)
    assert.equal(result.path, '/api')
    assert.equal(result.hash, hash)
  }
  assert.equal(filterReference(reference, 'remote.approval.respond').sections.length, 1)
  assert.equal(filterReference(reference, 'no-such-method').sections.length, 0)
  assert.equal(searchGuides('cli')[0].path, '/cli')
  assert.equal(searchGuides('what syncs')[0].path, '/what-syncs')
  assert.equal(searchGuides('device identity keys')[0].path, '/what-syncs')
})

test('the public catalog excludes request values and detects inconsistent discovery', () => {
  const method = { name: 'example.read', summary: 'Read a value', mutation: false, grant: 'read' }
  const description = {
    method, example: { key: 'example-only' },
    inputSchema: { type: 'object', properties: { key: { default: 'private-default' } }, required: ['key'] },
    resultSchema: { type: 'object', properties: { data: {} } },
  }
  const input = { version: 1, methods: [method], descriptions: [description] }
  assert.deepEqual(publicMethods(input), [{ ...method, required: ['key'], optional: [], result: ['data'] }])
  assert.throws(() => publicMethods({ ...input, descriptions: [] }))
  assert.throws(() => publicMethods({ ...input, version: 2 }))
})

test('the reader, optional reviewer and MCP bridge request separate project grants', () => {
  const expected = { 'watch.py': ['read'], 'review.py': ['read', 'approve'], 'mcp_stdio.py': ['mcp'] }
  for (const [file, scopes] of Object.entries(expected)) {
    const guide = guides.find(g => g.download === file ||
      g.sections.some(section => section.blocks.some(block => block.download === file)))
    const section = guide.sections.find(s => s.blocks.some(block => block.download === file)) ?? guide.sections[0]
    const issue = section.blocks.find(block => block.code?.startsWith('lil-code api call client.issue '))
    const issued = JSON.parse(issue.code.split("'")[1])
    assert.equal(issued.projectId, 'p1')
    assert.deepEqual(issued.scopes, scopes, file)
    assert.ok(!issued.accountId)
  }
  assert.doesNotMatch(clientSource, /approval\.respond|--interactive/)
})
