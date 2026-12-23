# The desktop finder searches what views show

**Solves:** A user can search the text of one view, or of every view in a project, from one search
bar that works the same for every application, where today nothing on the desktop can be searched.

## Status: proposed

Depends on [ADR 0052](archive/0052-controls.md) (controls), and on an ADR for
[P14](../../ROADMAP.md#p14-controls-take-text-input-keys-and-the-ime) that is not written yet,
because the finder's query field is the first control that takes text input.

## Problems this ADR should solve

- [P15](../../ROADMAP.md#p15-the-text-instances-show-can-be-searched): fully, in three phases.
- [P14](../../ROADMAP.md#p14-controls-take-text-input-keys-and-the-ime): not solved here. The
  finder is the first control that needs it, so its query field states what P14's design has to
  provide.

## Context

Nothing on the desktop can be searched. An application that wants search has two shapes to choose
from:

- **A desktop finder.** The desktop draws one search bar. Applications opt in through a protocol,
  do the matching, and draw their own highlights.
- **An application find bar.** Each application draws its own bar in a second massive view of its
  instance, an *attachment view*, that the desktop places next to the application's view. It
  searches only that view.

Under [ADR 0052](archive/0052-controls.md), a bar that the desktop draws in window space is a control
anchored to the desktop's viewport leaf in camera space, as `Badge` (the zoom level indicator) is,
so the desktop finder needs no mechanism of its own. An application find bar needs secondary views
of an instance, moving the keyboard focus between the views of one instance, and views that declare
which keys they capture, and none of these exists.

The text a view shows belongs to its application. Only the application knows how that text maps to
what it draws, such as lines that wrap, content scrolled out of sight, or lines that keep arriving
as in the logs example (`examples/logs`). So only the application can match against its text, map a
match back to where it is drawn, and draw a highlight under its glyphs.

## Decision

Searching is split along that ownership. The desktop owns the **finder**: the query, where the
search applies, and moving between matches across views. Each application owns the matching and
the highlights inside its **searchable views**. The two talk through a small search protocol in
`massive-applications`.

### The finder is a desktop control

- `FinderControl` is anchored to the desktop's viewport leaf in camera space, like `Badge`. It sits
  at one of 8 points around the window's edge (the four corners and the four edge centers), starting
  at the top right, and it is regular-sized at every zoom level. It owns the query, the options
  (case, regex), and its point, which it keeps for the session.
- Its query field is a text field control. It holds the input focus while the user types, so the
  editing keys reach it before desktop shortcuts, and the desktop places the IME area at its caret.
  How a control receives keys and the IME is P14's design. The finder only states the need.
- `Cmd+F` opens the finder, or selects its query when it is open. `Esc` closes it.
- Clicking into a view moves the input focus into the view while the finder stays open, so typing
  goes to the application and the highlights remain (ADR 0020's input focus). While a search is
  open, the desktop handles `Cmd+G` and `Cmd+Shift+G` everywhere, so stepping works from either
  place.

### Where the search applies

The **search scope** is the keyboard-focused target. The finder searches every searchable view at
or below it in the target tree: one view when an instance is focused, every searchable view in a
project when the project is focused. When the keyboard-focused target changes while the finder is
open, the scope follows it and the query runs again. Zooming out from an instance to its project
therefore widens the search, as zooming is relative to the keyboard-focused target.

### The search protocol

A view opts in with `View::set_searchable(capabilities)`. `capabilities` says which options it
supports. A view that never opts in is not searched, and its instance shows no count.

The desktop sends `ViewEvent::Search(request)` to a searchable view:

| Request | What the view does |
| --- | --- |
| `Query { generation, text, options }` | Matches `text`, highlights every match, picks a current match, and reveals it |
| `Step { direction }` | Moves the current match to the next older or newer one. Answers whether it moved or reached its end |
| `EnterFrom { end }` | Stepping arrived from another view. Makes the first or last match current |
| `End { keep_selection }` | Clears the highlights. With `keep_selection`, the current match becomes the selection |

The view answers with `View::report_search(status)`, where `status` holds the `generation` it
answers, the match count, and the current match's index. A view also reports unasked when its
content changes the result, as a log view does when lines arrive. The `generation` lets the
finder drop answers to a query it has replaced.

The protocol is public API that every application inherits, so it starts with highlighting only.
Showing only the matching lines (a filter mode) waits until an application needs it.

### Across views

When the scope holds more than one searchable view:

- Each instance title bar in the scope shows its instance's match count, and instances without
  matches dim.
- A step past the last match of a view moves the keyboard focus to the next view with matches,
  through navigate-to-target (ADR 0002), so the camera follows, and sends it `EnterFrom`. The order
  is the order of the target tree.
- Every instance matches on its own thread (ADR 0009), so a search across many views runs in
  parallel. Answers arrive about one frame after the request.

### What a searchable view does

A searchable view answers the protocol under these rules, which keep the finder's behavior the same
across applications:

- It searches all of its content, including what is scrolled out of sight, and a match may cross
  the places where its lines wrap.
- Its matches stay put when new content arrives. New content runs the query again, at most once a
  frame, and the view reports a new status.
- It draws highlights as visuals of their own below its text, so stepping never reshapes text, and
  it scrolls only to reveal a current match that is out of sight or under the finder.

### There is no application find bar

An application draws no search bar of its own. `Cmd+F` on a focused instance opens the desktop
finder with that instance's views as its scope, which gives the user what an application find bar
gives, from the same bar that searches a whole project. What an application find bar would own, the
application still owns: the matching, the highlights, and revealing a match. What it would add, a
bar, its keys, and a second view to hold it, the desktop provides once for all applications.

## Phases

1. `FinderControl` with its query field, after ADR 0052's Phase 4 and P14's ADR. The protocol with
   `Query`, `Step`, and `End`. The scope is only the focused view. A client implements the protocol
   for its views.
2. Scopes with several views: counts on title bars, dimming, `EnterFrom`, and stepping across views.
3. A filter mode, once an application needs it.

## Open decisions

- **Revealing under the finder.** A view scrolls a match out from under the finder, so it needs the
  part of itself the finder covers. Whether that area travels with every request or as an event of
  its own when it changes is open.
- **The order of matches across views.** The order of the target tree is the default. Whether a
  matrix's reading order is the better order for a user is open.
- **How a dimmed instance looks**, and whether dimming uses placement visibility or a control's own
  alpha.

## Considered options

- **An application find bar in an attachment view.** It needs secondary views of an instance, moving
  the keyboard focus between the views of one instance, and capture declarations for its keys,
  and every application that wants search would build its own bar. Rejected because the desktop
  finder needs none of these and searches across views too.
- **The desktop matches against text that views export.** The protocol would carry text instead of
  queries. Rejected because only the application knows how its text maps to what it draws, such
  as wrapped lines and wide glyphs, and because exporting all of a view's content on every change
  costs more than matching where the text already lives.
- **A finder attached to the focused target in the scene.** It would shrink and move with the
  camera. Rejected because the bar must stay readable at every zoom level, which a window overlay
  gives.
