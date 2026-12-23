# Lil Code

Lil Code is a local-first development environment for working with coding agents across projects. Start a thread in the [Mac preview](https://code.lil.tech/mac-preview#install), the [CLI](https://code.lil.tech/cli) or a client you build yourself. The Rust server manages threads, accounts and agent runs. Third-party clients can use its public HTTP API and subscribe to live updates.

## Get started with Mac preview 0.1.0 (8)

1. [Download and install the Mac preview](https://code.lil.tech/mac-preview#install) on a Mac with Apple silicon and macOS 15 or later. The signed app includes the local server.
2. For subscription access, install a supported [Codex or Claude Code CLI](https://code.lil.tech/subscriptions#project-access) and sign in on that Mac. A Codex API key uses separate billing.
3. Open **Lil Code** from Applications. In [Set Up Lil Code](https://code.lil.tech/mac-preview#setup), choose **Local Chat** to ask a question or **Project Coding** to work with files. Check the provider and project folder, then choose **Connect** and start a thread.

## Try the development build

[Build Lil Code Dev with a fresh profile](https://code.lil.tech/mac-dev#build) and open the copy in the new folder. It has its own settings, drafts, Keychain entries and server data. The installed preview still uses the setup above.

1. Click [Get Started](https://code.lil.tech/mac-dev#first-run) and type in **New Thread**. You can start without a folder or an account.
2. [Choose a harness](https://code.lil.tech/mac-dev#accounts) in the composer. Codex and Claude Code share a [sidebar you can organize by project, host or section](https://code.lil.tech/mac-dev#organize). Each thread keeps its original account and billing. [API keys](https://code.lil.tech/mac-dev#settings) use separate billing.
3. [Choose or add a project](https://code.lil.tech/mac-dev#add-project) below the composer on **New Thread** when you need files. Choose [project access](https://code.lil.tech/projects-and-threads#access) in the composer. A new conversation starts with **No project access**, even in a trusted folder.

To explore the interface without a server or account, use the [simulated Mac app](https://code.lil.tech/mac-app) or [Pixelbook, the component gallery](macos/README.md#explore-with-sample-data).

## Explore the project

**Development builds.** The API and database schema can change between revisions. Build the client and server from the same checkout. Use a [fresh test profile](https://code.lil.tech/server#profile) and a disposable project. Keep the installed preview’s profile with its bundled server. See [API compatibility](https://code.lil.tech/compatibility) before switching versions.

Clone the repository, then choose a component.

```sh
git clone https://github.com/851-labs/lil-code.git
cd lil-code
```

| Directory | What you’ll need | Run from that directory |
| --- | --- | --- |
| [Mac app and Pixelbook](macos/) | macOS 15 or later and Swift 6 | `swift run lil-code --simulate` or `swift run pixelbook` |
| [Server and CLI](server/) | [Rust build tools](server/README.md#development) | `cargo run --locked -- --help` |
| [Documentation site](site/) | Node.js 24 or later and npm | `npm ci && npm run dev` |

Try the [AppKit component examples](macos/Sources/LilCode/Features/Examples/), connect a client using the [HTTP API and event stream](https://code.lil.tech/protocol), [build a client](https://code.lil.tech/build-a-client) or [run and edit the guides](site/README.md).

## License

[MIT](LICENSE) © 2026 851 Labs
