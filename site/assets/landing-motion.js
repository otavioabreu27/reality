(() => {
  "use strict";

  const doc = document;
  const root = doc.documentElement;
  const reduceQuery = window.matchMedia("(prefers-reduced-motion: reduce)");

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

  // Hero-only Shift field: a restrained 2D canvas layer over the paper
  // background. The CSS fallback stays visible when canvas drawing is
  // unavailable or JavaScript is disabled.
  const initShiftField = () => {
    const field = doc.querySelector("[data-hero-field]");
    if (!field) return;

    let triggerCanvasPulse = () => {};

    // The background responds only to the copy action, never to pointer movement.
    const triggerCopyPulse = () => {
      if (reduceQuery.matches) return;
      field.classList.remove("is-copy-pulse");
      void field.offsetWidth;
      field.classList.add("is-copy-pulse");
      triggerCanvasPulse();
    };

    doc.addEventListener("reality:copy", triggerCopyPulse);
    field.addEventListener("animationend", (event) => {
      if (event.animationName === "field-copy-pulse") {
        field.classList.remove("is-copy-pulse");
      }
    });

    const canvas = doc.querySelector("[data-shift-field]");
    if (!canvas || typeof canvas.getContext !== "function") return;

    let context = null;
    try {
      context = canvas.getContext("2d");
    } catch (_error) {
      context = null;
    }
    if (!context) return;

    const TAU = Math.PI * 2;
    const MAX_DPR = 2;
    const PULSE_DURATION = 900;
    const MIN_PARTICLES = 90;
    const MAX_PARTICLES = 140;
    const LINK_DISTANCE = 150;
    const LINK_ALPHA = 0.34;
    const ORB_COUNT = 5;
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
    let pulseStart = -1;

    const rand = (min, max) => min + Math.random() * (max - min);

    const makeParticle = () => {
      const blue = Math.random() < 0.72;
      const angle = Math.random() * TAU;
      const speed = rand(5, 16);
      return {
        x: Math.random() * width,
        y: Math.random() * height,
        radius: blue ? rand(1.4, 3.2) : rand(1.1, 2.4),
        tone: blue ? "blue" : "ink",
        alpha: blue ? rand(0.34, 0.72) : rand(0.2, 0.46),
        halo: blue && Math.random() < 0.32,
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
          scale: rand(0.26, 0.46),
          tone: blue ? "blue" : "ink",
          alpha: blue ? rand(0.11, 0.19) : rand(0.06, 0.11),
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

    const drawOrbs = (time = 0, energy = 0) => {
      const span = Math.max(width, height);
      for (let index = 0; index < orbs.length; index += 1) {
        const orb = orbs[index];
        const cx = orb.x * width;
        const cy = orb.y * height;
        const pulse = 1 + Math.sin(time * 0.0007 + index * 1.7) * 0.08 + energy * 0.12;
        const radius = Math.max(64, span * orb.scale * pulse);
        const color = COLORS[orb.tone];
        const alpha = orb.alpha * (0.9 + 0.1 * Math.sin(time * 0.0009 + index)) * (1 + energy * 0.9);
        const gradient = context.createRadialGradient(cx, cy, 0, cx, cy, radius);
        gradient.addColorStop(0, "rgba(" + color + ", " + alpha.toFixed(3) + ")");
        gradient.addColorStop(0.5, "rgba(" + color + ", " + (alpha * 0.4).toFixed(3) + ")");
        gradient.addColorStop(1, "rgba(" + color + ", 0)");
        context.fillStyle = gradient;
        context.beginPath();
        context.arc(cx, cy, radius, 0, TAU);
        context.fill();
      }
    };

    const drawLinks = (energy = 0) => {
      const maxDistanceSq = linkDistance * linkDistance;
      context.lineWidth = 1.15 + energy * 1.0;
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
          context.strokeStyle = "rgba(" + tone + ", " + (strength * LINK_ALPHA * (1 + energy * 1.5)).toFixed(3) + ")";
          context.beginPath();
          context.moveTo(a.x, a.y);
          context.lineTo(b.x, b.y);
          context.stroke();
        }
      }
    };

    const drawParticles = (energy = 0) => {
      for (const particle of particles) {
        if (particle.halo) {
          const haloAlpha = particle.alpha * (0.22 + energy * 0.55);
          context.fillStyle =
            "rgba(" + COLORS[particle.tone] + ", " + haloAlpha.toFixed(3) + ")";
          context.beginPath();
          context.arc(particle.x, particle.y, particle.radius * 4.2, 0, TAU);
          context.fill();
        }
        const alpha = Math.min(1, particle.alpha * (1 + energy * 0.55));
        context.fillStyle = "rgba(" + COLORS[particle.tone] + ", " + alpha.toFixed(3) + ")";
        context.beginPath();
        context.arc(particle.x, particle.y, particle.radius, 0, TAU);
        context.fill();
      }
    };

    const drawPulseRings = (progress) => {
      const eased = 1 - Math.pow(1 - progress, 3);
      const maxRadius = Math.hypot(width, height) * 0.56;
      const base = Math.min(width, height) * 0.14;
      const cx = width * 0.5;
      const cy = height * 0.46;
      for (let ring = 0; ring < 2; ring += 1) {
        const local = Math.max(0, Math.min(1, eased - ring * 0.18));
        if (local <= 0) continue;
        const radius = base + (maxRadius - base) * local;
        const alpha = (1 - progress) * (ring === 0 ? 0.62 : 0.34);
        context.strokeStyle = "rgba(" + COLORS.blue + ", " + alpha.toFixed(3) + ")";
        context.lineWidth = ring === 0 ? 2.6 : 1.7;
        context.beginPath();
        context.arc(cx, cy, radius, 0, TAU);
        context.stroke();
      }
    };

    const drawFrame = (time = 0) => {
      if (!width || !height) return;
      context.setTransform(dpr, 0, 0, dpr, 0, 0);
      context.clearRect(0, 0, width, height);
      const elapsed = pulseStart >= 0 ? time - pulseStart : PULSE_DURATION;
      const pulse = elapsed >= 0 && elapsed < PULSE_DURATION ? elapsed / PULSE_DURATION : 1;
      const energy = pulse < 1 ? Math.pow(1 - pulse, 2) : 0;
      drawOrbs(time, energy);
      drawLinks(energy);
      drawParticles(energy);
      if (pulse < 1) drawPulseRings(pulse);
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

    const shouldAnimate = () => !staticOnly && inView && visible;

    const render = (time) => {
      frameId = 0;
      if (!shouldAnimate()) return;
      if (lastTime === 0) lastTime = time;
      const dt = Math.min(0.05, Math.max(0, (time - lastTime) / 1000));
      lastTime = time;
      stepField(dt);
      drawFrame(time);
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

    const resize = () => {
      const rect = field.getBoundingClientRect();
      if (rect.width < 1 || rect.height < 1) return;
      width = Math.max(1, Math.round(rect.width + OVERSCAN * 2));
      height = Math.max(1, Math.round(rect.height + OVERSCAN * 2));
      const area = width * height;
      linkDistance = Math.max(72, Math.min(LINK_DISTANCE, Math.sqrt(area) * 0.15));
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

    triggerCanvasPulse = () => {
      pulseStart = window.performance.now();
      refreshLoop();
    };

    onMediaChange(reduceQuery, () => {
      staticOnly = reduceQuery.matches;
      if (staticOnly) {
        stopLoop();
        pulseStart = -1;
        field.classList.remove("is-copy-pulse");
        drawFrame();
      } else {
        refreshLoop();
      }
    });

    resize();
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
          element.style.setProperty("--reveal-delay", Math.min(index, 4) * 100 + "ms");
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

  safely(initShiftField);
  safely(initReveals);
})();
