# Keep Realities strictly closed without runtime inheritance

Each Reality contains the complete, explicit set of skills and rules active when that Reality is selected, with no runtime `extends` chain or multi-Reality layer stacking. Reuse across Realities happens at creation or import time by cloning an existing Reality (`--from`) or importing a portable **Reality Manifest** with `rlt create --from-file=<path>` or `rlt create .` (see [ADR-0006](0006-portable-reality-manifest.md)). Manifest import and desired-state reconciliation (`--replace`) still produce a closed Reality whose contents are explicit in the manifest, never runtime inheritance.

## Considered Options

- **Runtime inheritance (`extends: base`)**: Avoids repeating universal skills across Realities, but introduces action-at-a-distance—installing or updating a skill in `base` silently alters the prompt token footprint and behavior of every downstream Reality.
- **Dynamic layer/mixin stacking (`shift base + frontend + work`)**: Flexible, but destroys the single-active-Reality mental model (`conda` / `venv`) and creates silent precedence conflicts when two active layers define the same skill or rule name.
- **Closed self-contained Realities with central store deduplication (chosen)**: Guarantees that `rlt packages` shows 100% of what enters the agent's discovery scope, while central package caching prevents disk duplication across Realities.
