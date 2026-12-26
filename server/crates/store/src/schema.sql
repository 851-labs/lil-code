PRAGMA journal_mode = WAL;
PRAGMA synchronous = FULL;
PRAGMA temp_store = MEMORY;
PRAGMA foreign_keys = ON;
PRAGMA trusted_schema = OFF;
-- A list can span thousands of encrypted pages. Allow up to 8 MiB of
-- page cache on this connection, allocated on demand.
PRAGMA cache_size = -8192;
CREATE TABLE IF NOT EXISTS identity(slot INTEGER PRIMARY KEY CHECK(slot=1),seed BLOB NOT NULL);
CREATE TABLE IF NOT EXISTS private(
    kind TEXT NOT NULL, id TEXT NOT NULL, body TEXT NOT NULL,
    PRIMARY KEY(kind,id)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS record(
    seq INTEGER PRIMARY KEY AUTOINCREMENT,
    kind TEXT NOT NULL, id TEXT NOT NULL,
    stamp INTEGER NOT NULL, writer TEXT NOT NULL, body TEXT NOT NULL, sig TEXT NOT NULL,
    UNIQUE(kind,id)
);
CREATE INDEX IF NOT EXISTS clock ON record(stamp);
CREATE TABLE IF NOT EXISTS receipts(
    client TEXT NOT NULL, request TEXT NOT NULL, fingerprint BLOB NOT NULL, result TEXT NOT NULL,
    PRIMARY KEY(client,request)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS attestations(sig TEXT PRIMARY KEY, proof TEXT NOT NULL) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS local_clock(slot INTEGER PRIMARY KEY CHECK(slot=1), stamp INTEGER NOT NULL);
INSERT INTO local_clock(slot,stamp) SELECT 1,coalesce(max(stamp),0) FROM record WHERE true
  ON CONFLICT(slot) DO UPDATE SET stamp=max(stamp,excluded.stamp);

-- Only the log stores signed bytes. Readers project fields from the same
-- version that will be forwarded, without rebuilding or resigning the JSON.
CREATE VIEW IF NOT EXISTS thread AS
    SELECT id, writer, stamp, body,
           json_extract(body,'$.threadId') AS thread_id,
           json_extract(body,'$.projectId') AS project_id,
           json_extract(body,'$.accountId') AS account_id,
           json_extract(body,'$.imported.fingerprint') AS fingerprint,
           json_extract(body,'$.updatedAt') AS updated_at,
           json_extract(body,'$.status') AS status
    FROM record WHERE kind='thread' AND body!='null';
CREATE INDEX IF NOT EXISTS thread_import ON record(
    json_extract(body,'$.projectId'), json_extract(body,'$.imported.fingerprint'), id
) WHERE kind='thread' AND json_extract(body,'$.imported.fingerprint') IS NOT NULL;

CREATE VIEW IF NOT EXISTS turn AS
    SELECT id, writer, body, json_extract(body,'$.threadId') AS thread_id,
           json_extract(body,'$.number') AS number, json_extract(body,'$.status') AS status
    FROM record WHERE kind='turn' AND body!='null';
CREATE INDEX IF NOT EXISTS turn_page ON record(
    writer, json_extract(body,'$.threadId'), json_extract(body,'$.number')
) WHERE kind='turn';

CREATE VIEW IF NOT EXISTS entry AS
    SELECT id, writer, body, json_extract(body,'$.threadId') AS thread_id,
           json_extract(body,'$.turnId') AS turn_id, json_extract(body,'$.role') AS role,
           json_extract(body,'$.position') AS position
    FROM record WHERE kind='entry' AND body!='null';
CREATE INDEX IF NOT EXISTS entry_page ON record(
    writer, json_extract(body,'$.threadId'), json_extract(body,'$.turnId'), json_extract(body,'$.position')
) WHERE kind='entry';
CREATE INDEX IF NOT EXISTS entry_turn ON record(
    json_extract(body,'$.turnId'), json_extract(body,'$.position')
) WHERE kind='entry';
CREATE INDEX IF NOT EXISTS turn_thread ON record(json_extract(body,'$.threadId'))
    WHERE kind='turn';
CREATE INDEX IF NOT EXISTS entry_thread ON record(json_extract(body,'$.threadId'))
    WHERE kind='entry';
CREATE VIEW IF NOT EXISTS entry_attachment AS
    SELECT entry.writer, entry.thread_id, entry.turn_id, file.value AS metadata,
           json_extract(file.value,'$.attachmentId') AS attachment_id
    FROM entry CROSS JOIN json_each(entry.body,'$.attachments') AS file;
CREATE VIEW IF NOT EXISTS attachment AS
    SELECT id, writer, json_extract(body,'$.attachment') AS metadata
    FROM record WHERE kind='attachment';
CREATE VIEW IF NOT EXISTS patch AS
    SELECT id, seq FROM record WHERE kind='patch' AND body!='null';
CREATE VIEW IF NOT EXISTS project AS
    SELECT id, body, stamp, writer FROM record WHERE kind='project' AND body!='null';

CREATE VIEW IF NOT EXISTS account AS
    SELECT id, body FROM record
    WHERE kind='account' AND id NOT GLOB 'credential:*' AND body!='null';
CREATE VIEW IF NOT EXISTS credential AS
    SELECT id, json_extract(body,'$.agent') AS agent, json_extract(body,'$.credential') AS secret
    FROM record WHERE kind='account' AND id GLOB 'credential:*' AND body!='null';

CREATE VIEW IF NOT EXISTS title AS
    SELECT id, json_extract(body,'$') AS name FROM record WHERE kind='title' AND body!='null';
CREATE VIEW IF NOT EXISTS organization AS
    SELECT id, json_extract(body,'$') AS archived FROM record WHERE kind='organization' AND body!='null';
CREATE VIEW IF NOT EXISTS pin AS
    SELECT id, stamp, json_extract(body,'$') AS pinned FROM record WHERE kind='pin' AND body!='null';
CREATE VIEW IF NOT EXISTS pin_order AS
    SELECT id, json_extract(body,'$') AS position FROM record WHERE kind='pinOrder' AND body!='null';
CREATE VIEW IF NOT EXISTS section AS
    SELECT id, json_extract(body,'$') AS name FROM record WHERE kind='section' AND body!='null';
CREATE VIEW IF NOT EXISTS section_order AS
    SELECT id, json_extract(body,'$') AS position FROM record WHERE kind='sectionOrder' AND body!='null';
CREATE VIEW IF NOT EXISTS section_member AS
    SELECT id, stamp, json_extract(body,'$') AS section_id
    FROM record WHERE kind='sectionMember' AND body!='null';
CREATE VIEW IF NOT EXISTS member_order AS
    SELECT id, json_extract(body,'$') AS position FROM record WHERE kind='memberOrder' AND body!='null';

-- A rebind may share a path with another project. Only registration
-- rejects a path already bound to a live project.
CREATE TABLE IF NOT EXISTS binding(
    project_id TEXT PRIMARY KEY, path TEXT NOT NULL, trusted INTEGER NOT NULL, identity TEXT NOT NULL
) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS binding_path ON binding(path);
CREATE TABLE IF NOT EXISTS client(
    id TEXT PRIMARY KEY, hash BLOB UNIQUE NOT NULL CHECK(length(hash)=32),
    project_id TEXT, account_id TEXT, scopes TEXT NOT NULL,
    uses_checkout INTEGER NOT NULL, revoked INTEGER NOT NULL DEFAULT 0
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS native_login(
    agent TEXT PRIMARY KEY, account_id TEXT NOT NULL
) WITHOUT ROWID;
-- Worktree paths are reserved before the directory has an identity.
-- Removing one must keep the original project and billing choice.
CREATE TABLE IF NOT EXISTS thread_binding(
    thread_id TEXT PRIMARY KEY, path TEXT, identity TEXT, source TEXT, native INTEGER,
    CHECK(identity IS NULL OR path IS NOT NULL),
    CHECK(path IS NULL OR source IS NOT NULL)
) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS checkout_path ON thread_binding(path) WHERE path IS NOT NULL;
CREATE TABLE IF NOT EXISTS session(
    thread_id TEXT PRIMARY KEY, handle TEXT, rejected_at INTEGER,
    CHECK((handle IS NULL) != (rejected_at IS NULL))
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS checkpoint(
    turn_id TEXT PRIMARY KEY, body TEXT NOT NULL
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS delegation(
    child_thread TEXT PRIMARY KEY, child_turn TEXT NOT NULL UNIQUE,
    parent_thread TEXT NOT NULL, parent_turn TEXT NOT NULL, ordinal INTEGER NOT NULL,
    UNIQUE(parent_turn,ordinal), CHECK(child_thread!=parent_thread)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS upload(
    client_id TEXT NOT NULL, attachment_id TEXT NOT NULL,
    PRIMARY KEY(client_id,attachment_id)
) WITHOUT ROWID;

CREATE TABLE IF NOT EXISTS task(
    id TEXT PRIMARY KEY, source TEXT NOT NULL, info TEXT NOT NULL,
    due_at INTEGER GENERATED ALWAYS AS (json_extract(info,'$.nextDueAt')) STORED,
    paused INTEGER GENERATED ALWAYS AS (json_extract(info,'$.paused')) STORED NOT NULL,
    CHECK(id IS json_extract(info,'$.taskId'))
) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS task_due ON task(due_at,id) WHERE paused=0;
-- Deleting a definition leaves all attempts and their deduplication keys.
CREATE TABLE IF NOT EXISTS task_run(
    task_id TEXT NOT NULL, number INTEGER NOT NULL CHECK(number>0),
    started_at INTEGER NOT NULL CHECK(started_at>=0), thread_id TEXT, turn_id TEXT, error TEXT,
    CHECK((thread_id IS NULL) = (turn_id IS NULL)),
    CHECK((turn_id IS NULL) = (error IS NOT NULL)),
    PRIMARY KEY(task_id,number)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS task_slot(
    task_id TEXT NOT NULL, number INTEGER NOT NULL, due_at INTEGER NOT NULL CHECK(due_at>0),
    PRIMARY KEY(task_id,number), UNIQUE(task_id,due_at),
    FOREIGN KEY(task_id,number) REFERENCES task_run(task_id,number)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS task_event(
    task_id TEXT NOT NULL, number INTEGER NOT NULL, event_id TEXT NOT NULL,
    PRIMARY KEY(task_id,number), UNIQUE(task_id,event_id),
    FOREIGN KEY(task_id,number) REFERENCES task_run(task_id,number)
) WITHOUT ROWID;
CREATE VIEW IF NOT EXISTS task_history AS
    SELECT r.*, s.due_at, e.event_id FROM task_run r
    LEFT JOIN task_slot s USING(task_id,number)
    LEFT JOIN task_event e USING(task_id,number);

PRAGMA user_version = 5;
