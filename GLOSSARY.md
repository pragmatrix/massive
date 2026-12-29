# Massive Desktop Interaction Context

This context defines the interaction and presentation language for desktop instance layout and visibility behavior. It exists to keep behavior terms consistent across layout, hit testing, text shaping, and rendering discussions.

## Language

**Desktop configuration**:
The set of projects, their assigned slots (each hosting a launcher or a nested project), and the startup launcher. It persists across sessions and names no root project — the desktop synthesizes one.
_Avoid_: settings, workspace, layout

**Configuration change**:
A change to the desktop configuration: adding the root project, assigning content to a slot or clearing it, moving slot content, or setting the startup launcher. Replacing content is a clear plus an assign, never in place. The only kind of change that persists across sessions.
_Avoid_: project change

**Configuration command**:
An operation a user asks for on the desktop configuration, such as assigning, clearing, moving, swapping, or pushing slot content, adding content next to a slot, grouping, ungrouping, or setting the startup launcher. It names its slots by ids and slot positions. The keyboard, the CLI, and the boot replay each turn what they mean into one, and the desktop system plans it into configuration changes, together with where the focus goes afterwards (ADR 0024). A `ConfigurationRequest` is not one: it is the CLI's message, which names content by names and target paths and becomes a command.
_Avoid_: configuration request

**Desktop**:
The hierarchy's virtual root target. It is never inserted explicitly and only parents the root project's target — the one node every hit-test miss maps to. The root project's framing is the outermost camera position.
_Avoid_: desktop depth, root project (the root project hangs *below* it)

**Project**:
A named group that owns a matrix of slots. A project without assigned slots is empty and still valid; assigning a project name into a slot creates one. Project names may repeat. Exactly one project is the root — synthesized by the desktop with the fixed id `ProjectId::ROOT` and named `Projects`, created by the boot flow's first command (`AddProject { under: None }`) — and every other project is nested in a slot of another project.
_Avoid_: workspace, section, top-level group

**Named project**:
A project given by its id and its name, as an assignment or a grouping names it (`NamedProject`). The configuration creates the project when it does not know the id yet, and then numbers the name when another project already uses it. Grouping always names a new project; boot re-assigns projects that already exist.
_Avoid_: new project (it may already exist), project spec, project template

**Slot**:
A position in a project's matrix, identified by its slot position. Every position is a slot. An assigned slot hosts either a launcher or a nested project, never both; an unassigned slot is empty. Clearing a slot makes it unassigned. Only assigned slots are stored, so a project whose slots are all unassigned stores none.
_Avoid_: cell, launcher cell, tile, container, occupied, empty placement

**Assigned slot**:
A slot that hosts a launcher or a nested project. Assigning content to an assigned slot replaces it, which is a clear plus an assign.
_Avoid_: occupied slot, filled slot

**Unassigned slot**:
A slot that hosts nothing. It is not stored, but it can still be named, for example by a selection or as the destination of a move.
_Avoid_: empty placement, gap, free placement

**Slot position**:
A slot's column and row in its project's matrix, the column counted first. Positions are unique within a project; adding or moving slot content shifts the positions of the assigned slots it displaces.
_Avoid_: matrix placement, placement, coordinates, index

**Project slot**:
A slot together with the project whose matrix holds it. A slot position is unique only within its project, so a slot named outside its project is named by its project slot (`ProjectSlot`). Several slots of one project, such as the slots a grouping takes, are named together with that project (`ProjectSlots`).
_Avoid_: slot key, slot id, slot address

**Slot move**:
The move of a slot's content from one slot position to another, with the position it moves from and its destination (`SlotMove`). Grouping, ungrouping, and moving a block compute their slot moves before they apply them.
_Avoid_: landing

**Matrix interval**:
The stretch a column or a row of a project's matrix covers along its axis. Every column interval is one slot extent wide, and a row interval is as tall as the tallest slot in it. Intervals are separated by a fixed spacing.
_Avoid_: track, lane, band

**Shared column count**:
The number of columns a project's matrix lays out: the largest number of columns any project in its parent's matrix holds, so sibling projects line up on the same columns. A selection extends and a block moves within them (ADR 0035).
_Avoid_: column span (reserved for slots), target span, slot span

**Selection**:
A rectangle of slots in one project's matrix that contains the keyboard-focused slot. It is two offsets of columns and rows from that slot's position, one towards its top-left slot and one towards its bottom-right slot, and the zero offsets select only the focused slot. The rectangle includes unassigned slots, and the operations that act on a selection act on the assigned slots inside it. Esc or Cmd+Esc, any focus or zoom change, and any configuration change that adds, removes, or moves slots other than by moving the selection, collapses it to the zero offsets.
_Avoid_: anchor, far corner, multi-selection

**Extended selection**:
A selection whose offsets are not both zero, so it reaches beyond the focused slot, even when only unassigned slots lie beyond. Shift+Cmd+arrow extends a selection, and Cmd+A extends it over all assigned slots of its project. Grouping and ungrouping with the keyboard can leave an extended selection over the slots they moved (ADR 0026).
_Avoid_: widened selection, multi-selection

**Selection operation**:
A configuration operation a key applies to the selection: adding a launcher (Cmd+N), removing (Cmd+Shift+W), grouping (Cmd+G), ungrouping (Cmd+Shift+G), or moving (Ctrl+Shift+Cmd+arrow). Grouping, ungrouping, and moving act on the whole selection, while adding and removing act on its keyboard-focused slot only. Moving shifts the selection one slot as a rigid block inside the matrix, and the content in front of it takes the place the block leaves. The desktop system turns it into the configuration command it stands for, because a key cannot know which slots the selection covers (ADR 0024).
_Avoid_: focused operation, key operation

