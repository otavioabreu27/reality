# Reality

Manages isolated, switchable collections of user-installed agent capabilities and instructions so each project or workflow only exposes relevant context to an AI coding agent's context window.

## Language

**Reality**:
A named, self-contained collection of **Skills** and optional **Rules** that is isolated from all other **Realities** (analogous to a Python virtualenv).
_Avoid_: Environment, context window, janela de contexto, profile, layer, mixin

**Reality Manifest**:
A portable, declarative file describing a **Reality**'s **Skills**, **Rules**, and their sources, used to create or reconcile that **Reality** in another **Workspace** or machine.
_Avoid_: Environment file, profile file, lockfile

**Current Reality**:
The single **Reality** targeted by default for Skill and Rule operations in a **Workspace** or the **Global Scope**, unset until a **Reality Shift** binds that scope.
_Avoid_: Default environment, active profile, selected context

**Global Scope**:
The explicit machine-wide scope that projects one bound **Reality**'s **Skills** and **Rules** into shared **Agent Target** directories for every **Workspace** on the machine.
_Avoid_: Global default, machine profile, global Reality

**Reality Shift**:
The act of binding a **Workspace** or the **Global Scope** to a **Reality** and projecting that **Reality**'s **Skills** and **Rules** into it.
_Avoid_: Switch, use, activate

**Skill**:
A user-installable capability package that teaches an **Agent Target** a specific workflow, domain procedure, or tool usage pattern, distinct from capabilities built into the agent runtime itself.
_Avoid_: Plugin, extension, built-in skill

**Rule**:
A persistent, user-authored instruction document bound to a **Reality** that governs **Agent Target** behavior whenever that **Reality** is active.
_Avoid_: System prompt, skill, command

**Workspace**:
A project directory bound to at most one active **Reality** at a time, isolated from other project directories open concurrently on the same machine.
_Avoid_: Session, window, shell

**Agent Target**:
An AI coding agent runtime (such as Claude Code or an `.agents`-compatible agent) to which an active **Reality** exposes its **Skills** and **Rules**.
_Avoid_: Client, IDE, model provider

**Skill Store**:
The local catalog of cached **Skill** revisions fetched from upstream repositories or imported locally, from which **Realities** install packages without re-downloading.
_Avoid_: Registry, marketplace, global skills

**Skill Provider**:
An external service or protocol from which a **Reality** acquires **Skill** packages on explicit request, recording pinned provenance so installed content can be audited and reproduced. SkillMD is the first Skill Provider.
_Avoid_: Registry, marketplace, Skill Store, vendor-specific names as generic term

**Editable Skill**:
A **Skill** linked directly from its local authoring directory into a **Reality** so changes to its source immediately take effect without reinstallation.
_Avoid_: Dev dependency, live skill

**Projection**:
The materialized representation of an active **Reality** inside a **Workspace** or the **Global Scope** in the native directory layout expected by each **Agent Target**, coexisting non-destructively with repository-tracked files.
_Avoid_: Mount, deployment, sync

**Binding**:
The active association between a **Workspace** or the **Global Scope** and at most one **Reality**, through which updates to the **Reality** propagate to that scope's **Projection**.
_Avoid_: Link, attachment, session

**Adoption**:
The import of unmanaged **Skills** and **Rules** from global **Agent Target** directories into a managed **Reality**, followed by removing the unmanaged originals so they no longer leak across **Workspaces**.
_Avoid_: Backup, quarantine, sync
