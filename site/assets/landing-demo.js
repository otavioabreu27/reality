(() => {
  "use strict";

  const doc = document;
  const MAX_TERMINAL_ENTRIES = 8;
  const TARGETS = ["agents", "claude", "codex", "gemini", "deepseek", "cursor"];
  const REALITIES = {
    work: {
      icon: "icon-briefcase",
      skills: ["code-review", "deploy"],
      rules: [{ name: "release-checklist", file: "release-checklist.md" }],
      subagents: ["reviewer"],
    },
    personal: {
      icon: "icon-moon",
      skills: ["frontend-design"],
      rules: [{ name: "writing-voice", file: "writing-voice.md" }],
      subagents: ["editor"],
    },
  };
  const WORKSPACES = {
    acme: { name: "Acme Web", initialReality: "work" },
    side: { name: "Side Project", initialReality: "personal" },
  };
  const reduceQuery =
    typeof window.matchMedia === "function"
      ? window.matchMedia("(prefers-reduced-motion: reduce)")
      : { matches: false };

  const onMediaChange = (query, handler) => {
    if (typeof query.addEventListener === "function") {
      query.addEventListener("change", handler);
    } else if (typeof query.addListener === "function") {
      query.addListener(handler);
    }
  };

  // Progressive enhancement for the two Workspace mockups: static markup
  // ships the initial state, and this script rebuilds it on each explicit
  // click. There are no timers or automatic rotations.
  const initShiftDemo = () => {
    const demo = doc.querySelector("[data-shift-demo]");
    if (!demo) return;

    const workspaces = {};
    const state = {};
    Object.keys(WORKSPACES).forEach((id) => {
      const workspace = demo.querySelector(
        '.reality-workspace[data-workspace="' + id + '"]'
      );
      if (!workspace) return;
      workspaces[id] = workspace;
      state[id] = WORKSPACES[id].initialReality;
    });

    const log = demo.querySelector("[data-demo-log]");
    const status = demo.querySelector("[data-demo-status]");
    const targetNames = TARGETS.join(", ");

    const formatCommand = (reality) => "rlt shift " + reality;
    const formatResult = (reality) =>
      "Shifted to '" + reality + "' (targets: " + targetNames + ")";

    const renderTargetBadges = (workspace) => {
      const badges = workspace.querySelector("[data-target-badges]");
      if (!badges) return;
      badges.replaceChildren();
      TARGETS.forEach((target) => {
        const badge = doc.createElement("li");
        badge.className = "target-badge";
        const code = doc.createElement("code");
        code.textContent = "." + target;
        badge.append(code);
        badges.append(badge);
      });
    };

    const appendProjectionEntry = (list, kind, path) => {
      const entry = doc.createElement("li");
      entry.className = "projection-entry";
      const kindLabel = doc.createElement("span");
      kindLabel.className = "projection-kind";
      kindLabel.textContent = kind;
      const pathLabel = doc.createElement("code");
      pathLabel.textContent = path;
      entry.append(kindLabel, pathLabel);
      list.append(entry);
    };

    const buildProjection = (reality) => {
      const data = REALITIES[reality];
      const projection = doc.createElement("div");
      projection.className = "demo-projection";
      projection.setAttribute("data-projection", reality);
      const block = (heading, entries) => {
        const targetBlock = doc.createElement("div");
        targetBlock.className = "projection-target";
        const headingEl = doc.createElement("p");
        headingEl.className = "projection-heading";
        const headingCode = doc.createElement("code");
        headingCode.textContent = heading;
        headingEl.append(headingCode);
        targetBlock.append(headingEl);
        const list = doc.createElement("ul");
        list.className = "projection-list";
        entries.forEach(([kind, path]) => appendProjectionEntry(list, kind, path));
        targetBlock.append(list);
        projection.append(targetBlock);
      };
      const skills = (root) =>
        data.skills.map((skill) => ["Skill", root + "/skills/" + skill]);
      const rules = (root) =>
        data.rules.map((rule) => ["Rule", root + "/rules/" + rule.file]);
      const subagents = (root) =>
        data.subagents.map((name) => ["Subagent", root + "/agents/" + name + ".md"]);
      block(".agents/", [...skills(".agents"), ...rules(".agents"), ...subagents(".agents")]);
      block(".claude/", [...skills(".claude"), ...rules(".claude"), ...subagents(".claude")]);
      block("codex", [
        ...data.rules.map(() => ["Rule", "AGENTS.override.md"]),
        ...data.subagents.map((name) => ["Subagent", ".codex/agents/" + name + ".toml"]),
      ]);
      block(".gemini/", data.subagents.map((name) => ["Subagent", ".gemini/agents/" + name + ".md"]));
      block(".deepseek/", data.subagents.map((name) => ["Subagent", ".deepseek/agents/" + name + ".md"]));
      block(".cursor/", data.subagents.map((name) => ["Subagent", ".cursor/agents/" + name + ".md"]));
      return projection;
    };

    const appendChip = (list, kind, name) => {
      const chip = doc.createElement("li");
      chip.className = "agent-chip agent-chip--" + kind.toLowerCase();
      const kindLabel = doc.createElement("span");
      kindLabel.className = "agent-chip__kind";
      kindLabel.textContent = kind;
      const nameLabel = doc.createElement("code");
      nameLabel.className = "agent-chip__name";
      nameLabel.textContent = name;
      chip.append(kindLabel, nameLabel);
      list.append(chip);
    };

    const renderWorkspace = (id, reality) => {
      const workspace = workspaces[id];
      const data = REALITIES[reality];
      if (!workspace || !data) return;
      workspace.setAttribute("data-reality", reality);

      const identity = workspace.querySelector("[data-current-reality]");
      Object.keys(REALITIES).forEach((name) => {
        identity.classList.remove("reality-chip--" + name);
      });
      identity.classList.add("reality-chip--" + reality);
      identity.querySelector("[data-reality-name]").textContent = reality;
      const iconUse = identity.querySelector("use");
      if (iconUse) iconUse.setAttribute("href", "#" + data.icon);

      const chips = workspace.querySelector("[data-agent-chips]");
      chips.replaceChildren();
      data.skills.forEach((skill) => appendChip(chips, "Skill", skill));
      data.rules.forEach((rule) => appendChip(chips, "Rule", rule.name));
      data.subagents.forEach((name) => appendChip(chips, "Subagent", name));

      renderTargetBadges(workspace);

      const projections = workspace.querySelector("[data-workspace-projections]");
      projections.replaceChildren(buildProjection(reality));
      workspace.querySelectorAll("[data-shift-control]").forEach((control) => {
        control.setAttribute(
          "aria-pressed",
          control.getAttribute("data-reality") === reality ? "true" : "false"
        );
      });
      const cueReality = workspace.querySelector("[data-unchanged-reality]");
      if (cueReality) cueReality.textContent = reality;
      state[id] = reality;
    };

    const appendTerminalEntry = (id, reality) => {
      const entry = doc.createElement("li");
      entry.className = "demo-terminal__entry";

      const workspaceTag = doc.createElement("span");
      workspaceTag.className = "demo-terminal__workspace";
      workspaceTag.textContent = WORKSPACES[id].name;

      const command = doc.createElement("code");
      command.className = "demo-terminal__command";
      const prompt = doc.createElement("span");
      prompt.className = "terminal-prompt";
      prompt.setAttribute("aria-hidden", "true");
      prompt.textContent = "$";
      command.append(prompt, doc.createTextNode(" " + formatCommand(reality)));

      const result = doc.createElement("span");
      result.className = "demo-terminal__result";
      result.textContent = formatResult(reality);

      entry.append(workspaceTag, command, result);
      log.append(entry);
      while (log.children.length > MAX_TERMINAL_ENTRIES) {
        log.firstElementChild.remove();
      }
    };

    const clearShiftMotion = () => {
      Object.keys(workspaces).forEach((key) => {
        workspaces[key].classList.remove("is-shifting");
      });
    };

    const shiftWorkspace = (id, reality) => {
      if (!workspaces[id] || !REALITIES[reality] || state[id] === reality) return;
      const workspace = workspaces[id];
      const other = Object.keys(workspaces).find((key) => key !== id);
      clearShiftMotion();
      renderWorkspace(id, reality);

      if (other) {
        const otherCue = workspaces[other].querySelector(
          "[data-workspace-unchanged]"
        );
        if (otherCue) {
          const otherReality = otherCue.querySelector(
            "[data-unchanged-reality]"
          );
          if (otherReality) otherReality.textContent = state[other];
          otherCue.hidden = false;
        }
        status.textContent =
          WORKSPACES[id].name +
          " shifted to " +
          reality +
          ". " +
          WORKSPACES[other].name +
          " stays " +
          state[other] +
          " (unchanged).";
      } else {
        status.textContent =
          WORKSPACES[id].name + " shifted to " + reality + ".";
      }
      const targetCue = workspace.querySelector("[data-workspace-unchanged]");
      if (targetCue) targetCue.hidden = true;

      appendTerminalEntry(id, reality);

      if (!reduceQuery.matches) {
        // Force a style flush so repeated shifts restart the CSS animations.
        void workspace.offsetWidth;
        workspace.classList.add("is-shifting");
      }
    };

    Object.keys(workspaces).forEach((id) => {
      const workspace = workspaces[id];
      renderWorkspace(id, state[id]);
      workspace.addEventListener("animationend", (event) => {
        if (event.target !== workspace) return;
        if (event.animationName !== "shift-glow") return;
        workspace.classList.remove("is-shifting");
      });
    });

    onMediaChange(reduceQuery, () => {
      if (!reduceQuery.matches) return;
      clearShiftMotion();
    });

    demo.addEventListener("click", (event) => {
      const control = event.target.closest("[data-shift-control]");
      if (!control) return;
      const workspace = control.closest(".reality-workspace");
      const id = workspace && workspace.getAttribute("data-workspace");
      if (!id || !workspaces[id]) return;
      shiftWorkspace(id, control.getAttribute("data-reality"));
    });
  };

  try {
    initShiftDemo();
  } catch (_error) {
    // Demo interaction is progressive enhancement; the static state stays usable.
  }
})();
