# Lil Code Docs

This local React site uses TypeScript, TanStack Router and Vite. It runs independently of the Mac app, Rust server, CLI and any accounts. Fonts, icons, illustrations and search are local.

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

## Edit the guides

- `src/guides.ts` defines the content, page order, paths and sections. Use stable section IDs for deep links.
- `src/examples.ts` provides typed snippets and the downloadable Python client. Adapt generated method examples there when they become available.
- `src/main.tsx` registers the routes. `src/navigation.tsx` builds navigation and search from the same guides.
- `src/article.tsx` renders text, accessible tables and copyable examples. Prefer short two-column behavior tables for comparisons. Use text labels alongside icons.
- `src/style.css` provides the responsive layout, themes and print rules. Illustrations are in `public/`.

Identify simulated behavior and label unshipped features and commands as design previews. Check method names and payloads against the current server contract before presenting a command as available.
