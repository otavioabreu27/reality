# Context Switcher

Manages isolated, switchable collections of user-installed agent capabilities and instructions so each project or workflow only exposes relevant context to an AI coding agent's context window.

## Language

**Environment**:
A named, self-contained collection of **Skills** and optional **Rules** that is isolated from all other **Environments** (analogous to a Python virtual environment).
_Avoid_: Context window, janela de contexto, profile, layer, mixin

**Skill**:
A user-installable capability package that teaches an **Agent Target** a specific workflow, domain procedure, or tool usage pattern, distinct from capabilities built into the agent runtime itself.
_Avoid_: Plugin, extension, built-in skill

**Rule**:
A persistent, user-authored instruction document bound to an **Environment** that governs **Agent Target** behavior whenever that **Environment** is active.
_Avoid_: System prompt, skill, command

**Workspace**:
A project directory bound to at most one active **Environment** at a time, isolated from other project directories open concurrently on the same machine.
_Avoid_: Session, window, shell

**Agent Target**:
An AI coding agent runtime (such as Claude Code or an `.agents`-compatible agent) to which an active **Environment** exposes its **Skills** and **Rules**.
_Avoid_: Client, IDE, model provider

**Skill Store**:
The local catalog of cached **Skill** revisions fetched from upstream repositories or imported locally, from which **Environments** install packages without re-downloading.
_Avoid_: Registry, marketplace, global skills

**Editable Skill**:
A **Skill** linked directly from its local authoring directory into an **Environment** so changes to its source immediately take effect without reinstallation.
_Avoid_: Dev dependency, live skill

**Projection**:
The materialized representation of an active **Environment** inside a **Workspace** (or global default scope) in the native directory layout expected by each **Agent Target**, coexisting non-destructively with repository-tracked files.
_Avoid_: Mount, deployment, sync

**Binding**:
The active association between a **Workspace** and at most one **Environment**, through which updates to the **Environment** propagate to that **Workspace**'s **Projection**.
_Avoid_: Link, attachment, session

**Adoption**:
The import of unmanaged **Skills** and **Rules** from global **Agent Target** directories into a managed **Environment**, followed by removing the unmanaged originals so they no longer leak across **Workspaces**.
_Avoid_: Backup, quarantine, sync

