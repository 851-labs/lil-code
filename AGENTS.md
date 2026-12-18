# Working on Lil Code

- The project is public. Keep secrets, private profiles, signing material, local paths and build products out of commits. Review the files and diff before publishing.
- Push completed, tested changes directly to `origin/main`. Push at least once per completed ticket. For longer tickets, push each coherent, working step as soon as it passes its checks.
- Start commit subjects with the Linear ticket ID when the work has a ticket, for example `851-4589 Add API discovery to the CLI`.
- The Mac agent owns `macos/`, the Server agent owns `server/`, and the Docs agent owns `site/` and its deployment workflow. Coordinate shared files before editing them. The lead agent for each area integrates and pushes its helpers’ work.
- Other agents can be working in the same checkout. Stage explicit paths and commit only your own changes. Check the latest `main` before pushing. Preserve other work, resolve conflicts and rerun affected checks. Never force-push to `main`.
- Verify the commit on GitHub before marking the ticket done.
