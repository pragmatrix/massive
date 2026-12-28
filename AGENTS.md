# massive

A UI framework with a 3D desktop: shell, desktop, views, key delivery and the IME.

## Clients

massive stands on its own. Its code, comments and documents call a program built on it a client,
as `GLOSSARY.md` defines it, and describe a client only by what massive offers it. They take their
examples from massive itself, such as the desktop or the examples.

## Terms

`GLOSSARY.md` defines the desktop's terms. Check it, including its `_Avoid_` lists, before naming a
type, function or concept in code or an ADR, and add the term there when you introduce one.

`CONCEPTS.md` describes the mechanisms that combine several of these terms, with their rules and
their counterparts elsewhere. Read the concept before changing how keys, the focus, navigation, the
camera, hits, or entry animations work, and update it in the same change.

## ADRs

`docs/adr/` holds the decisions still being built. ADRs that are fully implemented or superseded
move to `docs/adr/archive/`. An implemented ADR there still applies. Every ADR opens with one
`**Solves:**` sentence under its title, which says in plain words what the decision solves and
leaves out how.

## Roadmap

`ROADMAP.md` lists the problems massive has to solve, each with its source and date, and the ADRs
that should solve them. Read it before writing or revising an ADR, and name in the ADR the problems
it should solve. Add a problem on top when a plan, an ADR or a design session names one, and mark
it solved in the change that solves it.

## Incremental work

Work after a change is proportional to what the change affects, never to how many items exist. A
pass over all items of a kind is a design error, even when the items are few or it measures faster.

## Exceptional behaviors

A guard, redirect, or fallback that users could expect to work differently is decided in
`desktop/src/policy/when.rs`. Read ADR 0029 before adding or changing one.

## Security

`docs/security.md` tracks the trust model, every security check, and the known gaps. A check that
guards what a process outside the desktop may do lives in `desktop/src/security.rs`, never in the
desktop policy. Read the document before touching the desktop socket, the CLI's inherited file
descriptor, or MCP, and update it in the same change.

## Tuning values

A size, duration, threshold, or easing curve that was picked by taste rather than derived lives in
`desktop/src/policy/constants.rs`, and a color lives in `desktop/src/policy/colors.rs`. A control in
`massive-controls` takes these values through its style. When it has a default style, that style
holds them, and the desktop's policy holds only what differs from it.

## Command behavior

What a command does is written down in its `DesktopCommand` or `ConfigurationCommand` doc
(`desktop/src/desktop_system/commands.rs`), `docs/keyboard-shortcuts.md`,
`docs/mcp-desktop-tools.md`, `GLOSSARY.md`, and the ADR that decided it. A change to that behavior
updates each of them that describes it.

## Key bindings

`docs/keyboard-shortcuts.md` lists every key binding of the desktop, the shell and the client, plus
planned and free keys. Consult it before choosing a key; update it in the same change that adds,
removes, or plans a binding, here or in a client.
