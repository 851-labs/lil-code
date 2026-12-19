# Lil Code Docs

The [Lil Code docs](https://code.lil.tech) use React, TypeScript, TanStack Router and Vite. The site runs independently of the Mac app, Rust server, CLI and any accounts. Fonts, icons, illustrations and search are local.

## Run

From `site/`, use Node.js 24 or newer and npm. Install the locked dependencies once.

```sh
npm ci
npm run dev
```

Open the loopback URL Vite prints. The introduction is at `/`. Choose **Guides → What syncs** or load `/what-syncs` directly.

## Check a production build

```sh
npm test
npm run build
npm run preview
```

Tests check routes, anchors, search, method coverage, example inputs, sync rows and the Python downloads without connecting to a server. Build runs the TypeScript checker, then writes static assets to the ignored `dist/` directory. Preview serves those files on loopback and falls back to the entry document for direct links. Stop either local server with Control-C.

Check direct loads and reloads, narrow navigation, keyboard search (Command-K or Control-K), code copying and section links. Resize to 320 CSS pixels and verify the behavior table wraps without clipping.

When changing a standalone download, run `python3 -I -S -B tests/test_examples.py` with Python 3.9 or later. These optional tests use in-memory replies to check tool selection and approval decisions. The site build needs only Node and npm.

## Refresh the API reference

Use a local `lil-code` executable from the same revision as the server you are documenting. The offline export needs no profile, token, account or running server. From `site/`, check the existing reference first.

```sh
lil-code api export | npm run import:api -- --check
```

To update it, run the importer without `--check`, review the content changes and test the site.

```sh
lil-code api export | npm run import:api
npm run check
```

`scripts/import-api.mjs` checks the v1 catalog against all descriptions. It projects the public method names, summaries, grants, mutation flags and top-level field names into `src/methods.json`. This checked-in data keeps site builds independent of Rust. Add any new method families to `src/reference.ts`. Every method needs exactly one group and a searchable link such as [turn.start](https://code.lil.tech/api#turn-start).

## Deploy to Cloudflare

Every push to `main` triggers [Cloudflare Workers Builds](https://developers.cloudflare.com/workers/ci-cd/builds/), even when only files outside `site/` change. Cloudflare runs the guide tests, type-checks the site and builds it with Vite. A failed check leaves the previous deployment live.

Run `npm run deploy:check` from `site/` to run the same checks and inspect Wrangler’s upload without publishing anything.

The `lil-code-docs` Worker serves `dist/` at `code.lil.tech`. The single-page fallback in `wrangler.jsonc` lets readers open a guide directly. `public/_headers` keeps HTML unmodified and lets browsers cache files with content hashes.

Cloudflare stores the Git connection and deployment credentials. To review the configuration, open **Workers & Pages → lil-code-docs → Settings → Builds**.

| Setting | Value |
| --- | --- |
| GitHub repository | `851-labs/lil-code` |
| Production branch | `main` |
| Root directory | `/site` |
| Build command | `npm run check` |
| Deploy command | `npm run deploy` |
| Watch paths | Include `*` with no exclusions |
| Branch previews | Off |

After a push, match the build’s commit with the GitHub commit and reload [What syncs](https://code.lil.tech/what-syncs) directly.

### Reserved Mac preview paths

Only `/updates/macos/preview/*` runs [the Worker first](https://developers.cloudflare.com/workers/static-assets/routing/worker-script/). Missing objects return HTTP 404. To check this locally after building, run `npx wrangler dev --local` and request `/updates/macos/preview/appcast.xml` on the printed loopback URL. Vite preview skips the Worker.

`src/updates.ts` accepts only `appcast.xml` and `downloads/<sha256>/Lil-Code-<version>-<build>-arm64.dmg`. It preserves the bytes, revalidates the XML and marks each content-addressed image immutable. Signing and approval belong to the release process.

The site ships without update files. Every deployment replaces its assets. Future publishing must include the approved feed and all retained images under `dist/updates/macos/preview/` on every build. [Cloudflare limits each static file to 25 MiB](https://developers.cloudflare.com/workers/platform/limits/). Keep private handoffs, candidate feeds and test files out of the site.

## Edit the guides

- `src/guides.ts` defines the guide types, reading order and introductory guides. Keep public paths and section IDs stable.
- `src/server.ts`, `src/operations.ts`, `src/integrations.ts` and `src/protocol.ts` cover user-facing server workflows. Keep the server’s build and test internals in its own directory.
- `src/lifecycle.ts` covers [server updates](https://code.lil.tech/server-lifecycle). `src/compatibility.ts` explains [HTTP v1 guarantees](https://code.lil.tech/compatibility), including when to use live discovery, the native catalog or the offline OpenAPI document.
- `src/examples.ts` provides typed snippet helpers. Vite serves [watch.py](https://code.lil.tech/examples/watch.py) from the same source as the read-only client walkthrough. Use `shell(call(...))` for example calls so tests can check method names, parameters and request IDs.
- `public/examples/` holds the [MCP bridge](https://code.lil.tech/examples/mcp_stdio.py) and [optional approval client](https://code.lil.tech/examples/review.py). Add a `download` block and a matching command to the relevant guide. Check the permission requirements before publishing a script.
- `src/main.tsx` registers routes. `src/navigation.tsx` and `src/search.ts` use the same content to build navigation and search.
- `src/article.tsx` renders text, accessible tables and copyable examples. Prefer short two-column behavior tables for comparisons. Use text labels alongside icons.
- `src/style.css` provides the responsive layout, themes and print rules. Illustrations are in `public/`.

Identify simulated behavior and label unshipped features and commands as design previews. Check method names and payloads against the current server contract before presenting a command as available.
