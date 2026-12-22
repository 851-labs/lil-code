# lil-code-sessions

Reserves one slot per active conversation. Only successful turns can return reusable handles. The cache counts each shared process once against its estimated memory budget. Expiry, capacity pressure, revocation and shutdown release handles.

The [agents crate](../agents/) checks the account, sandbox and native session before each reuse. The [runtime](../runtime/) owns the conversation and its history.

[Source](src/lib.rs) · [Tests](tests/)
