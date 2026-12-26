# Miso

Miso is a local-first development environment for working with coding agents across projects. Start a thread in the [CLI](https://code.lil.tech/cli) or a client you build yourself. The Rust server manages threads, accounts and agent runs. Third-party clients can use its public HTTP API and subscribe to live updates.

A new Mac app is being written in [blood-gpu](blood-gpu/). There is no download yet.

## Explore the project

**Development builds.** The API and database schema can change between revisions. Build the client and server from the same checkout. Use a [fresh test profile](https://code.lil.tech/server#profile) and a disposable project. See [API compatibility](https://code.lil.tech/compatibility) before switching versions.

Clone the repository, then choose a component.

```sh
git clone https://github.com/851-labs/miso.git
cd miso
```

| Directory | What you’ll need | Run from that directory |
| --- | --- | --- |
| [Mac client](blood-gpu/), in progress | macOS 15 or later and Xcode’s command line tools | `./b code`, `./b miso-ui` or `./b pixelbook` |
| [Server and CLI](server/) | [Rust build tools](server/README.md#development) | `cargo run --locked -- --help` |
| [Documentation site](site/) | Node.js 24 or later and npm | `npm ci && npm run dev` |

Connect a client using the [HTTP API and event stream](https://code.lil.tech/protocol), [build a client](https://code.lil.tech/build-a-client) or [run and edit the guides](site/README.md).

## License

[MIT](LICENSE) © 2026 851 Labs
