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

Tests check routes, internal links, sync rows, wire examples and the Python download without connecting to a server. Build runs the TypeScript checker, then writes static assets to the ignored `dist/` directory. Preview serves those files on loopback and falls back to the entry document for direct links. Stop either local server with Control-C.

Check direct loads and reloads, narrow navigation, keyboard search (Command-K or Control-K), code copying and section links. Resize to 320 CSS pixels and verify the behavior table wraps without clipping.

## Deploy to Cloudflare

Every push to `main` triggers [Cloudflare Workers Builds](https://developers.cloudflare.com/workers/ci-cd/builds/), even when only files outside `site/` change. Cloudflare runs the guide tests, type-checks the site and builds it with Vite. A failed check leaves the previous deployment live.

Run `npm run deploy:check` from `site/` to run the same checks and inspect Wrangler’s upload without publishing anything.

The `lil-code-docs` Worker serves only `dist/` at `code.lil.tech`. The single-page fallback in `wrangler.jsonc` lets readers open a guide directly. `public/_headers` keeps HTML unmodified and lets browsers cache files with content hashes.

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

## Edit the guides

- `src/guides.ts` defines the content, page order, paths and sections. Use stable section IDs for deep links.
- `src/examples.ts` provides typed snippets and the downloadable Python client. Adapt generated method examples there when they become available.
- `src/main.tsx` registers the routes. `src/navigation.tsx` builds navigation and search from the same guides.
- `src/article.tsx` renders text, accessible tables and copyable examples. Prefer short two-column behavior tables for comparisons. Use text labels alongside icons.
- `src/style.css` provides the responsive layout, themes and print rules. Illustrations are in `public/`.

Identify simulated behavior and label unshipped features and commands as design previews. Check method names and payloads against the current server contract before presenting a command as available.
