// Walkthrough inputs and the Python download share these typed examples.
export type Example = {
  language: 'Shell' | 'HTTP' | 'SSE' | 'Python' | 'JSON'
  code: string
  testAgent?: boolean
}

export type PythonFile = 'watch.py' | 'mcp_stdio.py' | 'review.py'

const readClient = `from getpass import getpass
from http.client import HTTPConnection
import json
import sys

port = int(input("Local server port: "))
token = getpass("Read token: ")
headers = {
    "Authorization": "Bearer " + token,
    "Content-Type": "application/json",
}

def call(method, params):
    conn = HTTPConnection("127.0.0.1", port, timeout=10)
    try:
        conn.request(
            "POST", "/v1/" + method,
            json.dumps(params), headers
        )
        with conn.getresponse() as reply:
            if reply.status != 200:
                raise SystemExit(
                    f"{method}: HTTP {reply.status}"
                )
            return json.load(reply)
    finally:
        conn.close()

hello = call("server.hello", {})
if hello["version"] != 1 or "sse" not in hello["capabilities"]:
    raise SystemExit("Expected API v1 with SSE")
catalog = call("api.list", {})
methods = {entry["name"] for entry in catalog["methods"]}
if len(sys.argv) > 1 and "thread.read" not in methods:
    raise SystemExit("Thread reading unavailable")
if "project.list" not in methods:
    raise SystemExit("Project listing unavailable")

def refresh():
    projects = call("project.list", {})["projects"]
    print([project["name"] for project in projects])
    if len(sys.argv) > 1:
        params = {"threadId": sys.argv[1]}
        thread = call("thread.read", params)
        print(json.dumps(thread, indent=2))`

const watchClient = `stream = HTTPConnection("127.0.0.1", port, timeout=60)
stream.request("GET", "/v1/events", headers=headers)
with stream.getresponse() as events:
    if events.status != 200:
        raise SystemExit(f"Events: HTTP {events.status}")
    event = b""
    for line in events:
        if line.startswith(b"event:"):
            event = line[6:].strip()
        elif not line.strip():
            if event in (b"ready", b"changed"):
                refresh()
            event = b""
print("Disconnected. Run again to refresh.")`

export const clientSource = readClient + '\n\n' + watchClient + '\n'

// Keep the command and JSON together. Long arguments use shell-safe multiline
// quoting so copying a wrapped example preserves the exact request.
export function call(method: string, params: Record<string, unknown> = {}) {
  const command = 'lil-code api call ' + method
  const compact = JSON.stringify(params)
  const json = command.length + compact.length <= 36 ? compact : JSON.stringify(params, null, 2)
  return command + " '" + json.replaceAll("'", "'\\''") + "'"
}

export function shell(...lines: string[]): Example {
  return { language: 'Shell', code: lines.join('\n') }
}

const freshProfile = 'profile=$(mktemp -d "${TMPDIR:-/tmp}/lil-code-dev.XXXXXXXX") &&'

export const serviceExamples = {
  discover: shell(
    freshProfile,
    'lil-code service discover --profile "$profile"',
  ),
  ensure: {
    language: 'Python',
    code: `import json
from subprocess import run

def service(args, *records):
    data = "".join(
        json.dumps(r) + "\\n" for r in records
    )
    result = run(
        ["lil-code", "service", *args],
        input=data, text=True,
        capture_output=True, check=True,
    )
    return json.loads(result.stdout)

def ensure(profile, key, passphrase=None):
    auth = {"controlKey": key}
    if passphrase is not None:
        auth["passphrase"] = passphrase
    return service(
        ["ensure", "--profile", profile],
        auth,
    )`,
  },
  api: {
    language: 'Python',
    code: `def hello(profile, instance_id, key):
    return service(
        [
            "api", "--profile", profile,
            "--instance", instance_id,
            "call", "server.hello", "-",
        ],
        {"controlKey": key}, {},
    )`,
  },
  external: {
    language: 'Python',
    code: `def check_external(url, token, device_id):
    return service(
        ["ensure", "--external"],
        {
            "url": url, "token": token,
            "deviceId": device_id,
        },
    )`,
  },
  stop: {
    language: 'Python',
    code: `def stop(profile, instance_id, key):
    return service(
        [
            "stop", "--profile", profile,
            "--instance", instance_id,
        ],
        {"controlKey": key},
    )`,
  },
} satisfies Record<string, Example>

