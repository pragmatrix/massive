# Ideas from CSS Spatial Layout for massive

**Source:** W3C Working Draft
[CSS Spatial Layout Module Level 1](https://www.w3.org/TR/css-spatial-1/), 18 December 2026, read on
2026-12-20. It is an early draft, so names and details may still change.

The draft adds a z axis to CSS layout. A box can rise off the page toward the viewer
(`spatial: page`), or open a portal into a separate 3D world behind the page (`spatial: portal`).
Boxes are positioned in depth with `inset-front` and `inset-back`. Anchor positioning gains a third
axis, and the user agent limits how far content may come forward.

massive already lays out in 3D (rank 3), anchors layout items, and hit tests with rays (ADR 0052).
The draft solves several of the same problems for the web, and three of its answers fit open
follow-ups of ADR 0052. This note lists what massive could take from it, with a recommendation for
each item and the consumer that would justify it.

## Overview

| # | Idea | Draft feature | Recommendation |
|---|------|---------------|----------------|
| 1 | Anchor to an item in another space through its projected box | Anchoring across contexts (§3.6) | Use as the model for ADR 0052's follow-up |
| 2 | Let an anchored item keep its own orientation and scale | `position-context` (§3.5.6) | Decide together with 1 |
| 3 | Size an anchored item from its anchor | `position-area` spans, `anchor-size()` (§3.5.1, §3.5.3) | Use as the model for ADR 0052's follow-up |
| 4 | Offset an item in depth without changing the layout | Relative spatial positioning, `inset-front` and `inset-back` (§3.1, §3.3) | Consider with its first consumer |
| 5 | Fit a content volume into a box | `portal-stage: auto` with `portal-transform: auto` (§2.3) | Check against projects in Phase 4 |
| 6 | Limit how far content may come toward the camera | `front-limit` and the allowed volume (§2.4, §3.1.1) | Later |
| 7 | Keep paint order and hit order the same for coplanar items | Ordering at the same z (§3.3) | Already the rule; add a test |
| 8 | Present a 3D world behind a view's surface | `spatial: portal` and its back context (§2.1, §2.2) | Later, when a client shows 3D content |
| 9 | Declare how the user may move a container's content | `portal-action` (§2.3.3) | Skip for now |
| 10 | Align each child of a stack, also in depth | `z-align-self`, `place-self` with z (§3.5.4) | Only with a consumer |
| — | Environment maps, linear color compositing, the viewer's own perspective, object origins | §6, §2.5, §4, §3.4 | Skip |

## 1. Anchoring to an item in another space

**Draft.** An element in front of the page may anchor to an element in the back world of a portal.
The anchor box is the back element's bounding box, projected into the front context. The front
element keeps its own orientation and size, so a caption stays readable next to a rotated 3D model.

**massive today.** An anchored item's location is a child of its anchor's location, so an anchor
must be in the same space. ADR 0052's follow-ups name the gap: a tooltip in camera space for a
button in world space would need the camera on every refresh cycle, and the camera must not become a
layout input.

**Take.** Layout stays free of the camera if the anchor's projected box is resolved where the camera
is known, the way the renderer resolves a follower from its leader on every frame. Layout would then
place the item relative to a box that the renderer projects. That keeps layout unchanged when the
camera moves, and the anchored item keeps its pixel size while the world zooms.

**Consumer.** The tooltip or menu of a button in world space, which ADR 0052 names.

## 2. What an anchored item inherits from its anchor

**Draft.** `position-context: anchor` moves, rotates, and scales a positioned box with its anchor.
The initial value `container` takes only the anchor's position: the box stays aligned with its own
containing block and keeps its own scale.

**massive today.** An anchored item always inherits its anchor's rotation and scale, which is the
draft's `anchor` mode. An item that must keep its size or stay upright has to live in another space
and runs into gap 1.

**Take.** A per-anchoring choice between inheriting the whole transform and inheriting the
position only. With position only, an item anchored to a panel in a visor's arc could face the
camera, and a label anchored to a world item would not shrink while the camera zooms out. It belongs
to the same decision as 1, because both choose what the anchored item takes from its anchor.

## 3. Sizing an anchored item from its anchor

**Draft.** `position-area` divides the space around the anchor into a grid of 3 × 3 × 3 cells: before,
across, and after the anchor along each axis. A span keyword, such as `span-front` or `span-all`,
makes the area cover several cells, so the item stretches to the anchor's extent along that axis.
`anchor-size()` reads one extent of the anchor directly.

**massive today.** `Anchoring::anchor_point` and `item_point` already express the 27 points of that
grid as fractions. An anchored item always measures itself. The selection outline over a matrix gets
its size from `LayoutItem::measured()` in its control. ADR 0052's follow-ups name "an item sized by
its anchor, such as a menu as wide as its button" as not covered yet.

**Take.** A per-axis stretch in `Anchoring`, so the layout run gives the item the anchor's extent
along the axes it spans. The run already knows the anchor's box when it places the item, so the
extent costs no extra measuring.

**Consumer.** The selection outline, which then no longer reads `measured()` and cannot lag a run
behind, and the menu of ADR 0052's follow-up.

## 4. Offsetting an item in depth

**Draft.** Relative spatial positioning moves a box along z with `inset-front` and `inset-back`
without changing the layout of its siblings, as `position: relative` does in 2D. The draft's example
lifts a card's thumbnail by 1 cm on hover while the card stays flat.

**massive today.** The layout run owns a contained item's location and its transform, so a control
cannot move that location itself. Only an anchored item has a transform of its own
(`Anchoring::transform`). A control can offset its visuals in depth inside its own location, but
then the offset is invisible to layout and to hit testing.

**Take.** An offset transform on `LayoutItem` that the run composes after the rule's placement and
that measuring ignores. Hit testing sees it, because it is part of the settled transform. Its
glossary term would be **offset**. "Lift" stays a name for what the user sees, because the glossary
avoids it as a name for structural animations.

**Consumers.** A hover lift of a slot or a panel, a drag lift, and a focused panel raised in a visor.
None needs it yet.

## 5. Fitting a content volume into a box

**Draft.** `portal-stage: auto` sizes a portal's stage to its content. `portal-transform: auto`
computes the transform that fits that volume into the portal's box, with the stage's front on the
portal plane. A transform before `auto` takes part in the fit, such as a rotation, and one after it
applies to the fitted result.

**massive today.** The shared project scale is the largest uniform scale that fits every nested
project's intrinsic project scene into one slot extent, and it never enlarges. It is computed for
all siblings together.

**Take.** A reusable fit rule, an arrangement layouter that scales its content to its box. It would
take a "never enlarge" option and a transform that takes part in the fit. The shared project scale
is shared across siblings, so a fit rule per child does not replace it as is. Phase 4, which moves
projects into arrangements, is the moment to check whether one rule can express both.

## 6. A limit toward the camera

**Draft.** The user agent sets a front limit, a plane that content may not pass, and clamps
everything that would. Clamped boxes keep their order as if they were an infinitesimal distance
apart. The draft gives two reasons: the viewer's comfort, and security, because page content in
front of the limit could cover system dialogs.

**massive today.** Apart from the renderer's near plane, nothing limits how far world content
comes toward the camera during a zoom, a depth offset, or a structural animation.

**Take.** If world content ever overlaps the camera-space chrome, such as the MCP access indicator,
a depth limit per space would keep it behind. The draft's clamping rule, which keeps the order among
clamped items, is the part worth copying. Today a client cannot move content in depth, so
`docs/security.md` needs no entry yet.

## 7. One order for painting and hit testing

**Draft.** Boxes at the same z are ordered by `z-index`, then by document order, and the same order
decides painting and hit testing. The draft warns that a depth cue that disagrees with the paint
order is uncomfortable to look at.

**massive today.** ADR 0052 breaks coplanar hit ties by hit layer, then link count, then paint
order, with a later sibling winning.

**Take.** That rule matches the draft. A Phase 4 test that a coplanar pair is painted and hit in the
same order would keep the two from drifting apart.

## 8. A 3D world behind a view

**Draft.** `spatial: portal` cuts the page away behind a box. The user sees a separate world through
it, with its own coordinate system, and its content renders only behind the portal plane. A portal
nested in a portal opens no new world. It gets a new coordinate system in the same back world.

**Take.** If a client shows 3D content in a view, this is a model for it: the content stays behind
the panel's plane and is clipped to the volume behind it. A nested view shares the world of its
outer view. Nested instances (ADR 0046, Step 5) are the closest planned feature. This concept
would take the name **portal**, which the glossary keeps free by avoiding it for outposts.

## 9. Declared manipulation

**Draft.** `portal-action: orbit | resize | pan` declares how the user may move a portal's content,
and the user agent chooses the gestures and keys.

**Take.** A container could declare which camera moves it allows, and the desktop would map input to
them in one place. Nothing in massive needs it before 3D content in views.

## 10. Alignment per child

**Draft.** `z-align-self` and `z-align-items` align a box along z, as `align-self` does along the
block axis, and `place-self` takes the z value after a slash.

**massive today.** `Stack` places every child at the leading edge of the cross axes and stretches it
where it is expandable.

**Take.** An alignment per child would be `Stack`'s first real `ChildInput`. Nothing needs it yet.

## Not relevant to massive

- **Environment maps (§6)** light reflective 3D models. massive draws flat surfaces.
- **Linear color compositing (§2.5)** applies to content composited in 3D by a browser.
- **The viewer's own perspective (§4)** replaces CSS `perspective`. massive has one camera.
- **Object origins (§3.4)**, such as a model whose origin is not its center. Placements in massive
  pivot at their box's center, and nothing has another origin.