**Slot extent**:
The fixed size every slot's content fits into: one instance extent, a panel at its default size. Every column of a matrix is as wide as it, no row is taller, and content smaller than its slot sits centered in it.
_Avoid_: cell, slot size, default size

**Remembered child**:
The child of a control that last had the keyboard focus, itself or through something inside it. Each control on the focus path remembers only its own child, and a child stays remembered when it moves within its control. Zooming in on a project goes to its remembered child, else to its first child in matrix order. Entering a project follows the remembered children as far as possible, else it goes to the first child in matrix order that is a launcher or holds one, or stays at the project when no launcher exists in its subtree (ADR 0018, ADR 0055).
_Avoid_: project focus slot, recent instance per project, focus history path

**Navigation column**:
The column that arrow keys up and down keep to, so that passing a short row does not change it. It counts only in the matrix it was set in (ADR 0055).
_Avoid_: column affinity, navigation affinity, preferred column

**Intrinsic project scene**:
The placements of a project's contents in its own pixel coordinates, including the presentation of its children but excluding presentation scaling assigned by its parent.
_Avoid_: slot size, presented extent

**Shared project scale**:
The uniform presentation scale a parent assigns to all its direct nested projects, across every column: the largest scale that fits both the widest and the tallest intrinsic project scene into one slot extent. It never enlarges projects.
_Avoid_: per-slot zoom, camera zoom, viewport resize

**Startup launcher**:
The launcher the session boots into. Persisted by target path in the desktop configuration; resolved to a launcher id on load, falling back to the nearest depth-first launcher from the root with a warning when the path no longer resolves.
_Avoid_: startup profile, boot target

**Target path**:
The configuration-level path to a slot's content: slash-separated names resolved segment by segment, picking the nearest match at each level. The invoking instance's project is the implicit base for relative paths; a leading separator starts from the root, which itself has no name.
_Avoid_: address path, address, locator

**Launcher id**:
The stable per-session identity of a launcher. Ids are newly created every session and never persist; names are the persistence identity and may repeat, so a name that several launchers share resolves to the nearest match.
_Avoid_: profile id, launch profile

**Runtime state**:
The non-persisted desktop state reconstructed every session: running instances, focus, navigation column, and window size.
_Avoid_: session state, ephemeral state

**Instance title bar**:
The bar the desktop draws at the top of an instance's panel, above its views and outside the instance's content grid, so the content's size is unaffected. It is one left-aligned string: the primary view's title, a separator, then the launcher's name (marked as an assistant for an assistant instance); the name alone while the title is empty. It exists for every instance with a primary view, has a fixed height at regular presentation scale even in Full Screen Mode, and is part of the instance's extent for layout. It follows the instance's placement visibility and structural animation, and a click on it selects the instance. It is the instance-level counterpart of a project header.
_Avoid_: status panel, status bar, instance header

**Finder**:
The desktop's one search bar. It holds the query and moves between matches across views, while each searchable view matches its own text and draws its own highlights (ADR 0054).
_Avoid_: find bar, search box, application find bar

**Searchable view**:
A view whose application has opted into search, so the finder can send it queries and it reports its matches (ADR 0054).
_Avoid_: search target, searchable instance

**Search scope**:
The searchable views a query reaches: those at or below the keyboard-focused target in the target tree (ADR 0054).
_Avoid_: search range, search area

**Target**:
The name of something on the desktop that commands, selection, or MCP can address: the desktop, a project, a launcher, an instance, or a view. Projects, launchers, and views are shown by controls, while an instance is shown by its panels on its launcher's visor. A target can name something that does not exist yet, while a control id identifies a control that exists (ADR 0046, ADR 0052, ADR 0055).
_Avoid_: node, element

**Target tree**:
The logical hierarchy of all addressable targets, which carries the selection and MCP scope. Focus, navigation, and the key path follow the control tree instead (ADR 0055). Under ADR 0046 and ADR 0052, it is derived on demand from the desktop configuration and running instances rather than stored in a separate hierarchy copy.
_Avoid_: node tree, scene tree

**Control tree**:
The recursive owned tree of controls rooted at the desktop control. Structural changes mutate the control tree directly alongside domain state, and each control creates and changes its own layout items in the arrangement tree, which is independent of the control tree. All its controls share one control domain (ADR 0046, ADR 0052, ADR 0055).
_Avoid_: presenter tree, widget tree

**Arrangement tree**:
The one tree of arrangements and layout items, which holds all spatial structure and which controls change directly. It is independent of the control tree, so a control can place its layout items anywhere (ADR 0046, ADR 0052).
_Avoid_: node tree, layout tree, stage tree

**Control part**:
Something that a layout can place, such as a title bar, a launcher's face, or a badge. Every control is a control part, too. A part that only shows something is kept by its control and is not a target. It becomes a control when it has to react to events or keys (ADR 0055).
_Avoid_: sub-target, component

**Structural change**:
A change that adds, removes, or moves a target or rearranges controls, such as moving a slot between projects or moving a view between panels. It updates domain state, the control tree, and the matching layout items together while the transaction applies its changes. Effects never make structural changes (ADR 0052).
_Avoid_: sync, structural effect

**Zoom level**:
What the camera frames relative to the keyboard-focused target, within its zoom project: `Project`, `Row`, `Slot` or `Focus`. `Focus` frames the target itself — an instance's panel, or for any other target the same rect as its slot. Navigation keeps the zoom level. Zooming out of a nested project's outermost row focuses that project as a slot of its parent; zooming in on a project target goes to its remembered child at `Row`. Clicking a target, starting an instance, and `Cmd+Enter` set `Focus`; `Cmd+Enter` or `Enter` on a project target first enters it down to its focused leaf. A target is fully in when its zoom level is `Focus`. The indicator shows what is framed — `Focus` reads `Instance` on an instance and `Slot` otherwise — with the zoom project's nesting depth, root = 0, e.g. `Row 1`.
_Avoid_: zoom depth, zoom-out steps, focus depth, framing level, innermost

