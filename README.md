# Miso

Miso is a local-first development environment for working with coding agents across projects. Start a thread in the [Mac preview](https://code.lil.tech/mac-preview#install), the [CLI](https://code.lil.tech/cli) or a client you build yourself. The Rust server manages threads, accounts and agent runs. Third-party clients can use its public HTTP API and subscribe to live updates.

## Get started with Mac preview 0.1.0 (8)

1. [Download and install the Mac preview](https://code.lil.tech/mac-preview#install) on a Mac with Apple silicon and macOS 15 or later. The signed app includes the local server.
2. For subscription access, install a supported [Codex or Claude Code CLI](https://code.lil.tech/subscriptions#project-access) and sign in on that Mac. A Codex API key uses separate billing.
3. Open **Lil Code** from Applications. In [Set Up Lil Code](https://code.lil.tech/mac-preview#setup), choose **Local Chat** to ask a question or **Project Coding** to work with files. Check the provider and project folder, then choose **Connect** and start a thread.

## Explore the project

**Development builds.** The API and database schema can change between revisions. Build the client and server from the same checkout. Use a [fresh test profile](https://code.lil.tech/server#profile) and a disposable project. Keep the installed preview’s profile with its bundled server. See [API compatibility](https://code.lil.tech/compatibility) before switching versions.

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
