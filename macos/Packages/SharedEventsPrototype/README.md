# Shared events across Mac windows

This standalone Swift package exercises window lifetimes and refreshes with
fake clients. Neither app depends on it. Run from `macos/` on a Mac with
a GUI session. The view test uses a hidden AppKit window.

```sh
swift test --package-path Packages/SharedEventsPrototype --no-parallel --disable-xctest
swift test --package-path Packages/SharedEventsPrototype --no-parallel --disable-xctest -c release
```

## What to share

- Keep one `SharedEvents` instance for the window owners. Each
  `(serverID, accountID, grantID)` tuple owns one subscription, one snapshot
  cache and one refresh at a time. Supply stable, non-secret identifiers.
  Treat any change in authorization as a new scope. Close the old binding
  before opening another.
- A window gets the latest state on attachment. Its reducer owns its own
  selection and clears that selection when the row disappears. The owner
  must call `close()` when the window closes. The last close forgets the
  cache and cancels the subscription, pending read and scheduled retry.
- The injected source installs its listener before emitting `.ready`.
  Read once at that point to cover changes during a disconnect. Each
  `.changed` invalidates the whole list. During a read, any number of
  invalidations sets a single flag for one follow-up read. Changes during
  that follow-up can request another read.
- A disconnect invalidates callbacks before cancelling their handles.
  Keep the last list visible while one scheduled retry waits. A failed
  read keeps the list too. The next invalidation retries it. A successful
  read of the same revision clears the failure without replacing the list.
  The fake assumes full snapshots with unique agent IDs and monotonically
  increasing revisions within a scope, including across reconnects.

## What the tests establish

[SharedEventsTests](Tests/SharedEventsPrototypeTests/SharedEventsTests.swift)
holds the initial read open while 500 distinct agents start. Four windows
share one subscription and exactly two reads, with one outstanding at most.
Each window renders four times (connecting, ready, initial list, updated
list). The test compares every final row and revision 500. Other tests
deliver callbacks out of order, after cancellation and during cancellation.
Retries advance by hand. No timers or sleeps are needed.

[AgentListViewTests](Tests/SharedEventsPrototypeTests/AgentListViewTests.swift)
uses the same reducer and `LilCodeUI.NavigationList` for an immediate preview
and a manually driven client. A row press sends a selection action. The
control retains focus and scroll position when its data changes.

The counts describe this delivery schedule. They establish neither a frame
rate nor a bound on transport traffic. A live client would need to merge
invalidations **before** delivery to the main actor, perform reads and
decoding off the UI thread, and measure rendering separately. There is no
HTTP, SSE, authentication, real retry policy, service or app wiring here.