**Zoom project**:
The project whose matrix holds the keyboard-focused target's slot. A project target is a slot of its parent; the root project, which no matrix hosts, is its own zoom project.
_Avoid_: framed project, camera project

**Keyboard-focused target**:
The target that receives keyboard input: an instance, a launcher, or a project focused as a slot. Navigation, zooming across a project boundary, and explicit selection can change it; the camera frames it at the zoom level.
_Avoid_: camera target, hover target

**Hover target**:
The target a click at the pointer would select. For now, descendants remain visible and directly selectable through arbitrary project nesting; clicking a project's header or empty matrix selects that project itself. The target is refreshed when layout or camera changes move content beneath a stationary pointer and is hit-tested again on press. Cursor-motion events are sent only in response to physical cursor movement.
_Avoid_: keyboard-focused target, camera focus

**Hover outline**:
The rectangle identifying the pointer's click destination while the pointer drives the interaction. While the input focus is at a desktop level it marks the keyboard-focused target instead; once the input focus reaches the application it is absent.
_Avoid_: focus rectangle, keyboard-focus indicator

**Pointer event target**:
The target receiving pointer events. It changes on physical pointer movement or a click, not merely because camera or layout changes move content beneath a stationary pointer.
_Avoid_: hover target

**Pointer feedback**:
What shows that the pointer drives the interaction: the visible cursor, and the hover outline around the target under it. Pressing a key other than a modifier turns it off. Moving the cursor turns it on again once the cursor covers the distance of the pointer feedback threshold within its time, and so does pressing or releasing a mouse button.
_Avoid_: hover state

**Input focus**:
The deepest target on the keyboard focus path that consumed the most recent key press, so it never lies beyond the keyboard-focused target. It is absent while the pointer drives. While it is a desktop-level target, the user is still working with the desktop and the hover outline marks the keyboard-focused target; once it is the application, the user is working inside the application and the hover outline is gone.
_Avoid_: key scope, last receiver, focus range

**Keyboard-focused project**:
The project containing the keyboard-focused target. Project-relative paths and commands use it as their base, regardless of zoom level.
_Avoid_: current project, camera project

**Navigate**:
Directional movement of keyboard focus one step from the current target, driven by an arrow key. It depends only on the keyboard-focused target, never on the zoom level. When the project's matrix has no neighbor in that direction, the search escapes to the slot hosting the project in its parent's matrix and retries from there, up to the root; with no neighbor at any level the key does nothing. Landing on a project slot enters the project through its remembered children down to a leaf, so moving back restores the focus; a project without a remembered child is focused as a slot itself. Landing on a launcher slot focuses its center visor instance, else its directional edge instance.
_Avoid_: move, arrow

**Escape**:
Moving the keyboard focus one level out with Esc or Cmd+Esc, as **Navigate** escapes to the slot hosting a project. A launcher or a nested project hands the focus to the project whose matrix holds it; in the root project, the camera frames the whole root. Plain Esc leaves a focused instance to its application, while Cmd+Esc escapes the instance to its launcher. An extended selection collapses first.
_Avoid_: leave, climb, exit

**Navigate to target**:
An explicit keyboard-focus change to a named target (or to nothing, which only removes focus and has no camera effect). It is the deferred outcome of a pointer click or a window focus change, applied as a command rather than mutated inline.
_Avoid_: set focus, click focus

**Focus suggestion**:
A proposal from input processing that keyboard focus should change, instead of applying it directly: a pointer press reported by the event router, or the target a window focus change restores, decided by the keyboard focus beside the router (ADR 0021). It is lowered into a navigate-to-target command, which owns the actual focus change, focus-driven relayout, and the update of the center visor instance.
_Avoid_: pending focus, focus request

**Launcher**:
A configured entry that a slot may host; hosts one or more running instances and presents them as a visor (ADR 0044). A launcher holds a dynamic set of instances that can be added (or removed) at runtime, so its instance count is not fixed by configuration even when it starts from a single command. `Cmd+N` adds a new, empty launcher right of the focused slot, shifting the slots to its right, and focuses it.
_Avoid_: profile, cell

**Primary instance**:
An instance a launcher starts with the launcher's configured parameters — through the launcher's start action, or with `Cmd+T` / `Cmd+Enter` while one of the launcher's instances has keyboard focus. All primary instances of a launcher follow the launcher's Full Screen Mode together; the assistant instance is the other kind. In code it is `InstanceKind::Primary`. The name is provisional and is not related to an instance's primary view, which is the view that gives the instance its title.
_Avoid_: base instance, default instance

**Assistant instance**:
An instance created through the assistant entry point: `Shift+Cmd+T` / `Shift+Cmd+Enter`, or a Shift-click on a launcher, starts one without the launcher's configured parameters. An assistant owns a temporary Full Screen Mode of its own, unaffected by its launcher's; unlike the launcher's, it never persists.
_Avoid_: aux instance, sidecar, secondary instance

**Application**:
The program an instance runs, such as the Markdown viewer, in its own task, drawing into the instance's views. The desktop and the shell both run applications, and only the shell runs one that renders into windows of its own, such as the desktop itself. The desktop reaches it through its instance with view events, which include the keys no desktop level consumed. The desktop also sends it an `ApplyAnimations` message for each display refresh while it animates, calls of its application tools and their cancellations, and the shutdown request that a close request or stopping the instance sends. It answers only the tool calls.
_Avoid_: app

