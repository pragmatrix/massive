# Combined review of ADR 0055

Combined on 2026-12-28 from three reviews of
[ADR 0055](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md):

- **S**: the review of the session that wrote the ADR. Its log was overwritten, so its findings are
  taken from the session's notes.
- **A**: [review-astra-high](0055-controls-are-assembled-from-parts-behavior-and-a-layout-review-astra-high.md)
- **F**: [review](0055-controls-are-assembled-from-parts-behavior-and-a-layout-review.md)

Every finding was checked against the code at `69322aff` and the working copy of the ADR. `L` numbers
are lines of the ADR. The column "From" names the original findings.

## High

| # | Problem | Effect | From |
| --- | --- | --- | --- |
| 1 | `camera` and `camera_for` do not get the window size (L355, L547). | A project, a row, and an expanded visor cannot be fitted into the window. | S2.1 A2.4 F2.2 |
| 2 | Children cannot be reached by index, counted, or iterated (L468). | A view without a target cannot be resized or shown. Launcher and project cameras cannot visit their children. | S2.2 A2.3 F2.3 |
| 3 | `insert` only appends (L470). | An instance started from the first of two stands last instead of between them. | S2.2 A2.2 F2.3 |
| 4 | Layout inputs, measured sizes, and the box of the children cannot be read (L133, L458). | A launcher cannot find its center instance, a project its first slot, and a selection its outline. | S2.2 A2.5 F2.3 |
| 5 | A part that replaces another one cannot be put into the layout (L434, L898). | The outer project cannot take over the header of an ungrouped one. | S2.2 A2.6 F2.5 |
| 6 | An `AnyControl` cannot be turned back into the owned control (L441). | Ungrouping cannot fade the header out and hand on the slots. | S2.2 A2.6 |
| 7 | A neighbor within one matrix cannot be asked for (L538). | Removing a slot cannot pick the slot beside it. | S2.2 F2.3 |
| 8 | `AnyControl` does not give access to its layout item (L441). | Hit testing and the hover outline cannot reach a control by its target. | F2.3 |
| 9 | A layout reaches a part only through `&mut`, but `layout_item` takes `&self` (L292, L667). | A control of `only` one part cannot be a `ControlPart` without an additional arrangement. | F2.1 |
| 10 | Nothing requires boxed controls, commands, or inherited values to be `Send`, or controls to be `Debug` (L306, L439). | The desktop's future is no longer `Send` (E0277). | S2.6 A2.1 |
| 11 | A focused instance that shows its view passes keys on (L189, L195). A click on its title bar focuses it. | Plain Esc escapes it, and Cmd+A selects all slots. Today both do nothing. | S2.3 |
| 12 | `remember_focus` runs only when the focus changes (L233, L556). | After grouping the focused slot or moving it to another project, its new project remembers nothing. | S2.4 A2.7 F2.8 |
| 13 | `FromItem` reads the other item's box while the run places items (L277). | A new instance starts where the other one goes, not where it is. | S2.5 A2.9 F2.4 |
| 14 | The desktop is missing from the focus table (L223), the outermost control cannot be asked which target to open (L448), and "nothing has the focus" can be mistaken for "the outermost control has it" (L169). | Zoom In on the desktop stops at the root project. Keys could reach the desktop while nothing has the focus. | S2.8 F2.7 |

## Medium

