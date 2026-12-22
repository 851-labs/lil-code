# lil-code-sessions

Reserves one worker per active conversation. Only a successful turn can leave a worker idle for reuse. The manager retires idle workers on expiry, capacity pressure, revocation or shutdown.

The [agents crate](../agents/) checks the account, sandbox and native session before each reuse. The [runtime](../runtime/) owns the conversation and its history.

[Source](src/lib.rs) · [Tests](tests/)