**Client**:
A program built on massive, in a repository of its own. It provides applications and runs the desktop or the shell with them. massive describes a client only by what massive offers it, never by which client it is or what kind.
_Avoid_: embedder, host application, remote client (the out-of-process plan's `client` is the half of `massive-remote` in an application's process)

**Panel**:
One unit of a launcher's visor: a title bar above one or more views of one instance. An instance is shown by its panels. Today every instance has exactly one, with one view (ADR 0046).
_Avoid_: view (the application's content inside a panel), instance (what the panel shows)

**Instance**:
A single running application session, owned by a launcher in the desktop or run alone by the shell. Multiple instances of the same launcher can coexist, are presented by the visor, and appear or disappear dynamically as the user opens or closes them.
_Avoid_: session, tab, process

**Draw target**:
Where an application's instances draw their content: into views, which the desktop shows, or into windows of their own. Only the shell runs an application whose instances draw into their own windows.
_Avoid_: rendering, presentation, presentation mode

**Shell**:
The part of massive that owns the native event loop and runs exactly one instance: the desktop, or an application on its own in a window of its view's size.
_Avoid_: shell application, application context

**Full Screen Mode**:
An instance presentation state that scales the instance's content toward the window instead of its regular panel scale. It exists per launcher — one value shared by all of its primary instances, persisted with the desktop configuration — and per assistant instance, where it is temporary. The `Ctrl+Cmd+F` View-menu action first enters native window fullscreen whenever the window is windowed, regardless of focus. Once the native window is fullscreen, the action toggles Full Screen Mode only when keyboard focus is fully in and resolves to an instance: a primary instance toggles its launcher's mode, an assistant toggles its own. Otherwise that action exits native window fullscreen. `Cmd+Enter` zooms to `Focus` before its usual action; when fully in, it starts an instance only from a launcher. `Cmd+T` starts an instance from a launcher or an existing instance. Starting an instance focuses it at the `Focus` zoom level. Focus, navigation, and resize never change Full Screen Mode. A focused instance presented at its Full Screen scale resolves as pixel-perfect at that scale automatically. Full Screen Mode changes the visor layout, because the visor scales the instance down to its slot and places the instances beside it by the scaled width (ADR 0046).
_Avoid_: fullscreen flag, fullscreen presentation, full screen launcher

**Close request**:
A window-lifecycle signal that asks the application to end. It is delivered to every live instance regardless of keyboard focus because closing the application is not a focus-targeted interaction.
_Avoid_: close click, focused close event

**Graceful shutdown**:
The bounded application lifecycle from a close request through instance termination, final submission processing, renderer teardown, and native-window release.
_Avoid_: window close, process exit

**Shutdown deadline**:
The single monotonic deadline that bounds graceful shutdown. Once it expires, the desktop ends immediately and the shell terminates the process without waiting for unfinished instances or submissions.
_Avoid_: per-instance timeout, forced-shutdown state

**Layout**:
The process that measures arrangements and layout items bottom-up and places them top-down in 3D. Under ADR 0046 and ADR 0052, a layout run does it inside the task, starting from the layout items that changed.
_Avoid_: relayout pass

**Placement**:
A layout item's 3D box and transform relative to its parent, as layout computed them. Its visibility is separate (see placement visibility). A layout run applies placements directly to scene locations (ADR 0046, ADR 0052).
_Avoid_: layout, local layout, slot layout

**Placement visibility**:
A semantic flag on placement that states whether a layout item (such as an instance's panel) should be interactable and visually present in the current layout state. A layout run writes it as the location's visibility alpha (ADR 0046, ADR 0052).
_Avoid_: hidden by alpha, render-only visibility

**Collapsed visor**:
A launcher state where only the center visor instance remains visible while non-center instances transition out.
_Avoid_: minimized stack, folded carousel

**Center visor instance**:
The instance the visor centers on and keeps visible during collapse: the most recently focused instance while no mouse button was pressed, independent of the live keyboard focus.
_Avoid_: active card, selected panel, currently focused instance

**Layout focus**:
The focused instance that layout reflects. Layout reads it instead of the live keyboard focus. It catches up with the live keyboard focus only while no mouse button is pressed, so a click never moves a visor under the pointer. A visor expands while one of its instances holds the layout focus, and the instance that last held the layout focus in it becomes its center visor instance (ADR 0002).
_Avoid_: settled focus, deferred focus

**Non-center visor instance**:
Any visor instance that is not the center instance and is transitioned to invisible in collapsed state.
_Avoid_: background card, side panel

**Structural animation**:
A location's animated move from the presence it is shown at toward its target presence, which the renderer runs in the space of the location's root for every placement change (ADR 0050). A location transition starts it. The location's children move with it without structural animations of their own. A structural animation ends, and the location is shown under its parent again, once it and the structural animations of all its ancestors have settled.
_Avoid_: flight, fly, takeoff, land, ride, ride along, lift, lifted node, location animation, ad-hoc tween, per-feature animation

**Structural location**:
A scene location that layout places, together with its transform. Every layout item has one, and only layout runs write it (ADR 0050, ADR 0052).
_Avoid_: structural animator, managed location

**Presence**:
A location's transform and visibility alpha, which a structural animation moves together. A parent's presence composes with a child's local one by multiplying both (ADR 0049, ADR 0050).
_Avoid_: pose, placement (layout's term)

**Location transition**:
One scene change that writes a location and its transform and says how the renderer shows the new values. Its kind shows them at once, animates from where the location is shown, or makes the location a follower of a leader below it. The renderer reads where the location is shown, writes the values, and starts or ends the structural animation in one step, in the order of the scene changes (ADR 0050). A change without a location transition leaves a running animation running, toward the new values.
_Avoid_: mark, transition flag, transitioned location

**Follower**:
A location that a location transition lets follow the structural animation of its leader. While the leader animates, the renderer derives the follower's presence from the leader's animation and the local transforms between the two, and the follower counts as animating for the locations below it. It fades with the locations above it. Following ends with the leader's animation. It also ends when the leader gets another place in the follower or moves out of it, or when a location transition changes the follower's own alpha, and the follower then animates to its own place. A new group follows the content of one of its slots, so the two cannot drift apart (ADR 0050). A project whose only nested project is ungrouped follows one of the slots that came out of it (ADR 0052).
_Avoid_: rider, tracker, attached location

**Leader**:
The location below a follower whose structural animation the follower moves with (ADR 0050).
_Avoid_: anchor, target, followed location

**Attached move**:
The move of something that has to stay with another item while that item animates, such as a project's header with the first of its slots. It runs relative to that item, from the old place there to the new one, and the size changes in the same movement. The two therefore cannot drift apart, also when the move is interrupted. While the header moves, its project is a follower of the slot (ADR 0052).
_Avoid_: relative move, carried move, FLIP

**Visibility alpha**:
The alpha that placement visibility gives a structural location, 1 when visible and 0 when hidden, as part of its presence. It multiplies with the alphas of its ancestors and, for an instance, with its view alpha.
_Avoid_: opacity hack, visual-only alpha

**Hidden depth baseline**:
The z position used when an instance becomes invisible so hidden visor panels return to baseline depth while fading.
_Avoid_: parked z, offscreen depth

**Visibility-gated hit testing**:
The rule that invisible placements are excluded from hit-testing immediately, independent of a running fade animation.
_Avoid_: alpha-threshold hit test, delayed interaction disable

**Exceptional behavior**:
A desktop behavior that deviates from the plain outcome of what the user asked for or from the obvious default, and that could reasonably have been decided differently. Refusing to remove slot content while instances run below it is one example. An outcome the model makes impossible, such as removing the root project, is an invariant, not an exceptional behavior.
_Avoid_: special case, edge case, quirk

**Desktop policy**:
The one place that holds the desktop's choices that could reasonably have been made differently. In code it is the desktop's `policy` module. Its rules decide every exceptional behavior (ADR 0029). For a command, a rule allows it, refuses it with a reason, or redirects it to another command. For a lifecycle default or a route, a rule chooses the outcome. Its tuning values are the sizes, durations, thresholds, easing curves, and colors that were picked by taste and usability experience.
_Avoid_: policy (alone in prose, it collides with font policy), rules, guards

**MCP root**:
A project on which the user enabled MCP. It covers its whole subtree, and agents reach everything it covers with the access scopes it grants. MCP roots never nest (ADR 0036).
_Avoid_: MCP project (in code), MCP scope, enabled subtree

**Access scope**:
A named permission an MCP root grants, such as `observe` or `act`. Every tool declares exactly one. Every scope is granted explicitly, so an MCP root without any grants nothing. The name follows OAuth 2's access token scope.
_Avoid_: scope (alone), level, tag, grant, capability (MCP uses it for negotiated features)

**MCP activation indicator**:
The colors that show where MCP is active. Every header, launcher and instance title bar an MCP root covers takes its color from `policy::colors::mcp` (ADR 0036).
_Avoid_: MCP marking, MCP highlight, MCP tint, exposure

**MCP access indicator**:
The list of access scopes in an MCP root's header, as in `home · MCP observe organize`. It reads `home · MCP` when the MCP root grants nothing (ADR 0036).
_Avoid_: MCP badge, MCP label

**MCP id**:
A validated name of a tool provider or of a tool, matching `[a-z][a-z0-9_-]*`. A tool's name joins the provider's MCP id and the tool's MCP id with `_`, as in `notes_read_page`. An application without an MCP id offers no tools. The desktop's MCP id is `desktop`.
_Avoid_: application id, short name

**MCP bridge**:
The process an agent runs as its MCP server, an application's `mcp serve` subcommand. It is the only process that speaks MCP. It is a tool client and reaches the desktop through a tool connection.
_Avoid_: MCP server (for the desktop), proxy

**Focus intent**:
Whether a configuration command moves the keyboard focus as its operation decides (`Follow`, issued by the keyboard and the CLI) or leaves the focus and the camera where they are (`Keep`, issued through MCP). A command that removes the focused target moves the focus either way. The selection survives unless the command changes the slots of the project that holds it (ADR 0036).
_Avoid_: focus mode, focus policy

**Tool provider**:
The desktop, or an application with an MCP id, as the owner of MCP tools. It declares its tools as Rust types through the typed tool API and decodes their arguments itself (ADR 0036).
_Avoid_: tool server, MCP server

**Tool protocol**:
The messages a tool client exchanges with the desktop over a tool connection: connecting to a target, tool calls, their results, cancellations, and the desktop's reason for closing. It carries tool calls only, so tools can change without a new version of it. Its messages live in `massive-protocol` (ADR 0036).
_Avoid_: control protocol, MCP protocol, session

**Tool client**:
A process that connects to the desktop to call tools on the MCP root that covers its target. The MCP bridge is the only one today (ADR 0036).
_Avoid_: control client, agent (any process can connect), MCP client

**Tool host**:
The part of the desktop that serves tool connections. It decodes and checks everything that arrives on them, so it is the MCP security boundary (ADR 0036).
_Avoid_: control host, tool server, MCP server

**Host**:
Not a term on its own, because it names different roles. Name the role instead: the shell that runs an instance, the tool host that serves tool connections, or the parent project whose matrix holds a slot. As a verb, a slot hosts its content.
_Avoid_: host (alone), hosting project

**Tool connection**:
The connection between a tool client and the desktop over the desktop socket. It is bound to the MCP root that covers its target for its whole life and speaks the tool protocol (ADR 0036).
_Avoid_: control connection, session (collides with the desktop session), MCP connection

**Tool catalog**:
Every tool the desktop offers agents. It holds the desktop's own tools and the application tools of every application with an MCP id. A tool connection lists the part that its MCP root's access scopes grant (ADR 0036).
_Avoid_: tool registry, tool list (what a tool connection receives)

**Application tool**:
A tool an application declares. A call of it names the instance it acts on by `instance_id`, and that instance answers it (ADR 0036).
_Avoid_: instance tool

**Forwarded call**:
A call of an application tool that the desktop passed on to the named instance, waiting for the instance's answer. It ends when the instance answers, when the instance ends, or when the tool connection that made the call closes (ADR 0036).
_Avoid_: pending call, proxied call

**Instance manager**:
What starts, stops, and talks to the running instances of a desktop. It knows applications and instances, but no launchers or projects (ADR 0055).
_Avoid_: instance host (the shell's), process manager

**Hosted view**:
The control that shows the view of an instance. It forwards every key and event it gets to the application, and shows nothing but keeps its space while the application shows no view (ADR 0052, ADR 0055).
_Avoid_: view presenter, embedded view

**Instance output**:
What an instance sends to the desktop, in the order it sends it. It consists of the instance's submissions and its answers to forwarded calls (ADR 0036).
_Avoid_: instance submission (one kind of output)

**Desktop socket**:
The Unix socket `~/.massive/run/desktop.sock` through which processes connect to the desktop. Its path reaches processes as `MASSIVE_SOCKET`. It exists while the desktop runs, and only the user can reach it (ADR 0036).
_Avoid_: control socket, MCP socket

**Shaping engine**:
The selectable implementation that shapes attributed text into glyph runs for rendering. Either `CosmicText` or `Parley`, both behind one shaping contract producing the same neutral glyph data.
_Avoid_: font system, shaper backend, text layout engine

**Effect**:
Work that a desktop transaction's changes make necessary, such as running layout or refreshing a project's column counts. It names its kind and, for subject-keyed kinds, a subject, and carries no other data, so two equal effects are one piece of work (ADR 0043).
_Avoid_: reaction, derivation, follow-up

**System effect**:
What the desktop asks the application that runs it to do after a transaction, such as persisting the configuration or setting the window's fullscreen state (ADR 0043).
_Avoid_: host effect

**Mark**:
To record that an effect has to run in the current transaction. A marked effect is pending until the transaction handles it (ADR 0043).
_Avoid_: dirty, invalidate, schedule

**Rank**:
The position of an effect's kind in the order in which a transaction handles effects. It follows from the kinds whose results each kind reads (ADR 0043).
_Avoid_: phase

**Rank batch**:
The pending effects of one rank, which a transaction handles together before it looks at the pending effects again (ADR 0043).
_Avoid_: wave, round

## Font identity language

**Loaded face**:
A font face registered because the application explicitly passed its bytes to `FontManager::load_font`. The client-directed way a face enters the identity world.
_Avoid_: registered face

**Resolved face**:
A font face the shaper selected while shaping (typically as a fallback for a codepoint the requested family lacks) that was not loaded beforehand. It is registered on first use through the face authority and published immediately.
_Avoid_: interned face, interning (collides with string interning), lazy intern, adopted face

**Face authority**:
The single issuer of `FaceId`s — the canonical shaping engine behind the `FontManager` mutex. All loaded and resolved faces enter the identity world through it.

**Candidate pool**:
Faces available to the shaper for implicit selection (system fonts when the manager is created with `system()`) that are not in the identity world. A candidate pool face exists only for selection; it joins the published world only once actually resolved.
_Avoid_: system font db, fallback fonts (as a synonym for the pool)

**Published registry**:
The immutable snapshot mapping every known `FaceId` (loaded and resolved faces) to font data and metrics, read lock-free by the renderer and by a shaping context's own resolution.
_Avoid_: font registry (ambiguous with the candidate pool)

**Registry sync**:
The per-shape step where a scratch compares the published registry's face count against its last-seen count and loads faces it has not seen yet. Keeps a context's scratch aligned with the identity world without locking; it runs before every shape, so a loaded face is visible to the next shape rather than the next batch.
_Avoid_: epoch sync, epoch-pull, seed

**Shaping session**:
One shaping batch over a context: the context plus its registry snapshot, opened by
`task_context::shaper` and dropped before the frame's output is submitted.
_Avoid_: session, shaper session, shaper handle

**Bare manager**:
A font manager with no fonts and no fallback candidates, so selection can only reach fonts the application loaded itself.
_Avoid_: empty manager, registry-only collection

**Font policy**:
The pair of a shaping engine and whether system fonts are available for selection. Named by the
client and passed to `shell::run`, which builds its instance's font manager from it and
installs the task's shaping context in the same step. A face is only meaningful within the manager
that issued it, so the manager a task shapes with cannot change after that.
_Avoid_: font settings, font config

**Shaping context**:
A task's shaping owner: it *is* the shaping session, holding the exclusive shaping scratch over the shared font manager's face authority and published registry. Every task context has exactly one; on the ambient path it is lent out by the `task_context::shaper` guard.

**Task context**:
The contexts installed for one Tokio task: its submission change queue, optional arrangement tree, animation coordinator, movement runtime, and shaping context.

**Change queue**:
The changes one task submits together, in the order their writers produced them. Each UI
task owns one submission change queue whose type (`SceneChange` for a task that renders itself,
such as the desktop's, `InstanceChange` for an instance's submission queue) is fixed at install
time, and the frame drains that queue into a submission at animation-cycle end (ADR 0008).
_Avoid_: change stream

**Change collector**:
The accumulation a change queue is stored in: an ordered set of changes of exactly one type,
owned by its task. The change type is fixed when the collector is created, so a collector
never has to check what it receives. Draining takes the accumulated changes out in order.
Every change queue is backed by exactly one collector.
_Avoid_: change buffer, change list

**Submit**:
Create an object handle and add it to the task's change queue: the handle publishes
its create into that queue, and its later updates and its release follow the same path.
Because handles send their changes into the current task's queue, their changes land in the same
FIFO as the task's own changes.
_Avoid_: connect, enter

**Change processor**:
A step that takes the changes of one side, re-processes them, and sends them on to the other side,
on their way from a task to the renderer. It knows only what flows through it. The lifetime
processor is one (ADR 0040). Layout is not, because the arrangement tree it lays out is the one
source of spatial structure (ROADMAP P11).
_Avoid_: stage, filter, pass

**Lifetime processor**:
The step between the shell's hosted instance and its renderer that decides when scene objects end.
It counts the handle and the live objects that refer to each object. It deletes an object at the
end of a scene change batch once the last of them is gone (ADR 0040).
_Avoid_: garbage collector, gc, reference counter

**Reference**:
An object that a scene object's value names by id, such as a location's transform and parent, or a
visual's location. The lifetime processor keeps an object's references alive for as long as the
object lives, and the renderer resolves an object through them (ADR 0040).
_Avoid_: target, dependency

**Scene change batch**:
The scene changes a window renderer takes at once. It holds one or more submissions of the task
the window renders, in their order. The lifetime processor resolves a scene change batch as a whole
into render changes, and the renderer applies them together, so it resolves references only
between scene change batches (ADR 0040).
_Avoid_: batch (alone), render batch, frame batch, change batch

**Render change**:
A change to a scene object as the renderer receives it: a create, an update, or a delete. Only the
lifetime processor produces render changes, so a delete reaches the renderer only once nothing
refers to the object any more (ADR 0040).
_Avoid_: resolved change, renderer change

**Motion**:
How one animated value moves from where it is shown toward its target. It follows an interpolation path, shaped by an easing curve, and blends into a new path when the target changes before the value arrives. A motion depends on no animation cycle, so whoever holds the value can advance it to any time.
_Avoid_: animation (the cycle runtime's term), tween

**Motion profile**:
How long a motion takes and how it eases. Motions that belong together share one, such as those of a layout change and of the controls that resize with it.
_Avoid_: animation style, transition style

**Animation cycle**:
One pass of a task from an event to its frame submission, in which every animated value reads the same animation time. A cycle that starts with a display refresh is a refresh cycle, and any other is an event processing cycle.
_Avoid_: tick, frame

**Refresh cycle**:
An animation cycle that starts with a display refresh. While a task animates, it receives an `ApplyAnimations` message for each refresh of the display and runs this cycle for it. The shell sends the message to the application it runs, such as the desktop, and the desktop forwards it to every instance that animates. Its animation time is the time of that refresh. Only this cycle advances the running movements, and only this cycle ends the task's animating, once its animation time has reached the end of every animation.
_Avoid_: apply-animations cycle, tick, display tick, animation tick

**Event processing cycle**:
An animation cycle that starts with an event other than a display refresh, such as input or a message from another task. While animations run, it keeps the animation time of the cycle before it, so it never advances the running movements. Otherwise its animation time is the time it starts. A display refresh that arrives during the cycle turns it into a refresh cycle.
_Avoid_: implicit cycle

**Animation time**:
The one timestamp that all animated values of a task use during an animation cycle. In a refresh cycle, it is the time of the display refresh that started the cycle. While animations run, an event processing cycle keeps the time of the previous cycle, so only refresh cycles advance it. It never runs backwards.
_Avoid_: now, current time

**Animation coordinator**:
A task's record of its animation time and of when its last running animation ends. At the end of each animation cycle, it decides whether the task is still animating.
_Avoid_: animation controller, animation scheduler

**Movement**:
A control's long-lived value together with the function that applies motion to it. The movement runtime advances it across animation cycles until its motions end. Controls change it only through queued modifications.
_Avoid_: animation, animator, tween

**Movement runtime**:
A task's owner of all its mounted movements. It runs their queued modifications and advances every running movement once per refresh cycle.
_Avoid_: animation loop, scheduler

**Snap scope**:
A span of a task in which the values it sets do not animate. A value set inside it shows its target at once and allocates no animation time, and a motion already running on that value ends, unless that motion already heads for the same target. A movement modification belongs to the scope it was queued in, whenever it runs. Motions that nothing inside the scope sets keep running (ADR 0052).
_Avoid_: snap mode

**Arrangement**:
One use of a layouter on particular children, such as a project's matrix of slots or a launcher's visor of panels. Arrangements nest, and to its parent an arrangement is one layout item with one size. The layout of a control defines its arrangements (ADR 0046, ADR 0052, ADR 0055).
_Avoid_: stage, layout stage, level, container, node

**Layouter**:
The pure computation of an arrangement, such as matrix, visor, or stack. It turns the children's sizes and the arrangement's inputs into the children's placements and the arrangement's own size (ADR 0046, ADR 0052).
_Avoid_: layout manager, arranger

**Arrangement layouter**:
A layouter as one arrangement uses it, together with the input it keeps for each child, such as a slot position (ADR 0052).
_Avoid_: arrangement rule, stage, rule set

**Child layouter**:
The layouter of a control's children, such as a matrix or a visor. It also finds the neighbor of a child for an arrow key, and it keeps nothing itself (ADR 0055).
_Avoid_: container, children arrangement

**Layout input**:
What a child layouter needs to know besides sizes: about the control, such as its column count, and about each child, such as its slot position (ADR 0055).
_Avoid_: layout metadata, layout parameter

**Layout item**:
Something the arrangement tree places, inside an arrangement, anchored, or detached. It states its own size or is an arrangement itself, and it belongs to one control (ADR 0046, ADR 0052).
_Avoid_: node, element

**Detached item**:
A layout item that no arrangement contains and nothing anchors, such as a new one or one whose parent or anchor was dropped. It is not shown (ADR 0052).
_Avoid_: orphan, loose item

**Layout run**:
Layout of what changed in the arrangement tree, done in the transaction that changed it and in that transaction's animation mode (ADR 0052).
_Avoid_: layout pass, layout processor, relayout

**Coordinate space**:
The coordinate system a hierarchy of scene locations starts in: world space, which the camera moves through, or camera space, which stays fixed to the camera. Camera-space content is drawn and hit above world-space content.
_Avoid_: spatial context, context, layer

**Anchor**:
What an anchored layout item follows: a coordinate space, or another layout item's box (ADR 0052).
_Avoid_: leader (a follower's term), attachment point

**Anchoring**:
Where a layout item that no arrangement contains sits relative to its anchor: a point of the item pinned to a point of the anchor, with a transform and a visibility (ADR 0052).
_Avoid_: direct placement, placement mode

**Owner**:
The layout item that a layout item's resizes go to next. By default it is the item's parent or anchor (ADR 0052).
_Avoid_: controller, holder

**Outpost**:
A layout item whose owner is neither its parent nor its anchor, because it is placed away from the control it belongs to, such as a button's tooltip in a camera-space overlay (ADR 0052).
_Avoid_: portal, overlay item, floating item

**Hit target**:
The value a hit on a layout item returns, which names what the item stands for, such as a desktop target. A layout item without one is not hit (ADR 0052).
_Avoid_: hit tag, mark

**Hit layer**:
A layout item's precedence among hits at the same distance from the camera, where the higher layer wins (ADR 0052).
_Avoid_: z-index, z-order, rank (an effect's term)

**Link count**:
The number of parent and anchor links between a layout item and its coordinate space, 0 for an item anchored to the space. A layout run places items with a lower link count first. Among coplanar hits on the same hit layer, the higher link count wins, so an item wins over what it covers (ADR 0052).
_Avoid_: scene depth, depth (which means distance along z), nesting level

**Control**:
A reusable UI unit that is assembled from its parts, its behavior, and its layout, and holds its child controls, such as a desktop, a project, a launcher, an instance, or a hosted view. It answers for itself what happens to keys, events, the focus, and the camera (ADR 0052, ADR 0055).
_Avoid_: widget, node, presenter

**Control id**:
What identifies a control for as long as it lives, wherever it moves: its outermost layout item. The keyboard focus, the pointer focus, and hits refer to controls by it (ADR 0055).
_Avoid_: target (the name of a thing, which may not exist yet)

**Control assembler**:
What combines parts, a behavior, and a layout into a control. It keeps nothing once the control exists (ADR 0055).
_Avoid_: control builder, factory

**Control behavior**:
How a control reacts: to keys and events, to the focus arriving, and to the camera asking what to show. Where its parts and children go is not behavior but its control layout (ADR 0055).
_Avoid_: control kind, controller, handler

**Control layout**:
How the parts and the children of a control are arranged: a description that is handed over when the control is assembled, and that layout runs use without calling the control (ADR 0055).
_Avoid_: template, control specification

**Layout member**:
What a control layout arranges as one: a part, or all children together (ADR 0055).
_Avoid_: piece, section, element

**Inside a control**:
Its child controls, and everything inside those. Its parts are not inside it, and where a control is shown does not matter (ADR 0055).
_Avoid_: below, within

**Control domain**:
The types that all controls of one control tree share: command, key facts, and zoom level. The application defines it (ADR 0055).
_Avoid_: tree types, control types

**Key facts**:
What a control has to know for a key and cannot see from its place in the control tree, such as whether the selection is extended (ADR 0055).
_Avoid_: key context

**Key order**:
Which control on the path to the keyboard-focused target is asked for a key first: the outermost one, for shortcuts that win over an application, or the focused one, for keys that an application may keep. The first control that consumes the key ends the key delivery (ADR 0055).
_Avoid_: key priority, capture, bubbling

**Focus reason**:
Why the keyboard focus arrives at a control or goes on to a child: an arrow key, Zoom In, Enter, or taking the place of a target that had the focus. The control picks the child by it (ADR 0055).
_Avoid_: arrival, focus intention

**Id space**:
The dense ids of one kind of thing, such as one scene object kind. A released id is reused first, so the ids stay small enough to index plain vectors (ADR 0040).

**Entrance**:
How a layout item appears when a layout run places it and the run before did not, or when no run has placed it yet: at once, or out of a given box, such as the place of another layout item. An item that is placed invisibly and turns visible later moves on from its place instead (ADR 0050, ADR 0052, ADR 0055).
_Avoid_: entry, entry animation, entrance style, arrival mode, spawn transform

**Target box**:
A layout item's 3D box in its coordinate space, from the values its scene location and those above it were last placed at. A running structural animation still moves the item toward it. Camera framing, hit testing, and IME coordinate mapping read it (ADR 0050, ADR 0052).
_Avoid_: settled transform, cached placement

**Mounting**:
Connecting a movement to its task's movement runtime, which only enqueues its actions and neither animates nor reads the animation clock.

**Exclusive animation-cycle lease**:
The live `FrameCycle` value that owns one animation cycle and prevents another cycle from using the same mutable animation contexts concurrently. A `Frame` holds it until its submission.

**Shaping scratch**:
Per-task font and layout state owned by a shaping context, distinct from the shared font registry. It outlives a batch, so its fallback-resolution caches survive across frames.