| # | Problem | Effect | From |
| --- | --- | --- | --- |
| 15 | The rules in `when.rs` are to stay, but `pressing_escape` takes the removed `KeyFocus` (L192, L813). The key table does not say who takes Cmd+Enter (L186). | The rule "an application keeps Esc" has no place. Read literally, the desktop takes every Cmd+Enter. | S2.10 F2.6 |
| 16 | A launcher that is asked with `Replacing` names its center instance (L227, L236). | When the last instance stops, the focus goes back to that instance. | S2.11 |
| 17 | The visor's center is not cleared when its instance is removed (L133). | `Visor::center_index` panics. | S2.12 |
| 18 | A control whose own state changed cannot hand on its inherited values again (L270). | Enabling MCP on an existing project does not change what is inside it. | S2.13 F2.10 |
| 19 | Nobody is named who pairs key presses with releases (L190, L205). | Applications see stray releases or keys that stay down. | S2.14 A2.8 F2.12 |
| 20 | Matrix, visor, hosted view, and hit tester stay in the desktop, and `sync_layout_focus` is not mentioned (L72, L809). | Another application has to write them again. | S2.7 |
| 21 | Children are found by a search (L145), which conflicts with "Incremental work" in `AGENTS.md`. The recursion searches twice on a match (L572), so "one search" (L844) is wrong. | Resizing all views is quadratic in the instances of a launcher. | S2.9 A3.2 |
| 22 | A part cannot be anchored to its own control (L125, L654), and the desktop's `viewport` is not a control part. | The text promises something the API cannot do. The desktop cannot be assembled. | F2.9 |
| 23 | The types allow states that cannot occur: reasons a function never gets (L404), a target together with `Pass` (L532), children in a control without a place for them (L790), a navigation column without a target (L419), and two children with one target (L470). | Unreachable match arms and silent mistakes. | F2.11 |
| 24 | `SlotInput` stores the id of its child a second time (L783). Child layouters of simple controls have no name (L789). Some functions of `zoom_geometry.rs` have no new place (L816). | Two sources of truth. The implementer has to decide. | F2.12 |

## Low

| # | Problem | From |
| --- | --- | --- |
| 25 | `owned_by` takes a `LayoutItemRef` (L711), while `anchor_outpost` keeps `&LayoutItem`. | F2.13 |
| 26 | `Control` offers its parts as `content` and through `Deref` (L429). An inherent method such as `TitleBar::layout_item_mut` can hide that of the control. | F2.14 |
| 27 | Avoided words: `container` (L419), key handler (L199), rules and policy (L193, L236). The glossary forbids "part" alone, which the ADR uses in its title. | S3.1 F2.15 |
| 28 | "Two behaviors change" is incomplete (L902). A removed child is forgotten, while today the slot that takes its position is opened. | S2.15 |
| 29 | A key to a view takes 44, 112, or 66 ns, depending on the section (L145, L836, L921). | S2.17 |
| 30 | `Direction` needs `serde`, which `massive-input` does not depend on (L822). | S2.18 |
| 31 | The example of a project drops the spacing and padding of its header (L799). | S2.19 |

## Comments

| # | Problem | From |
| --- | --- | --- |
| 32 | The `Solves:` sentence states the solution (L3). | A3.1 |
| 33 | The doc of `handle_key_before_child` excludes the focused control (L331). Docs do not say what `None` means (L371, L493, L525), do not open with a verb (L638, L641, L647, L666), are missing (L669), or do not let the first sentence stand alone (L495, L704, L745). "No message reports it" is explained twice (L137, L898). | S2.16 S3.2 F3.1–F3.12 |

## Tests

| # | Problem | From |
| --- | --- | --- |
| 34 | Existing tests cannot all pass unchanged (L880), such as `focus.rs`, which builds a `KeyContext`. The 17 unit tests of the deleted modules have no new place. | S4.1 S4.2 A4.1 F4.2 |
| 35 | Two tests are not needed: a library control in two domains (L876), which the compiler checks, and a key typed before a view is shown (L882), which existing tests cover. | S4.3 F4.1 F4.3 |
| 36 | Tests are missing for 3, 11, 12, 13, 14, and 18. | S4.4 A4.2 F4.5 |

## Not taken over

- **A2.9, its fix**: waiting until both new places are known. Today a new instance starts at the box
  from before the run.
- **F2.6, its severity**: Cmd+Enter does not break by design. The key table leaves out that the
  desktop takes it only while it has the focus. It is part of 15.
