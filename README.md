# Lil Code

Lil Code is a local-first development environment for working with coding agents across projects. A Rust server manages threads, accounts and agent runs. The CLI and third-party clients can use its HTTP API and subscribe to live updates.

This project is in development. The macOS app and its component playground currently use simulated data. You can try them without starting a server or connecting an account.

## Explore the project

Clone the repository, then choose a component. Each runs independently.

```sh
git clone https://github.com/851-labs/lil-code.git
cd lil-code
```

| Directory | What you’ll need | Run from that directory |
| --- | --- | --- |
| [Mac app and Playground](macos/) | macOS 15 or later and Swift 6 | `swift run lil-code` or `swift run lil-code-playground` |
| [Server and CLI](server/) | Rust with Cargo | `cargo run -- --help` |
| [Documentation site](site/) | Node.js 24 or later and npm | `npm ci && npm run dev` |

Try the [AppKit component examples](macos/Sources/LilCodeClient/Examples/), connect a client using the [HTTP API and event stream](https://code.lil.tech/protocol), or [run and edit the guides](site/README.md).

## License

[MIT](LICENSE) © 2026 851 Labs
