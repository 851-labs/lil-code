# Lil Code

Lil Code is a local-first development environment for working with coding agents across projects. A Rust server manages threads, accounts and agent runs. The CLI and third-party clients can use its HTTP API and subscribe to live updates.

This project is in development. The macOS app and its component playground currently use simulated data. You can try them without starting a server or connecting an account.

## Explore the project

| Directory | What’s inside | Run from that directory |
| --- | --- | --- |
| `macos/` | Native AppKit client and component playground | `swift run lil-code` or `swift run lil-code-playground` |
| `server/` | Rust server, CLI and API protocol | `cargo run -- --help` |
| `site/` | Documentation and examples | `npm ci && npm run dev` |

See `macos/PLAYGROUND.md` for the UI examples, `server/PROTOCOL.md` for the API and `site/README.md` for the docs workflow.

## License

[MIT](LICENSE) © 2026 851 Labs