export const examples = {
  build: shell('cd server', 'cargo build --locked', 'export PATH="$PWD/target/debug:$PATH"'),
  serve: shell(freshProfile, 'lil-code serve --profile "$profile"'),
  servePeer: shell(freshProfile, 'lil-code serve --peer-bind 192.168.1.20:47890 --profile "$profile"'),
  inspect: {
    language: 'Shell',
    code: `{
  printf 'Local URL: '
  read -r LIL_CODE_URL
  printf 'Session token: '
  read -rs LIL_CODE_TOKEN
  printf '\\n'
  export LIL_CODE_URL LIL_CODE_TOKEN
  lil-code api call server.hello '{}'
  lil-code api describe project.list
}`,
  },
  discover: shell('lil-code api list'),
  describeTurn: { language: 'Shell', code: 'lil-code api describe turn.start' },
  sidebar: shell(
    call('client.current'),
    call('agent.list'),
    call('account.list'),
    call('project.list'),
    call('thread.list', { includeArchived: true }),
    call('sidebar.read'),
  ),
  createSection: shell(
    call('section.create', { requestId: 'create-review', name: 'Review' }),
  ),
  moveConversation: shell(
    call('thread.update', { requestId: 'move-to-review', threadId: 't1', placement: { kind: 'section', sectionId: 's1' } }),
    call('sidebar.group', { requestId: 'group-rest', groupBy: 'project' }),
    call('sidebar.read'),
  ),
  testAccount: {
    language: 'Shell',
    testAgent: true,
    code: call('account.save', {
      requestId: 'demo-account', name: 'Practice', agent: 'fake', auth: 'none',
    }),
  },
  chat: {
    language: 'Shell',
    testAgent: true,
    code: call('thread.start', {
      requestId: 'demo-chat', accountId: 'acct1', access: 'none', prompt: 'hello',
    }),
  },
  register: {
    language: 'Shell',
    code: [
      call('project.register', { requestId: 'new-project', path: '/tmp/demo', trusted: true }),
      call('project.list'),
    ].join('\n'),
  },
  start: {
    language: 'Shell',
    testAgent: true,
    code: call('thread.start', {
      requestId: 'start-1',
      accountId: 'acct1',
      projectId: 'p1',
      location: { kind: 'local' },
      access: 'edit',
      prompt: 'ask',
    }),
  },
  read: {
    language: 'Shell',
    testAgent: true,
    code: call('thread.read', { threadId: 't1' }),
  },
  approve: {
    language: 'Shell',
    testAgent: true,
    code: call('approval.respond', {
      requestId: 'answer-1',
      threadId: 't1',
      turnId: 'u1',
      approvalId: 'a1',
      decision: 'allowOnce',
    }),
  },
  followUp: {
    language: 'Shell',
    testAgent: true,
    code: [
      call('changes.diff', { threadId: 't1' }),
      call('turn.start', {
        requestId: 'follow-1', threadId: 't1', expectedHeadTurnId: 'u1',
        access: 'none', prompt: 'hello',
      }),
    ].join('\n'),
  },
  describe: {
    language: 'HTTP',
    code: `POST /v1/api.describe HTTP/1.1
Host: 127.0.0.1:<port>
Authorization: Bearer <token>
Content-Type: application/json
Content-Length: 25

{"method":"project.list"}`,
  },
  events: {
    language: 'SSE',
    code: 'event: ready\ndata: {}\n\nevent: changed\ndata: {"projectId":"p1"}\n\nevent: changed\ndata: {}\n\n',
  },
  issue: {
    language: 'Shell',
    code: call('client.issue', { requestId: 'reader-1', projectId: 'p1', scopes: ['read'] }),
  },
  issueReviewer: shell(call('client.issue', {
    requestId: 'reviewer-1', projectId: 'p1', scopes: ['read', 'approve'],
  })),
  review: shell('python3 -I -S -B ./review.py t1 --interactive'),
  revoke: {
    language: 'Shell',
    code: call('client.revoke', { requestId: 'revoke-1', clientId: 'c1' }),
  },
  readClient: { language: 'Python', code: readClient + '\n\nrefresh()' },
  watchClient: { language: 'Python', code: watchClient },
} satisfies Record<string, Example>
