# lil-code-store

Locks each local profile and stores its history, settings and request receipts in an encrypted SQLite database. It also signs records for replication.

The [sync](../sync/) crate verifies device membership and tracks replication progress.

[Source](src/lib.rs) · [Tests](tests/)
