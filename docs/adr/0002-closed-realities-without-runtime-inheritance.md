# Keep Realities strictly closed without runtime inheritance

Each Reality contains the complete, explicit set of Skills, Rules, and Subagents active when that Reality is selected, plus explicit references to external **Sources**, with no runtime `extends` chain or multi-Reality layer stacking. Reuse across Realities happens at creation or import time by cloning an existing Reality (`--from`) or importing a portable **Reality Manifest** with `rlt create --from-file=<path>` or `rlt create .` (see [ADR-0006](0006-portable-reality-manifest.md)). Manifest import and desired-state reconciliation (`--replace`) still produce a closed Reality whose contents are explicit in the manifest, never runtime inheritance. Shared external Sources reconcile their tracked latest snapshot across every Reality that explicitly references them (see [ADR-0010](0010-shared-source-lifecycle-and-latest-propagation.md)); that is an explicit Source reference, not a runtime inheritance chain or implicit layer stacking.

## Considered Options

- **Runtime inheritance (`extends: base`)**: Avoids repeating universal skills across Realities, but introduces action-at-a-distance—installing or updating a skill in `base` silently alters the prompt token footprint and behavior of every downstream Reality.
- **Dynamic layer/mixin stacking (`shift base + frontend + work`)**: Flexible, but destroys the single-active-Reality mental model (`conda` / `venv`) and creates silent precedence conflicts when two active layers define the same skill or rule name.
- **Closed self-contained Realities with central store deduplication (chosen)**: Guarantees that `rlt packages` shows 100% of what enters the agent's discovery scope, while central package and Source snapshot caching prevents disk duplication across Realities.

## Consequences

- A Reality lists its manual, editable, and external Skills, Rules, and Subagents explicitly; no `extends` field or implicit base Reality exists.
- External Source references are shared state, not inheritance: the Source identity is declared inside each Reality's Manifest and refreshed to the shared latest revision for every Reality that references it.
