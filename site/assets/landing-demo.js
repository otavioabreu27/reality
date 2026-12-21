(() => {
  "use strict";

  const doc = document;
  const MAX_TERMINAL_ENTRIES = 8;
  const AGENT_TARGETS = [".agents", ".claude"];
  const REALITIES = {
    work: {
      skills: ["code-review", "deploy"],
      rules: ["rlt-release-checklist.md"],
    },
    personal: {
      skills: ["frontend-design"],
      rules: ["rlt-writing-voice.md"],
    },
  };
  const WORKSPACES = {
    a: "Workspace A",
    b: "Workspace B",
  };

  // Reality Shift demo: progressive enhancement for the two fixed Workspace
  // mockups. The markup ships each Workspace's initial Projection and terminal
  // entries so the section stays readable without JavaScript. Every update is
  // driven by an explicit click; there are no timers or automatic rotations.
  const initShiftDemo = () => {
    const demo = doc.querySelector("[data-shift-demo]");
    if (!demo) return;

    const workspaces = {
      a: demo.querySelector('.reality-workspace[data-workspace="a"]'),
      b: demo.querySelector('.reality-workspace[data-workspace="b"]'),
    };
    const log = demo.querySelector("[data-demo-log]");
    const status = demo.querySelector("[data-demo-status]");
    const targets = demo.getAttribute("data-demo-targets");
    const state = {
      a: workspaces.a.getAttribute("data-reality"),
      b: workspaces.b.getAttribute("data-reality"),
    };

    const formatCommand = (reality) => "rlt shift " + reality;
    const formatResult = (reality) =>
      "Shifted to '" + reality + "' (targets: " + targets + ")";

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
      AGENT_TARGETS.forEach((target) => {
        const targetBlock = doc.createElement("div");
        targetBlock.className = "projection-target";

        const heading = doc.createElement("p");
        heading.className = "projection-heading";
        const headingCode = doc.createElement("code");
        headingCode.textContent = target + "/";
        heading.append(headingCode);
        targetBlock.append(heading);

        const list = doc.createElement("ul");
        list.className = "projection-list";
        data.skills.forEach((skill) =>
          appendProjectionEntry(list, "Skill", target + "/skills/" + skill)
        );
        data.rules.forEach((rule) =>
          appendProjectionEntry(list, "Rule", target + "/rules/" + rule)
        );

        targetBlock.append(list);
        projection.append(targetBlock);
      });
      return projection;
    };

    const applyWorkspaceState = (id, reality) => {
      const workspace = workspaces[id];
      workspace.setAttribute("data-reality", reality);
      workspace.querySelector("[data-current-reality]").textContent = reality;
      const projections = workspace.querySelector("[data-workspace-projections]");
      projections.replaceChildren(buildProjection(reality));
      workspace.querySelectorAll("[data-shift-control]").forEach((control) => {
        control.setAttribute(
          "aria-pressed",
          control.getAttribute("data-reality") === reality ? "true" : "false"
        );
      });
    };

    const appendTerminalEntry = (id, reality) => {
      const entry = doc.createElement("li");
      entry.className = "demo-terminal__entry";

      const workspaceTag = doc.createElement("span");
      workspaceTag.className = "demo-terminal__workspace";
      workspaceTag.textContent = WORKSPACES[id];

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

    const shiftWorkspace = (id, reality) => {
      applyWorkspaceState(id, reality);
      state[id] = reality;
      const other = id === "a" ? "b" : "a";
      appendTerminalEntry(id, reality);
      status.textContent =
        WORKSPACES[id] +
        " shifted to " +
        reality +
        ". " +
        WORKSPACES[other] +
        " stays " +
        state[other] +
        ".";
    };

    demo.addEventListener("click", (event) => {
      const control = event.target.closest("[data-shift-control]");
      if (!control) return;
      shiftWorkspace(
        control.getAttribute("data-workspace"),
        control.getAttribute("data-reality")
      );
    });
  };

  try {
    initShiftDemo();
  } catch (_error) {
    // Demo interaction is progressive enhancement; the static state stays usable.
  }
})();
