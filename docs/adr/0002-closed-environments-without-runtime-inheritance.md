# Keep environments strictly closed without runtime inheritance

Each environment contains the complete, explicit set of skills and rules active when that environment is selected, with no runtime `extends` chain or multi-environment layer stacking. Reuse across environments happens at creation or import time by cloning an existing environment (`--from`) or installing from an exported manifest file (`--file`).

## Considered Options

- **Runtime inheritance (`extends: base`)**: Avoids repeating universal skills across environments, but introduces action-at-a-distance—installing or updating a skill in `base` silently alters the prompt token footprint and behavior of every downstream environment.
- **Dynamic layer/mixin stacking (`use base + frontend + work`)**: Flexible, but destroys the single-active-environment mental model (`conda` / `venv`) and creates silent precedence conflicts when two active layers define the same skill or rule name.
- **Closed self-contained environments with central store deduplication (chosen)**: Guarantees that `ctx packages` shows 100% of what enters the agent's discovery scope, while central package caching prevents disk duplication across environments.
