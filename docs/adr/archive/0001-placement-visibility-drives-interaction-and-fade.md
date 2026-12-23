# Placement visibility drives interaction and fade behavior

**Solves:** An instance that layout hides can no longer be clicked from the moment it is hidden and
still fades out, so what the user can click always matches what layout intends.

We represent instance visibility as placement semantics, not as a renderer-only opacity effect. Invisible placements are removed from hit testing immediately and animate out using structural animation (including visibility alpha and hidden-depth transition to z=0), which keeps interaction, layout intent, and visual transitions consistent.

## Status: accepted, implemented
