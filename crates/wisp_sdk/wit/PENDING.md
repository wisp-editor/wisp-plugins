# Pending changes to the plugin API

Breaking changes to the `wisp:*` packages wait here until enough of them
gather to land together in one next major, as Zed's
`PENDING_CHANGES.md` does for its extension API. A major costs every
plugin a rebuild and Wisp an adapter for the old one, so it should carry
several changes, not one.

## The rule

- The API froze at 1.0.0, every package at once. A merge to Wisp's `main`
  spends a version: once released, a package's WIT at that version never
  changes.
- **A minor only adds:** a new host function, a new resource method, a new
  interface, a type used only by new functions, a new optional export
  interface. New events arrive in a new export interface added with the
  call that causes them.
- **A major breaks:** a new record field, a new enum, variant or flags
  case, a changed signature, a renamed or removed function, a new
  function in an existing export interface, any change to `wisp:types`,
  and a behavior change that breaks a documented promise. It lands beside
  the old major, which keeps working behind an adapter.
- What the host sends leaves room to grow: a host-sent enum or variant
  where a new kind is plausible has an `other(string)` case, so a later
  Wisp sends a new kind to old plugins as `other`. What a plugin sends
  (the `wisp:view` vocabulary, hook answers, test states) can't grow that
  way: a new kind there is a new major, so it waits here.
- Add an entry when a change is wanted and can't be a minor. Say what
  changes, in which package, and why. Mark it `not started`, `designed`
  or `built on a branch`. When the major lands, move its entries to the
  release notes and empty this list.

SDK 2.10 ships charts with axes and images as `wisp:visual@1.0.0`
attachments to text nodes. This keeps `wisp:view@2.0.0` unchanged.

## Candidates

Each waits for a real plugin that needs it.

- **A `view_title` menu slot.** A manifest slot for commands in a view's
  title bar; if what reaches the command needs a new `invocation` field in
  `wisp:commands`, that part is a major. Not started.
- **`terminal.write`.** Sending text to a terminal's program. A new
  function in `wisp:terminal/host` is a minor, so it may land without
  waiting here unless it comes with a breaking change. Not started.

## SDK 2.0.0

`wisp:view@2` groups the breaking declarations for forms, choices, tabs,
sortable columns and multiple selection. View v1 remains supported by
the host adapter. The desktop and scenario harness support the v2 controls. See [Step 32](../../../docs/handoff/plugin-platform-completeness.md).
