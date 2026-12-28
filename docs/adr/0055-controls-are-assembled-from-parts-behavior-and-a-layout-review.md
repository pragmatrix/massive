# Review of ADR 0055 (Controls are assembled from parts, a behavior, and a layout)

Reviewed on 2026-12-28: the working tree of
[0055-controls-are-assembled-from-parts-behavior-and-a-layout.md](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md)
and [GLOSSARY.md](../../GLOSSARY.md) on top of `69322aff`, read against `massive-controls`,
`massive-desktop`, [ROADMAP.md](../../ROADMAP.md), and the amended ADRs. Written without reading
the other untracked review file in this directory.

## 1. Verdict

- **1.1** Blocking issues found: eight high-severity conflicts between the proposed API/mechanisms
  and the existing `massive-controls` / `massive-desktop` code prevent implementing ADR 0055 as
  written without breaking compilation or existing behavior.
- **1.2** Most likely wrong: Finding **2.4** (`EntryAnimation::FromItem` reading the originator
  mid-run) assumes `FromItem` is evaluated lazily inside `LayoutRun::enter` as
  [L276](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L276) ("when it places the
  new item") suggests; if the layout run snapshots all `FromItem` targets before placing any item,
  2.4 shrinks from a regression to an unspecified requirement — naming the pre-pass in the ADR
  settles it.

## 2. Findings

### 2.1 [High] `ControlLayout::only(part)` cannot implement `ControlPart::layout_item(&self)` with only a `&mut` accessor

- **Problem:** `ControlLayoutPiece::part` takes only `fn(&mut C) -> &mut dyn ControlPart`
  ([L667](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L667)), while
  `ControlPart::layout_item(&self) -> &LayoutItem` takes `&self`
  ([L292](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L292)). A leaf control
  such as `HostedView` ([L789](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L789))
  uses `ControlLayout::only(part)` with no outer `Arrangement` (consistent with
  [L840](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L840), which counts only
  one extra layout item per instance — `InstanceControl.children`). Because `LayoutItem` is an
  owned RAII handle with `Drop` ([tree.rs:129-143](../../controls/src/arrangement_tree/tree.rs#L129-L143)),
  `Control` cannot synthesize `&LayoutItem` from a cached `LayoutItemRef` and cannot call
  `fn(&mut C) -> &mut dyn ControlPart` from `&self`.
- **Impact:** `impl ControlPart for Control<C, D>` will not compile for `only(part)` unless
  `only(part)` wraps every leaf control in a redundant extra `Arrangement` (contradicting
  [L840](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L840) and adding layout
  items/allocations to `HostedView` and future leaf controls).
- **Evidence:** [L290-L296](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L290-L296),
  [L639-L640](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L639-L640),
  [L667](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L667),
  [L789](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L789),
  [L840](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L840);
  [tree.rs:129-143](../../controls/src/arrangement_tree/tree.rs#L129-L143).
- **Suggested fix:** Pass both `fn(&C) -> &dyn ControlPart` and `fn(&mut C) -> &mut dyn ControlPart`
  (or a small accessor pair) to `ControlLayoutPiece::part`, or return `LayoutItemRef` from
  `ControlPart::layout_item(&self)`.

### 2.2 [High] `ControlBehavior::camera` and `Control::camera_for` omit `window_size`, which three desktop controls require

- **Problem:** `ControlBehavior::camera`
  ([L355-L360](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L355-L360)) and
  `Control::camera_for`
  ([L547-L552](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L547-L552)) take
  `D::ZoomLevel` (`ZoomLevel`, [L733](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L733))
  and no viewport size. `DesktopInherited`
  ([L738-L741](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L738-L741)) does not
  carry `window_size`, and no task-local holds it.
- **Impact:** `LauncherParts::camera`
  ([zoom_geometry.rs:175](../../desktop/src/desktop_system/navigation/zoom_geometry.rs#L175):
  `fit_distance_for_points`), `ProjectParts::camera`
  ([zoom_geometry.rs:221-228](../../desktop/src/desktop_system/navigation/zoom_geometry.rs#L221-L228):
  `fit_letterbox_distance`), and `DesktopParts::camera` cannot compute `PixelCamera` framing
  distances. Putting `window_size` into `DesktopInherited` would force a full-tree walk on every
  window resize, contradicting [AGENTS.md](../../AGENTS.md) (Incremental work) and ADR 0053.
- **Evidence:** [L355-L361](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L355-L361),
  [L547-L552](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L547-L552),
  [L733](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L733),
  [L738-L741](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L738-L741);
  [zoom_geometry.rs:175](../../desktop/src/desktop_system/navigation/zoom_geometry.rs#L175),
  [zoom_geometry.rs:221-228](../../desktop/src/desktop_system/navigation/zoom_geometry.rs#L221-L228);
  [command_dispatch.rs:425-439](../../desktop/src/desktop_system/command_dispatch.rs#L425-L439).
- **Suggested fix:** Pass viewport size (or a domain `CameraContext` / `SizePx`) through
  `Control::camera_for` into `ControlBehavior::camera`.

### 2.3 [High] `ControlChildren` and `AnyControl` lack operations required by desktop controls, navigation, selection, and hit testing

- **Problem:** `ControlChildren`
  ([L458-L504](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L458-L504)) exposes
  only append-only `insert`/`insert_any`, target lookup, `take`, `last_focused`, and write-only
  input setters, and `AnyControl`
  ([L439-L455](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L439-L455)) exposes
  neither `layout_item()` nor `ControlPart`. Existing desktop paths require:
  1. **Positional insertion (`insert_at`):** `LauncherControl::insert_instance` inserts at
     `position = index + 1` right of the originator or at `0` when `originator` is `None`
     ([launcher_control.rs:94-110](../../desktop/src/controls/launcher_control.rs#L94-L110),
     [command_dispatch.rs:99-105](../../desktop/src/desktop_system/command_dispatch.rs#L99-L105)).
     Append-only `insert` breaks visor order and horizontal instance navigation.
  2. **Reading `ControlLayoutInputs` and child measurements (`with_inputs` / `read_layout`):**
     `ProjectControl::matrix_area_box`
     ([project_control.rs:226-231](../../desktop/src/controls/project_control.rs#L226-L231), used by
     `selection_outline` in [presentation.rs:175](../../desktop/src/desktop_system/presentation.rs#L175))
     reads the private children arrangement's `target_box()`, `measured()`, `ControlLayoutInputs`,
     and `&[MeasuredLayout<3>]`; `LauncherParts::child_taking_focus` reads `VisorInput.center`;
     `ProjectParts::child_taking_focus` / `child_to_open` must order slots by `SlotInput.position`
     (matrix order, [focus_targets.rs:51-89](../../desktop/src/desktop_system/navigation/focus_targets.rs#L51-L89),
     [GLOSSARY.md:80](../../GLOSSARY.md#L80)) rather than child-list insertion order;
     `ProjectParts::camera` (`Row`) reads `SlotInput.position.row` of `focused_child`.
  3. **Child count, indexing, iteration, and draining (`len`, `is_empty`, `iter`, `get_at`, `drain`):**
     needed by `LauncherParts::camera` (`len <= 1` and visor arc bounds,
     [zoom_geometry.rs:134-187](../../desktop/src/desktop_system/navigation/zoom_geometry.rs#L134-L187)),
     `ProjectParts::camera` (`project_rect` / `matrix_row_rect`,
     [zoom_geometry.rs:191-254](../../desktop/src/desktop_system/navigation/zoom_geometry.rs#L191-L254)),
     `LauncherParts::handle_event` (`is_empty()`), `Ungroup`
     ([command_dispatch.rs:640-655](../../desktop/src/desktop_system/command_dispatch.rs#L640-L655)),
     and `DesktopTopology::assert_matches_controls`
     ([topology.rs:196-248](../../desktop/src/desktop_system/topology.rs#L196-L248)).
  4. **Single-level neighbor lookup without escaping:** `slot_removal_focus`
     ([configuration_planning.rs:503-521](../../desktop/src/desktop_system/configuration_planning.rs#L503-L521))
     calls `MatrixNavigation::navigate_within_matrix` (must *not* escape to parent matrices) and
     resolves with `Replacing` (not `Moving(direction)`). Deleting `matrix_navigation.rs`
     ([L814](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L814)) leaves no
     replacement, because `Control::focus_after_arrow` both escapes upward and resolves with
     `Moving(direction)`.
  5. **`AnyControl::layout_item(&self) -> &LayoutItem`:** needed by `HitTester::hit_test_plane`
     ([hit_tester.rs:45](../../desktop/src/hit_tester.rs#L45)), `hover_outline`
     ([presentation.rs:161](../../desktop/src/desktop_system/presentation.rs#L161)), and
     `ProjectParts`/`LauncherParts` cameras. Note also that `ProjectParts::camera` cannot call
     `target_box()` inside an `Arrangement::with_rule` closure because `TREE` is already borrowed
     via `RefCell` ([tree.rs:97-105](../../controls/src/arrangement_tree/tree.rs#L97-L105)).
- **Impact:** `LauncherParts`, `ProjectParts`, `DesktopParts`, `slot_removal_focus`,
  `selection_outline`, `HitTester`, `Ungroup`, and `assert_matches_controls` cannot be implemented
  against the specified API.
- **Suggested fix:** Add `insert_at`, `len`/`is_empty`, child indexing/iteration/draining,
  `with_inputs`/`read_layout`, `layout_item()` (or `impl ControlPart`) on `AnyControl`, and a
  single-level `neighbor_of` method on `ControlChildren`.

### 2.4 [High] `EntryAnimation::FromItem` reads the originator's box mid-layout-run, breaking the primary `Cmd+T` entry animation

- **Problem:** Today `LauncherControl::entry_from`
  ([launcher_control.rs:176-191](../../desktop/src/controls/launcher_control.rs#L176-L191)) computes
  the starting transform *before* the layout run, using `originator`'s pre-run `target_box()`. Under
  [L275-L281](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L275-L281), the layout
  run computes `FromItem` "when it places the new item". In the primary `Cmd+T` flow
  ([command_dispatch.rs:99-105](../../desktop/src/desktop_system/command_dispatch.rs#L99-L105)),
  instance `A` is at visor index `0` and new instance `B` is inserted at index `1` with
  `FromItem(A)` and becomes the visor's new center. `LayoutRun::place_children`
  ([layout_run.rs:300-316](../../controls/src/arrangement_tree/tree/layout_run.rs#L300-L316)) places
  children in index order: index `0` (`A`) runs `move_placed` first and overwrites
  `records[A].location` with `A`'s moved, rotated destination on the left of the arc; index `1` (`B`)
  then runs `enter` ([layout_run.rs:367-395](../../controls/src/arrangement_tree/tree/layout_run.rs#L367-L395))
  and reads `records.target_box(A)`, getting `A`'s *destination* instead of where `A` was shown.
- **Impact:** `B` pops into empty space at `A`'s left-arc destination and slides right while `A`
  slides left through `B`, instead of emerging from where `A` was (also violating
  [continuity.rs](../../desktop/src/desktop_system/system_tests/continuity.rs)). The behavior is
  also order-dependent: an originator placed *after* the entering item yields its pre-run box, and
  an originator whose visor collapses earlier in `place_order` during the same transaction appears
  hidden and cancels the animation. Mismatched `LocationSpace` and zero-extent entering sizes
  (`old / new` divide-by-zero) are also unspecified.
- **Evidence:** [L275-L281](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L275-L281),
  [L691-L699](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L691-L699);
  [layout_run.rs:300-316](../../controls/src/arrangement_tree/tree/layout_run.rs#L300-L316),
  [layout_run.rs:367-395](../../controls/src/arrangement_tree/tree/layout_run.rs#L367-L395);
  [launcher_control.rs:176-191](../../desktop/src/controls/launcher_control.rs#L176-L191);
  [command_dispatch.rs:99-105](../../desktop/src/desktop_system/command_dispatch.rs#L99-L105).
- **Suggested fix:** Snapshot the pre-run `target_box` of all `FromItem` targets before
  `place_from_roots` mutates any item's location, require matching `LocationSpace`, and fall back to
  appearing at once when either axis of the entering size is zero.

### 2.5 [High] `ProjectParts::take_over_header` cannot re-attach a replaced part because `Control`'s outer arrangement is private

- **Problem:** `ProjectControl::take_over_header`
  ([project_control.rs:212-224](../../desktop/src/controls/project_control.rs#L212-L224)) replaces
  `self.header` with a new `TitleBar` (consuming the old one into `fade_out_toward`, which drops its
  `Leaf`), then re-inserts the new `header` at index `0` of `self.item` (`Arrangement<VStack>`). ADR
  0055 acknowledges in Consequences
  ([L898-L900](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L898-L900)) that a
  replaced part must be put back in its place in the layout, yet `Control`'s outer arrangement is
  private ([L434](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L434)),
  `ControlPart::layout_item_mut` only returns `&mut LayoutItem`, and `Control` exposes no method to
  re-attach a part.
- **Impact:** `ProjectParts::take_over_header` cannot be implemented, breaking
  [configuration.rs:297](../../desktop/src/desktop_system/system_tests/configuration.rs#L297)
  (`the_header_of_the_outer_project_takes_the_place_of_the_ungrouped_one`).
- **Evidence:** [L431-L436](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L431-L436),
  [L898-L900](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L898-L900);
  [project_control.rs:212-224](../../desktop/src/controls/project_control.rs#L212-L224);
  [configuration.rs:297-436](../../desktop/src/desktop_system/system_tests/configuration.rs#L297-L436).
- **Suggested fix:** Add a method on `Control` (e.g., `reattach_part` / `replace_part`) that
  re-inserts a replaced part at its piece index (retaining its `ChildInput` or `Anchoring`), or
  change `TitleBar::fade_out_toward` so the live `TitleBar` keeps its `Leaf`.

### 2.6 [High] Key delivery specification breaks `Cmd+Enter`, contradicts `policy/when.rs` (`KeyFocus`), and leaves `handle_key_before_child` on the focused control ambiguous

- **Problem:** Three mismatches against existing key handling:
  1. **`Cmd+Enter`:** Today `DesktopControl` handles `Cmd+Enter` only `if context.is_focused`
     ([desktop_control.rs:249](../../desktop/src/controls/desktop_control.rs#L249)), `ProjectControl`
     handles `Enter | Cmd+Enter` when focused
     ([project_control.rs:265](../../desktop/src/controls/project_control.rs#L265)), `LauncherControl`
     zooms first then starts an instance
     ([launcher_control.rs:245-251](../../desktop/src/controls/launcher_control.rs#L245-L251)), and
     `InstanceControl` zooms first then passes to the view
     ([instance_control.rs:176-183](../../desktop/src/controls/instance_control.rs#L176-L183)). The
     table at [L186-L189](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L186-L189)
     puts "all its shortcuts except plain Esc" on `Desktop` on the way in (intercepting `Cmd+Enter`
     before `Project`/`Launcher`/`Instance` unless restricted to `is_focused`) and omits `Cmd+Enter`
     from `Project` on the way out (so with `is_focused` on `Desktop`, `Cmd+Enter` on a focused
     `Project` stops working, violating [GLOSSARY.md:153](../../GLOSSARY.md#L153)).
  2. **`policy/when.rs`:**
     [L193-L194](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L193-L194) claims
     "The rules in `policy/when.rs` that say so stay, and the controls that call them no longer have
     to be told that an instance has the focus", while
     [L813](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L813) deletes `KeyFocus`.
     `when::pressing_escape(with_command: bool, focus: KeyFocus)`
     ([when.rs:150](../../desktop/src/policy/when.rs#L150), tested at
     [when.rs:299-319](../../desktop/src/policy/when.rs#L299-L319)) takes `KeyFocus` specifically to
     decide that plain `Esc` passes to an instance's application while `Cmd+Esc` escapes it. Moving
     that exceptional behavior out of `policy/when.rs` into `DesktopParts`'s way-in/way-out split
     plus `InstanceParts`'s key drop contradicts both [L193](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L193)
     and [AGENTS.md](../../AGENTS.md) / ADR 0029.
  3. **`handle_key_before_child` on the focused control:**
     [L331](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L331) ("Handles a key
     before the focused control inside this one sees it") suggests it is skipped on the focused
     control itself. Yet for a view-less `Instance` (whose `Cmd+T`/`Cmd+W`/`Cmd+Enter` are on the
     way in while `handle_key` drops every key) and for a focused `Desktop`,
     `handle_key_before_child` *must* run on the focused control itself before `handle_key`.
- **Impact:** `Cmd+Enter` breaks on projects/launchers/instances, `policy/when.rs` and its unit test
  fail to compile when `KeyFocus` is deleted, and skipping `handle_key_before_child` on the focused
  control breaks `Cmd+T`/`Cmd+W`/`Cmd+Enter` on a view-less instance and all shortcuts on a focused
  desktop.
- **Suggested fix:** Fix the table (`Desktop`: `Cmd+Enter` only while focused; `Project`: `Enter`
  and `Cmd+Enter` while focused; `Launcher`: `Enter`, `Cmd+Enter`, `Cmd+T`, and `Cmd+Shift+W` while
  focused); either keep `when::pressing_escape` as the decision point or explicitly amend ADR 0029
  and specify its updated signature/test; and specify that `handle_key_before_child` runs on every
  control on the path including the focused control itself.

### 2.7 [High] Opening and walking `DesktopTarget::Desktop` are broken or unspecified

- **Problem:**
  1. In [zoom_navigation.rs:58-70](../../desktop/src/desktop_system/navigation/zoom_navigation.rs#L58-L70),
     when `DesktopTarget::Desktop` is focused, `Zoom::In` enters `ProjectId::ROOT` directly to its
     remembered/first slot at `Row`, and `Zoom::Enter` enters `ProjectId::ROOT` down to its leaf.
     The focus table ([L223-L229](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L223-L229))
     has no `Desktop` row. Even if `DesktopParts::child_to_open` returned its child `Root`,
     [L219](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L219) asks the child of
     `ZoomingIn` with `Replacing`, for which `Project` returns `None`
     ([L225](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L225)) — stopping on
     `Project(ProjectId::ROOT)` (which sits in no slot and shows the same root frame) instead of
     opening `Root`'s slot at `Row`.
  2. `target_taking_focus` and `target_to_open` exist only on `AnyControl<D>`
     ([L448-L455](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L448-L455)), not
     on `Control<C, D>`, so `DesktopSystem` cannot call them on its outermost `DesktopControl`.
  3. Because a control does not know its own target
     ([L169-L171](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L169-L171)),
     passing `Some(DesktopTarget::Desktop)` to `desktop.offer_key` or `desktop.camera_for` searches
     `desktop.children` (only `Project(ROOT)`), climbs `parent(Desktop) == None`, and treats
     `Desktop` as absent. Callers must distinguish `keyboard_focus.focused() == None` (no focus at
     all: drop keys, no camera, [focus_input.rs:64](../../desktop/src/desktop_system/focus_input.rs#L64),
     [desired_camera.rs:12](../../desktop/src/desktop_system/desired_camera.rs#L12)) from
     `Some(DesktopTarget::Desktop)` (map to `None` before calling walks).
- **Impact:** `Zoom::In` and `Zoom::Enter` fail or require an extra no-op step when `Desktop` has
  focus, and naive forwarding of `keyboard_focus.focused()` to `offer_key`/`camera_for` drops all
  keys and returns no camera whenever `Desktop` has focus.
- **Suggested fix:** Add `target_taking_focus` and `target_to_open` to `Control<C, D>`, specify
  `Desktop`'s behavior for `ZoomingIn`/`Entering` (or document that `DesktopSystem` maps `Desktop`
  to `Project(ROOT)` for zoom/open), and specify both the `DesktopTarget::Desktop -> None` mapping
  and what `offer_key` returns when `focused` is `Some(missing)`.

### 2.8 [High] `remember_focus` loses the remembered child when a focused slot is reparented without changing focus

- **Problem:** Today [event_forwarding.rs:48-51](../../desktop/src/desktop_system/event_forwarding.rs#L48-L51)
  records a project's focus slot on `ViewEvent::Focused(false)` when focus *leaves*. Under ADR 0055,
  `remember_focus` is called only "whenever the focus changes"
  ([L233-L234](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L233-L234),
  [L556](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L556)). When `Group` wraps
  a focused launcher `a` into a new project `G`
  ([command_dispatch.rs:589-619](../../desktop/src/desktop_system/command_dispatch.rs#L589-L619),
  [grouping.rs:34-61](../../desktop/src/desktop_system/grouping.rs#L34-L61)), focus stays on `a` (or
  its instance): `Root.take(a)` clears `Root`'s remembered child, `G.insert(a)` leaves `G`'s
  remembered child as `None`, and `Root.insert(G)` leaves `Root`'s remembered child as `None`
  because no focus change occurred. The same happens on cross-project `MoveSlot`
  ([command_dispatch.rs:562-575](../../desktop/src/desktop_system/command_dispatch.rs#L562-L575))
  and `Ungroup` with `FocusIntent::Keep`
  ([command_dispatch.rs:621-658](../../desktop/src/desktop_system/command_dispatch.rs#L621-L658)).
- **Impact:** After grouping or moving the focused slot across projects, navigating away from `G`
  and back lands on `Project(G)` as a slot instead of re-entering `a` (regressing current behavior).
- **Suggested fix:** Specify that `DesktopSystem` also calls `remember_focus` for the current
  `keyboard_focus` after structural reparenting (`Group`, `Ungroup`, cross-project `MoveSlot`), or
  remembers the outgoing path before focus leaves as well.

### 2.9 [Medium] `ControlLayout::anchored` cannot anchor a part to the control itself, and `DesktopParts::viewport` is a raw `Leaf`

- **Problem:** [L124-L126](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L124-L126)
  states `ControlLayout` supports "parts `anchored` to the control", but `ControlLayout::anchored`
  ([L654-L660](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L654-L660)) takes
  `anchor: impl Into<Anchor>`. `Anchor`
  ([layout_item.rs:163-168](../../controls/src/arrangement_tree/layout_item.rs#L163-L168)) has only
  `Space(LocationSpace)` and `LayoutItem(LayoutItemRef)`. Because `ControlLayout` is built *before*
  `assemble_control` creates the control's outer `LayoutItem`, no caller can pass the control itself
  as `anchor` (and anchoring `badge` to `viewport` in `DesktopControl` forces extracting
  `viewport.to_ref()` before moving `DesktopParts` into `assemble_control`). Furthermore,
  `DesktopControl`'s `viewport` is a raw `Leaf`
  ([desktop_control.rs:23](../../desktop/src/controls/desktop_control.rs#L23),
  [desktop_control.rs:237](../../desktop/src/controls/desktop_control.rs#L237)) that does not
  implement `ControlPart`, and `current_layout::lay_out` panics in `check_taken`
  ([layout_run.rs:146-156](../../controls/src/arrangement_tree/tree/layout_run.rs#L146-L156)) if a
  resized `Leaf` is not taken.
- **Suggested fix:** Introduce a layout anchor enum for `ControlLayout::anchored` (e.g.,
  `ControlAnchor::Control | Space(LocationSpace) | LayoutItem(LayoutItemRef)`), and wrap `viewport`
  in a `ControlPart` (or document how `DesktopParts` takes `viewport`'s resizes).

### 2.10 [Medium] `inherit_values` short-circuit and missing `reinherit` / initial-value contract breaks toggling MCP on an existing project

- **Problem:** When `ConfigureMcp` enables or disables MCP on an existing project `P`
  ([mcp_indicator.rs:20-66](../../desktop/src/desktop_system/mcp_indicator.rs#L20-L66)), the values
  `P` receives from its parent (`Inactive`) do not change — only `P`'s own `is_mcp_root` state
  changes. Calling `desktop.inherit_values(...)` stops at `Desktop` (unchanged); calling
  `p.inherit_values(parent_values)` forces `DesktopSystem` to re-derive `parent_values` externally,
  fails if `Control::inherit_values` short-circuits on unchanged *incoming* values (ADR 0055 does
  not specify incoming vs outgoing comparison,
  [L271-L273](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L271-L273)), and
  `AnyControl` lacks `inherit_values`
  ([L441-L455](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L441-L455)).
  Separately, `ControlDomain::InheritedValues` does not require `Default` and `assemble_control`
  takes no initial values, so a newly assembled control has `Option::None` until `inherit_values`
  runs; and [L434](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L434) places the
  stored inherited values on `Control` even though `ControlChildren::insert(&mut self, ...)`
  ([L470](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L470)) must hand them to
  inserted children.
- **Suggested fix:** Specify that `Control` stores the last received values and `ControlChildren`
  stores the last outgoing values, short-circuit child recursion on outgoing values, and add
  `Control::reinherit(&mut self)` (and `AnyControl::inherit_values`) so a control whose own override
  changed re-runs `C::inherit_values` with its stored received values.

### 2.11 [Medium] State-space leaks across `FocusReason`, `offer_key`'s return type, childless controls, `NavigationColumn`, and `ControlChildren`

- **Problem:** Walking the state space of the new types reveals five illegal or unspecified
  combinations (violating house standards: "A return type holds only the outcomes its function can
  produce", "A shared enum with variants some caller can never receive is a finding", "Type before
  assert"):
  1. **`FocusReason` ([L404-L411](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L404-L411)):**
     As the blank cells at [L223-L229](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L223-L229)
     confirm, `child_taking_focus` never receives `ZoomingIn`
     ([L219](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L219)) and
     `child_to_open` never receives `Moving(_)` or `Replacing`. Every behavior impl is forced into
     unreachable match arms.
  2. **`offer_key` return type ([L532](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L532)):**
     `(Option<D::Target>, KeyOutcome<D::Command>)` admits the impossible state
     `(Some(target), KeyOutcome::Pass)`.
  3. **Childless controls using `()` ([L790-L791](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L790-L791)):**
     Giving `HostedView` `ChildLayoutInput = ()` lets callers compile
     `view.children.insert(target, (), child)` against a control whose layout never included
     `ControlLayoutPiece::children(...)`, with unspecified runtime behavior (silent detachment or
     panic).
  4. **`NavigationColumn<T>` ([L417-L421](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L417-L421)):**
     `container: T` is non-optional, yet "A control does not know its own target"
     ([L169](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L169)). Starting
     `focus_after_arrow` directly on a standalone `ProjectControl`
     ([L157-L159](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L157-L159),
     [L870](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L870)) cannot construct
     `NavigationColumn { container: ???, column }` when `self`'s own layouter finds the neighbor
     (unless `parent(child_target)` is required to return `Some(self_target)`, contradicting
     [L169](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L169)).
  5. **`ControlChildren` ([L470-L496](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L470-L496)):**
     Does not specify rejecting duplicate targets on `insert`/`set_target` or clearing/updating
     `last_focused` when `set_target(child, None)` clears the remembered child's target.
- **Suggested fix:** Split `FocusReason` into `FocusArrival { Moving(Direction), Entering, Replacing }`
  and `OpenReason { ZoomingIn, Entering }`; return an enum
  `KeyDelivery<T, C> { Passed, Consumed { by: Option<T>, command: C }, Forwarded { to: Option<T>, event: ViewEvent } }`
  from `offer_key`; give childless controls a `NoChildren` layouter with `ChildLayoutInput = Infallible`;
  make `NavigationColumn::container` `Option<T>` (or specify the `parent(child)` contract); and
  assert unique targets and sync `last_focused` in `set_target`.

### 2.12 [Medium] `SlotInput` duplicates target ids, and `DesktopParts`/`InstanceParts` lack a named `ChildLayouter` (plus unstated destinations for `HeldKeys` and `zoom_geometry` helpers)

- **Problem:**
  1. `SlotInput` ([L783-L786](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L783-L786))
     stores `content: SlotContent` (carrying `ProjectId` / `LaunchProfileId`), duplicating the
     target already stored by `ControlChildren`. `Matrix` only distinguishes nested projects from
     launchers to compute `slot_scale`
     ([matrix.rs:94-102](../../desktop/src/controls/project_control/matrix.rs#L94-L102),
     [matrix.rs:198-203](../../desktop/src/controls/project_control/matrix.rs#L198-L203)), so
     storing full ids in both places creates two sources of truth that can drift.
  2. [L789-L793](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L789-L793) says
     `DesktopParts`, `InstanceParts`, and `HostedView` use `()` for inputs, but `VStack` is an
     `ArrangementRule`, not a `ChildLayouter`. ADR 0055 never names the `ChildLayouter` type(s) in
     `massive-controls` that single-child / stacked / childless controls use.
  3. Deleting `event_forwarding.rs`
     ([L50](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L50),
     [L204-L208](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L204-L208)) and
     `zoom_geometry.rs`
     ([L816](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L816),
     [L862](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L862)) leaves unstated
     where `ViewState::pair_key_events` / `HeldKeys`
     ([event_forwarding.rs:90-105](../../desktop/src/desktop_system/event_forwarding.rs#L90-L105),
     [view_state.rs:36-74](../../desktop/src/view_state.rs#L36-L74)) moves (presumably `HostedView`
     / `ApplicationView`), where `camera_for_selection`, `joined_camera`, and `ZoomNavigation`'s
     topology queries
     ([zoom_geometry.rs:38-109](../../desktop/src/desktop_system/navigation/zoom_geometry.rs#L38-L109))
     move, and that `InstanceParts` must store `kind: InstanceKind` so `inherit_values` can pick its
     title bar color ([mcp_indicator.rs:64](../../desktop/src/desktop_system/mcp_indicator.rs#L64),
     [instance_control.rs:117](../../desktop/src/controls/instance_control.rs#L117)).
- **Suggested fix:** Narrow `SlotInput.content` to a `SlotKind { Project, Launcher }` enum; name the
  `ChildLayouter` types in `massive-controls`; and list the destinations of `HeldKeys` and
  `zoom_geometry`'s remaining helpers in "What moves where".

### 2.13 [Low] `LayoutItem::owned_by` signature change breaks sibling consistency with `anchor_outpost` and existing tests

- **Problem:** `LayoutItem::owned_by` already exists taking `owner: &LayoutItem`
  ([layout_item.rs:55](../../controls/src/arrangement_tree/layout_item.rs#L55)), matching sibling
  `anchor_outpost(..., owner: &LayoutItem)`
  ([layout_item.rs:32-39](../../controls/src/arrangement_tree/layout_item.rs#L32-L39)).
  [L711](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L711) changes `owned_by` to
  take `LayoutItemRef` without noting the breaking change to existing tests
  ([arrangement_tree/tests.rs:1265](../../controls/src/arrangement_tree/tests.rs#L1265),
  [L1332-L1334](../../controls/src/arrangement_tree/tests.rs#L1332-L1334),
  [L1346](../../controls/src/arrangement_tree/tests.rs#L1346)) or updating `anchor_outpost`.
- **Suggested fix:** Update `anchor_outpost` to `LayoutItemRef` as well (noting both breaking
  changes), or keep `&LayoutItem` if `assemble_control` owns the outer `LayoutItem`.

### 2.14 [Low] `Control` both exposes `pub content: C` and `Deref`s to `C`

- **Problem:** [L429-L436](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L429-L436)
  states `Control` both has `pub content: C` and "dereferences to its parts". When `C` itself is a
  `ControlPart` (e.g., `HostedView` or a future `Control<TitleBar, _>`), exposing `Deref`/`DerefMut`
  gives callers two paths to fields and risks silent method shadowing if `C` carries an inherent
  method (such as `TitleBar::layout_item_mut` at [title_bar.rs:82](../../controls/src/title_bar.rs#L82)
  or `HostedView::layout_item_mut` at
  [hosted_view.rs:58](../../desktop/src/controls/instance_control/hosted_view.rs#L58)) that resolves
  via `Deref` whenever `ControlPart` is not in scope — returning the inner part's item instead of
  `Control`'s outer item.
- **Suggested fix:** Drop `Deref`/`DerefMut` on `Control` (callers use `.content`), and remove
  inherent `layout_item_mut` methods in favor of `ControlPart::layout_item_mut`.

### 2.15 [Low] Glossary `_Avoid_` violations and a self-contradiction in `GLOSSARY.md`

- **Problem:**
  1. `NavigationColumn::container`
     ([L419](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L419)) uses `container`,
     which is in `_Avoid_` for **Slot**, **Arrangement**, and **Child layouter**
     ([GLOSSARY.md:603](../../GLOSSARY.md#L603)).
  2. [L199](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L199) uses `key handler`
     (`handler` is in `_Avoid_` for **Control behavior**, [GLOSSARY.md:641](../../GLOSSARY.md#L641)).
  3. [L193](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L193) uses `rules` and
     [L236](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L236) uses bare `policy`
     (`_Avoid_` for **Desktop policy**, [GLOSSARY.md:451](../../GLOSSARY.md#L451)).
  4. Commit `69322aff` added `_Avoid_: part (alone)` under **Control part**
     ([GLOSSARY.md:145](../../GLOSSARY.md#L145)), contradicting both
     [GLOSSARY.md:144](../../GLOSSARY.md#L144) right above it and ADR 0055 itself
     ([L1](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L1),
     [L66](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L66),
     [L96-L106](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L96-L106),
     [L667](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L667)).
- **Suggested fix:** Rename `NavigationColumn::container` to `target` or `parent`; replace
  `key handler` with `control behavior`, and `rules`/`policy` with `desktop policy`; and remove
  `part (alone)` from `_Avoid_` in [GLOSSARY.md:145](../../GLOSSARY.md#L145) (or adopt "control
  part" consistently).

## 3. Comment Audit

- **3.1** [L331](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L331) Misleading
  contract: "`Handles a key before the focused control inside this one sees it.`" implies the method
  is skipped when `self` itself is focused, contradicting the key table for `Desktop` and view-less
  `Instance` (see 2.6).
  - Suggested text: `/// Handles a key on the way in, before any focused descendant sees it and before [Self::handle_key].`
- **3.2** [L371](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L371) Missing `None`
  meaning on `ControlBehavior::child_to_open`.
  - Suggested text: `/// Returns the child that Zoom In or Enter opens while this control has the focus, or None when it cannot be opened.`
- **3.3** [L493](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L493) Missing `None`
  meaning on `ControlChildren::last_focused`.
  - Suggested text: `/// Returns the child that last had the focus, itself or through something inside it, or None if none has or that child was removed.`
- **3.4** [L495](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L495) First sentence
  does not stand alone as its own paragraph (`ControlChildren::set_target`).
  - Suggested fix: split `A child without a target cannot be hit or focused.` onto a second
    paragraph.
- **3.5** [L525](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L525) Missing `None`
  meaning on `Control::offer_key`'s returned `Option<D::Target>` (`None` covers both `self` and
  `Pass`; also resolved if 2.11 switches to an enum).
- **3.6** [L638](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L638) Function doc
  (`ControlLayout::only`) opens with a noun phrase instead of a verb.
  - Suggested text: `/// Lays out a control that consists of one piece.`
- **3.7** [L641](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L641) Function doc
  (`ControlLayout::stacked`) opens with a noun phrase instead of a verb.
  - Suggested text: `/// Stacks pieces from top to bottom with stack.`
- **3.8** [L647](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L647) Function doc
  (`ControlLayout::arranged`) opens with a noun phrase instead of a verb.
  - Suggested text: `/// Arranges pieces with rule, pairing each piece with its child input.`
- **3.9** [L666](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L666) Function doc
  (`ControlLayoutPiece::part`) opens with a sentence about a parameter instead of a verb.
  - Suggested text: `/// Creates a piece that places the part returned by part.`
- **3.10** [L669](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L669) Missing doc
  comment on new public method `ControlLayoutPiece::children`.
  - Suggested text: `/// Creates the piece that arranges the control's child controls with layouter.`
- **3.11** [L704](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L704) First sentence
  of `LayoutItem::set_entry_animation` does not stand alone as its own paragraph (unlike the
  existing `LayoutItem::set_entry` at
  [layout_item.rs:61-63](../../controls/src/arrangement_tree/layout_item.rs#L61-L63)).
  - Suggested fix: split `Call it before the layout run that shows the item.` into a second
    paragraph.
- **3.12** [L745](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L745) First sentence
  of `DesktopKeyFacts::fully_zoomed_in` puts two sentences in one paragraph.
  - Suggested fix: split `Cmd+Enter acts only then.` into a second paragraph.

## 4. Test Audit

- **4.1** [L876](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L876) Unrequested /
  non-earning test: "`A library control works in two domains with different commands.`" tests a
  generic trait bound (`where D::Command: From<...>`) that rustc already enforces, rather than a
  runtime decision that can silently go wrong. Recommend deleting from the runtime test list (or
  keeping only as a compile check if a generic test control is already reused).
- **4.2** [L880-L881](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L880-L881) False
  expectation on existing tests: "`The existing system tests of keys, focus, navigation, and zoom
  pass unchanged, except for the two changed behaviors under Consequences.`" Several existing tests
  construct types ADR 0055 deletes or reshapes and cannot compile unchanged:
  [focus.rs:12-65](../../desktop/src/desktop_system/system_tests/focus.rs#L12-L65) (`KeyContext`,
  `KeyFocus`, `KeyHandler`, `KeyOutcome::Consumed(Commands)`),
  [when.rs:299-319](../../desktop/src/policy/when.rs#L299-L319) (`KeyFocus`), and
  [tools.rs:809-835](../../desktop/src/desktop_system/system_tests/tools.rs#L809-L835) /
  [fullscreen.rs](../../desktop/src/desktop_system/system_tests/fullscreen.rs) /
  [camera.rs](../../desktop/src/desktop_system/system_tests/camera.rs)
  (`StartInstance { launcher, parameters, .. }`). State explicitly which test harnesses adapt to the
  new signatures while keeping their behavioral assertions unchanged.
- **4.3** [L882-L883](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L882-L883)
  Duplicate of existing tests: "`A key typed before an instance shows its view reaches neither the
  project nor the desktop's plain Esc.`" Both halves are already covered by
  [navigation.rs:94-126](../../desktop/src/desktop_system/system_tests/navigation.rs#L94-L126) (plain
  `Esc` on a view-less `Instance`) and
  [selection.rs:514-548](../../desktop/src/desktop_system/system_tests/selection.rs#L514-L548)
  (`Cmd+A` on a view-less `Instance`). Reference those existing tests instead of adding a duplicate.
- **4.4** [L868-L875](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L868-L875),
  [L884-L886](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L884-L886) Kept tests —
  counter-intuitive semantics each pins down:
  - [L868](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L868): two-phase
    inward/outward key delivery and short-circuiting at the first consumer.
  - [L869](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L869): stale target
    returns no control even while its parent is still live.
  - [L870](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L870): inner-control
    walks stay scoped to the subtree and do not match siblings or ancestors.
  - [L871](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L871): eager inheritance
    on `insert` and change-detection short-circuiting.
  - [L872](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L872): identity-based
    `last_focused` survives reordering and clears on removal.
  - [L873](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L873): `ControlChildren`
    stays in sync with the private layout inputs across `insert`/`take`/`insert_any`.
  - [L874-L875](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L874-L875):
    `EntryAnimation::FromItem` fits both larger and smaller targets and falls back when the target
    is gone.
  - [L884-L885](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L884-L885): new
    per-matrix navigation column rule across nested projects.
  - [L886](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L886): MCP activation
    indicator applied on a newly inserted project's first frame via `inherit_values`.
- **4.5 Missing tests required by changed or counter-intuitive semantics:**
  - **Remembered child follows a moved slot and survives reparenting (`massive-desktop`):**
    [L902-L903](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L902-L903) calls this
    one of the two changed desktop behaviors, yet no `massive-desktop` test pins that
    moving/swapping a slot keeps it remembered or that grouping / cross-project moving the focused
    slot records it on the new parent (see 2.8).
  - **`EntryAnimation::FromItem` when the originator moves in the same layout run (`massive-controls`):**
    pins the pre-run vs post-run box ordering for `Cmd+T` (plus hidden originator and mismatched
    `LocationSpace`, see 2.4).
  - **Enabling and disabling MCP on an existing project (`massive-desktop`):**
    [L886](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L886) covers only a newly
    inserted project; toggling MCP on an existing project exercises the `inherit_values`
    short-circuit edge case where parent values stay `Inactive` (see 2.10).

## 5. Outside scope

- **5.1** Uncommitted file
  [0055-controls-are-assembled-from-parts-behavior-and-a-layout-review-astra-high.md](0055-controls-are-assembled-from-parts-behavior-and-a-layout-review-astra-high.md)
  was left unread and unreviewed.
- **5.2** The throwaway performance model numbers
  ([L828-L845](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L828-L845)) cannot
  be verified until the `massive-controls` benchmark in Step 1
  ([L857-L859](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L857-L859)) is
  written and run.
