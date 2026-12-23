PRAGMA journal_mode = WAL;
PRAGMA synchronous = FULL;
PRAGMA temp_store = MEMORY;
PRAGMA trusted_schema = OFF;
-- A list can span thousands of encrypted pages. Allow up to 8 MiB of
-- page cache on this connection, allocated on demand.
PRAGMA cache_size = -8192;
CREATE TABLE IF NOT EXISTS identity(slot INTEGER PRIMARY KEY CHECK(slot=1),seed BLOB NOT NULL);
CREATE TABLE IF NOT EXISTS private(
    kind TEXT NOT NULL, id TEXT NOT NULL, body TEXT NOT NULL,
    PRIMARY KEY(kind,id)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS records(
    seq INTEGER PRIMARY KEY AUTOINCREMENT,
    kind TEXT NOT NULL, id TEXT NOT NULL,
    stamp INTEGER NOT NULL, writer TEXT NOT NULL, body TEXT NOT NULL, sig TEXT NOT NULL,
    UNIQUE(kind,id)
);
CREATE INDEX IF NOT EXISTS clock ON records(stamp);
CREATE TABLE IF NOT EXISTS receipts(
    client TEXT NOT NULL, request TEXT NOT NULL, fingerprint BLOB NOT NULL, result TEXT NOT NULL,
    PRIMARY KEY(client,request)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS attestations(sig TEXT PRIMARY KEY, proof TEXT NOT NULL) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS local_clock(slot INTEGER PRIMARY KEY CHECK(slot=1), stamp INTEGER NOT NULL);
INSERT INTO local_clock(slot,stamp) SELECT 1,coalesce(max(stamp),0) FROM records WHERE true
  ON CONFLICT(slot) DO UPDATE SET stamp=max(stamp,excluded.stamp);
PRAGMA user_version = 3;
CREATE INDEX IF NOT EXISTS turn_page ON records(writer,json_extract(body,'$.threadId'),json_extract(body,'$.number')) WHERE kind='turn';
CREATE INDEX IF NOT EXISTS item_page ON records(writer,json_extract(body,'$.threadId'),json_extract(body,'$.turnId'),json_extract(body,'$.position')) WHERE kind='item';
