(() => {
  "use strict";

  const doc = document;
  const root = doc.documentElement;
  const reduceQuery = window.matchMedia("(prefers-reduced-motion: reduce)");
  const finePointerQuery = window.matchMedia("(hover: hover) and (pointer: fine)");

  const onMediaChange = (query, handler) => {
    if (typeof query.addEventListener === "function") {
      query.addEventListener("change", handler);
    } else if (typeof query.addListener === "function") {
      query.addListener(handler);
    }
  };

  const safely = (init) => {
    try {
      init();
    } catch (_error) {
      // Motion is progressive enhancement; content stays usable if it fails.
    }
  };

  // Hero-only Shift field: a restrained 2D canvas layer rendered by
  // site/assets/landing-motion.js. The CSS fallback stays visible when canvas
  // drawing is unavailable or JavaScript is disabled.
  const initShiftField = () => {
    const field = doc.querySelector("[data-hero-field]");
    const canvas = doc.querySelector("[data-shift-field]");
    if (!field || !canvas || typeof canvas.getContext !== "function") return;

    let context = null;
    try {
      context = canvas.getContext("2d");
    } catch (_error) {
      context = null;
    }
    if (!context) return;

    const TAU = Math.PI * 2;
    const MAX_DPR = 2;
    const MAX_PARALLAX = 12;
    const MIN_PARTICLES = 60;
    const MAX_PARTICLES = 90;
    const LINK_DISTANCE = 116;
    const LINK_ALPHA = 0.13;
    const ORB_COUNT = 4;
    const OVERSCAN = 12;
    const COLORS = {
      blue: "26, 70, 255",
      ink: "11, 13, 18",
    };

    let width = 0;
    let height = 0;
    let linkDistance = LINK_DISTANCE;
    let dpr = 1;
    let particles = [];
    let orbs = [];
    let frameId = 0;
    let lastTime = 0;
    let inView = true;
    let visible = doc.visibilityState !== "hidden";
    let staticOnly = reduceQuery.matches;
    let pointerBound = false;
    let pointerTargetX = 0;
    let pointerTargetY = 0;
    let shiftX = 0;
    let shiftY = 0;
    let appliedTransform = "";

    const rand = (min, max) => min + Math.random() * (max - min);

    const makeParticle = () => {
      const blue = Math.random() < 0.68;
      const angle = Math.random() * TAU;
      const speed = rand(3, 10);
      return {
        x: Math.random() * width,
        y: Math.random() * height,
        radius: blue ? rand(0.8, 2.2) : rand(0.7, 1.8),
        tone: blue ? "blue" : "ink",
        alpha: blue ? rand(0.2, 0.44) : rand(0.13, 0.28),
        vx: Math.cos(angle) * speed,
        vy: Math.sin(angle) * speed,
      };
    };

    const createOrbs = () => {
      for (let index = 0; index < ORB_COUNT; index += 1) {
        const blue = index !== 2;
        orbs.push({
          x: Math.random(),
          y: Math.random(),
          scale: rand(0.2, 0.36),
          tone: blue ? "blue" : "ink",
          alpha: blue ? rand(0.045, 0.075) : rand(0.03, 0.05),
          vx: rand(-0.009, 0.009),
          vy: rand(-0.006, 0.006),
        });
      }
    };

    const particleCount = () => {
      const area = width * height;
      const ratio = Math.max(0, Math.min(1, area / 1600000));
      const count = Math.round(MIN_PARTICLES + (MAX_PARTICLES - MIN_PARTICLES) * ratio);
      return Math.max(MIN_PARTICLES, Math.min(MAX_PARTICLES, count));
    };

    const syncField = () => {
      const target = particleCount();
      while (particles.length < target) particles.push(makeParticle());
      while (particles.length > target) particles.pop();
      for (const particle of particles) {
        particle.x = ((particle.x % width) + width) % width;
        particle.y = ((particle.y % height) + height) % height;
      }
      if (!orbs.length) createOrbs();
    };

    const drawOrbs = () => {
      const span = Math.max(width, height);
      for (const orb of orbs) {
        const cx = orb.x * width;
        const cy = orb.y * height;
        const radius = Math.max(48, span * orb.scale);
        const color = COLORS[orb.tone];
        const gradient = context.createRadialGradient(cx, cy, 0, cx, cy, radius);
        gradient.addColorStop(0, "rgba(" + color + ", " + orb.alpha + ")");
        gradient.addColorStop(0.5, "rgba(" + color + ", " + (orb.alpha * 0.38).toFixed(3) + ")");
        gradient.addColorStop(1, "rgba(" + color + ", 0)");
        context.fillStyle = gradient;
        context.beginPath();
        context.arc(cx, cy, radius, 0, TAU);
        context.fill();
      }
    };

    const drawLinks = () => {
      const maxDistanceSq = linkDistance * linkDistance;
      context.lineWidth = 0.8;
      for (let first = 0; first < particles.length; first += 1) {
        const a = particles[first];
        for (let second = first + 1; second < particles.length; second += 1) {
          const b = particles[second];
          const dx = a.x - b.x;
          const dy = a.y - b.y;
          const distanceSq = dx * dx + dy * dy;
          if (distanceSq > maxDistanceSq) continue;
          const strength = 1 - Math.sqrt(distanceSq) / linkDistance;
          const tone = a.tone === "blue" || b.tone === "blue" ? COLORS.blue : COLORS.ink;
          context.strokeStyle = "rgba(" + tone + ", " + (strength * LINK_ALPHA).toFixed(3) + ")";
          context.beginPath();
          context.moveTo(a.x, a.y);
          context.lineTo(b.x, b.y);
          context.stroke();
        }
      }
    };

    const drawParticles = () => {
      for (const particle of particles) {
        context.fillStyle = "rgba(" + COLORS[particle.tone] + ", " + particle.alpha + ")";
        context.beginPath();
        context.arc(particle.x, particle.y, particle.radius, 0, TAU);
        context.fill();
      }
    };

    const drawFrame = () => {
      if (!width || !height) return;
      context.setTransform(dpr, 0, 0, dpr, 0, 0);
      context.clearRect(0, 0, width, height);
      drawOrbs();
      drawLinks();
      drawParticles();
    };

    const applyParallax = () => {
      const next =
        "translate3d(" + shiftX.toFixed(2) + "px, " + shiftY.toFixed(2) + "px, 0)";
      if (next === appliedTransform) return;
      appliedTransform = next;
      canvas.style.transform = next;
    };

    const stepField = (dt) => {
      for (const particle of particles) {
        particle.x += particle.vx * dt;
        particle.y += particle.vy * dt;
        if (particle.x < -8) particle.x += width + 16;
        else if (particle.x > width + 8) particle.x -= width + 16;
        if (particle.y < -8) particle.y += height + 16;
        else if (particle.y > height + 8) particle.y -= height + 16;
      }
      for (const orb of orbs) {
        orb.x += orb.vx * dt;
        orb.y += orb.vy * dt;
        if (orb.x < -0.25) orb.x = 1.25;
        else if (orb.x > 1.25) orb.x = -0.25;
        if (orb.y < -0.3) orb.y = 1.3;
        else if (orb.y > 1.3) orb.y = -0.3;
      }
    };

    const updateParallax = (dt) => {
      if (!pointerBound && shiftX === 0 && shiftY === 0) return;
      const ease = 1 - Math.exp(-dt * 5);
      const targetX = Math.max(-1, Math.min(1, pointerTargetX)) * MAX_PARALLAX;
      const targetY = Math.max(-1, Math.min(1, pointerTargetY)) * MAX_PARALLAX;
      shiftX += (targetX - shiftX) * ease;
      shiftY += (targetY - shiftY) * ease;
      shiftX = Math.max(-MAX_PARALLAX, Math.min(MAX_PARALLAX, shiftX));
      shiftY = Math.max(-MAX_PARALLAX, Math.min(MAX_PARALLAX, shiftY));
      applyParallax();
    };

    const shouldAnimate = () => !staticOnly && inView && visible;

    const render = (time) => {
      frameId = 0;
      if (!shouldAnimate()) return;
      if (lastTime === 0) lastTime = time;
      const dt = Math.min(0.05, Math.max(0, (time - lastTime) / 1000));
      lastTime = time;
      updateParallax(dt);
      stepField(dt);
      drawFrame();
      frameId = window.requestAnimationFrame(render);
    };

    const startLoop = () => {
      if (frameId || !shouldAnimate()) return;
      lastTime = 0;
      frameId = window.requestAnimationFrame(render);
    };

    const stopLoop = () => {
      if (frameId) {
        window.cancelAnimationFrame(frameId);
        frameId = 0;
      }
      lastTime = 0;
    };

    const refreshLoop = () => {
      if (staticOnly) return;
      if (inView && visible) startLoop();
      else stopLoop();
    };

    const onPointerMove = (event) => {
      if (!finePointerQuery.matches || staticOnly) return;
      const rect = field.getBoundingClientRect();
      if (rect.width < 1 || rect.height < 1) return;
      const nx = (event.clientX - rect.left) / rect.width;
      const ny = (event.clientY - rect.top) / rect.height;
      pointerTargetX = Math.max(-1, Math.min(1, nx * 2 - 1));
      pointerTargetY = Math.max(-1, Math.min(1, ny * 2 - 1));
    };

    const resetPointer = () => {
      pointerTargetX = 0;
      pointerTargetY = 0;
    };

    const syncPointer = () => {
      const shouldBind = finePointerQuery.matches && !staticOnly;
      if (shouldBind === pointerBound) return;
      pointerBound = shouldBind;
      if (shouldBind) {
        window.addEventListener("pointermove", onPointerMove, { passive: true });
        root.addEventListener("pointerleave", resetPointer, { passive: true });
      } else {
        window.removeEventListener("pointermove", onPointerMove);
        root.removeEventListener("pointerleave", resetPointer);
        resetPointer();
      }
    };

    const resize = () => {
      const rect = field.getBoundingClientRect();
      if (rect.width < 1 || rect.height < 1) return;
      width = Math.max(1, Math.round(rect.width + OVERSCAN * 2));
      height = Math.max(1, Math.round(rect.height + OVERSCAN * 2));
      const area = width * height;
      linkDistance = Math.max(64, Math.min(LINK_DISTANCE, Math.sqrt(area) * 0.105));
      dpr = Math.min(window.devicePixelRatio || 1, MAX_DPR);
      canvas.width = Math.max(1, Math.round(width * dpr));
      canvas.height = Math.max(1, Math.round(height * dpr));
      context.setTransform(dpr, 0, 0, dpr, 0, 0);
      syncField();
      field.classList.add("is-live");
      drawFrame();
      refreshLoop();
    };

    let resizeFrame = 0;
    const scheduleResize = () => {
      if (resizeFrame) return;
      resizeFrame = window.requestAnimationFrame(() => {
        resizeFrame = 0;
        resize();
      });
    };

    if (typeof window.IntersectionObserver === "function") {
      const viewObserver = new window.IntersectionObserver(
        (entries) => {
          for (const entry of entries) {
            inView = entry.isIntersecting;
          }
          refreshLoop();
        },
        { threshold: 0.01 }
      );
      viewObserver.observe(field);
    }

    if (typeof window.ResizeObserver === "function") {
      const resizeObserver = new window.ResizeObserver(scheduleResize);
      resizeObserver.observe(field);
    }
    window.addEventListener("resize", scheduleResize, { passive: true });

    doc.addEventListener("visibilitychange", () => {
      visible = doc.visibilityState !== "hidden";
      refreshLoop();
    });

    onMediaChange(reduceQuery, () => {
      staticOnly = reduceQuery.matches;
      if (staticOnly) {
        stopLoop();
        resetPointer();
        shiftX = 0;
        shiftY = 0;
        applyParallax();
        syncPointer();
        drawFrame();
      } else {
        syncPointer();
        refreshLoop();
      }
    });

    onMediaChange(finePointerQuery, () => {
      syncPointer();
      if (!finePointerQuery.matches) resetPointer();
    });

    resize();
    syncPointer();
  };

  // Progressive-enhancement scroll reveals. Content is visible by default;
  // the hidden state only exists while root has the motion-enhanced class.
  const initReveals = () => {
    const targets = Array.from(doc.querySelectorAll("[data-reveal]"));
    if (!targets.length || typeof window.IntersectionObserver !== "function") return;

    let observer = null;

    const inViewport = (element) => {
      const rect = element.getBoundingClientRect();
      const viewport = window.innerHeight || root.clientHeight || 0;
      return rect.top < viewport * 0.94 && rect.bottom > 0;
    };

    const markRevealed = (element) => {
      element.classList.add("is-revealed");
    };

    const assignStagger = () => {
      const groups = new Map();
      targets.forEach((element) => {
        const parent = element.parentElement || root;
        const group = groups.get(parent);
        if (group) group.push(element);
        else groups.set(parent, [element]);
      });
      groups.forEach((group) => {
        if (group.length < 2) return;
        group.forEach((element, index) => {
          element.style.setProperty("--reveal-delay", Math.min(index, 4) * 80 + "ms");
        });
      });
    };

    const revealAll = () => {
      targets.forEach(markRevealed);
      if (observer) {
        observer.disconnect();
        observer = null;
      }
      root.classList.remove("motion-enhanced");
    };

    const enable = () => {
      if (observer || reduceQuery.matches) return;
      assignStagger();
      observer = new window.IntersectionObserver(
        (entries, activeObserver) => {
          for (const entry of entries) {
            if (!entry.isIntersecting) continue;
            markRevealed(entry.target);
            activeObserver.unobserve(entry.target);
          }
        },
        { threshold: 0.12, rootMargin: "0px 0px -6% 0px" }
      );
      targets.forEach((element) => {
        if (inViewport(element)) markRevealed(element);
      });
      root.classList.add("motion-enhanced");
      targets.forEach((element) => {
        if (!element.classList.contains("is-revealed")) observer.observe(element);
      });
    };

    if (!reduceQuery.matches) enable();
    onMediaChange(reduceQuery, () => {
      if (reduceQuery.matches) revealAll();
      else enable();
    });
  };

  // Reality Shift demo: progressive enhancement for the interactive Workspace
  // mockups. The markup already ships the initial work/personal state, so the
  // section stays readable without JavaScript. Every update is driven by an
  // explicit click; there are no timers or automatic rotations.
  const initShiftDemo = () => {
    const demo = doc.querySelector("[data-shift-demo]");
    if (!demo) return;
    const workspaces = Array.from(demo.querySelectorAll(".reality-workspace"));
    if (!workspaces.length) return;
    const log = demo.querySelector("[data-demo-log]");
    const status = demo.querySelector("[data-demo-status]");
    const MAX_TERMINAL_ENTRIES = 8;
    const TARGETS = "agents, claude";

    const readLabel = (workspace) => {
      const title = workspace.querySelector(".workspace-title");
      const text = title ? title.textContent.trim() : "";
      return text || "Workspace";
    };

    const applyWorkspaceState = (workspace, reality) => {
      workspace.dataset.reality = reality;
      const chip = workspace.querySelector("[data-current-reality]");
      if (chip) chip.textContent = reality;
      const projections = workspace.querySelectorAll("[data-projection]");
      projections.forEach((projection) => {
        projection.hidden = projection.dataset.projection !== reality;
      });
      const controls = workspace.querySelectorAll("[data-shift-control]");
      controls.forEach((control) => {
        control.setAttribute(
          "aria-pressed",
          control.dataset.reality === reality ? "true" : "false"
        );
      });
    };

    const appendTerminalEntry = (workspaceLabel, reality) => {
      if (!log) return;
      const entry = doc.createElement("li");
      entry.className = "demo-terminal__entry";

      const workspaceTag = doc.createElement("span");
      workspaceTag.className = "demo-terminal__workspace";
      workspaceTag.textContent = workspaceLabel;

      const command = doc.createElement("code");
      command.className = "demo-terminal__command";
      const prompt = doc.createElement("span");
      prompt.className = "terminal-prompt";
      prompt.setAttribute("aria-hidden", "true");
      prompt.textContent = "$";
      command.appendChild(prompt);
      command.appendChild(doc.createTextNode(" rlt shift " + reality));

      const result = doc.createElement("span");
      result.className = "demo-terminal__result";
      result.textContent =
        "Shifted to '" + reality + "' (targets: " + TARGETS + ")";

      entry.appendChild(workspaceTag);
      entry.appendChild(command);
      entry.appendChild(result);
      log.appendChild(entry);
      while (log.children.length > MAX_TERMINAL_ENTRIES) {
        log.removeChild(log.firstElementChild);
      }
    };

    const shiftWorkspace = (workspace, reality) => {
      const label = readLabel(workspace);
      applyWorkspaceState(workspace, reality);
      const other = workspaces.find((item) => item !== workspace);
      const otherLabel = other ? readLabel(other) : "";
      const otherReality = other ? other.dataset.reality || "unset" : "";
      appendTerminalEntry(label, reality);
      if (status) {
        if (other) {
          status.textContent =
            label +
            " shifted to " +
            reality +
            ". " +
            otherLabel +
            " stays " +
            otherReality +
            ".";
        } else {
          status.textContent = label + " shifted to " + reality + ".";
        }
      }
    };

    demo.addEventListener("click", (event) => {
      const target = event.target;
      const control =
        target && typeof target.closest === "function"
          ? target.closest("[data-shift-control]")
          : null;
      if (!control || !demo.contains(control)) return;
      const workspaceId = control.dataset.workspace;
      const reality = control.dataset.reality;
      if (!workspaceId || !reality) return;
      const workspace =
        workspaces.find((item) => item.dataset.workspace === workspaceId) || null;
      if (!workspace) return;
      shiftWorkspace(workspace, reality);
    });

    workspaces.forEach((workspace) => {
      const reality = workspace.dataset.reality || "work";
      applyWorkspaceState(workspace, reality);
    });
  };

  safely(initShiftField);
  safely(initReveals);
  safely(initShiftDemo);
})();
