// Interactive amber-phosphor visualization comparing Struo's streaming
// per-part Cargo graph execution against a pre-build barrier (Bazel module
// extension) across cold builds, warm remote cache, and leaf edits.

function rgbOf(host, cssVar) {
  const probe = document.createElement("span")
  probe.style.color = `var(${cssVar})`
  probe.style.position = "absolute"
  probe.style.visibility = "hidden"
  host.appendChild(probe)
  const color = getComputedStyle(probe).color
  probe.remove()
  const canvas = document.createElement("canvas")
  canvas.width = 1
  canvas.height = 1
  const ctx = canvas.getContext("2d")
  ctx.fillStyle = color
  ctx.fillRect(0, 0, 1, 1)
  const [r, g, b] = ctx.getImageData(0, 0, 1, 1).data
  return [r, g, b]
}

function rgba(rgb, alpha) {
  return `rgba(${rgb[0]}, ${rgb[1]}, ${rgb[2]}, ${alpha})`
}

// Nodes in normalized coordinates (0..1 x, 0..1 y inside the DAG region).
// Top band: active build graph for `codex-execpolicy`.
// Bottom band: sibling workspace crate (`codex-tui` -> `ratatui`, `rusty_v8`)
// that is NOT needed when building `codex-execpolicy`.
const NODES = [
  { id: "libc", label: "libc", sub: "crates.io", col: 0, x: 0.11, y: 0.24, active: true, kind: "dep" },
  { id: "serde", label: "serde", sub: "crates.io", col: 0, x: 0.11, y: 0.44, active: true, kind: "dep" },
  { id: "starlark", label: "starlark", sub: "crates.io", col: 0, x: 0.11, y: 0.64, active: true, kind: "dep" },
  { id: "serde_derive", label: "serde_derive", sub: "proc-macro", col: 1, x: 0.38, y: 0.34, active: true, kind: "macro" },
  { id: "starlark_syn", label: "starlark_syntax", sub: "crates.io", col: 1, x: 0.38, y: 0.64, active: true, kind: "dep" },
  { id: "rules", label: "execpolicy-rules", sub: "workspace", col: 2, x: 0.65, y: 0.44, active: true, kind: "ws" },
  { id: "execpolicy", label: "codex-execpolicy", sub: "binary", col: 3, x: 0.89, y: 0.44, active: true, kind: "bin" },
  // Unused sibling branch in the same workspace
  { id: "rusty_v8", label: "rusty_v8", sub: "git + 22 submodules", col: 0, x: 0.11, y: 0.88, active: false, kind: "unused" },
  { id: "ratatui", label: "ratatui", sub: "crates.io", col: 1, x: 0.38, y: 0.88, active: false, kind: "unused" },
  { id: "tui", label: "codex-tui", sub: "sibling member", col: 2, x: 0.65, y: 0.88, active: false, kind: "unused" },
]

const EDGES = [
  ["libc", "serde_derive"],
  ["serde", "serde_derive"],
  ["serde", "rules"],
  ["serde_derive", "rules"],
  ["starlark", "starlark_syn"],
  ["starlark_syn", "rules"],
  ["rules", "execpolicy"],
  ["rusty_v8", "tui"],
  ["ratatui", "tui"],
]

// Schedule spans [start, end] in normalized cycle time (0..1) per (mode, scenario).
// Phases: "resolve" | "fetch" | "compile" | "cached" | "skipped" | "done"
const SCHEDULES = {
  struo: {
    cold: {
      duration: 9.0,
      barrier: null,
      cacheRail: false,
      stats: {
        unused: "Skipped",
        firstCompile: "0.3s (overlapped)",
        resolution: "Per-part, cached",
      },
      summary: "Struo streams per-part resolution, downloads, and rustc compiles in parallel while leaving codex-tui and rusty_v8 untouched.",
      spans: {
        libc:         [{ p: "resolve", a: 0.02, b: 0.08 }, { p: "fetch", a: 0.08, b: 0.15 }, { p: "compile", a: 0.15, b: 0.28 }],
        serde:        [{ p: "resolve", a: 0.02, b: 0.09 }, { p: "fetch", a: 0.09, b: 0.19 }, { p: "compile", a: 0.19, b: 0.34 }],
        starlark:     [{ p: "resolve", a: 0.04, b: 0.12 }, { p: "fetch", a: 0.12, b: 0.25 }, { p: "compile", a: 0.25, b: 0.56 }],
        serde_derive: [{ p: "resolve", a: 0.08, b: 0.14 }, { p: "fetch", a: 0.14, b: 0.22 }, { p: "compile", a: 0.26, b: 0.44 }],
        starlark_syn: [{ p: "resolve", a: 0.10, b: 0.16 }, { p: "fetch", a: 0.16, b: 0.26 }, { p: "compile", a: 0.34, b: 0.54 }],
        rules:        [{ p: "compile", a: 0.48, b: 0.64 }],
        execpolicy:   [{ p: "compile", a: 0.60, b: 0.74 }],
        rusty_v8:     [{ p: "skipped", a: 0.0, b: 1.0 }],
        ratatui:      [{ p: "skipped", a: 0.0, b: 1.0 }],
        tui:          [{ p: "skipped", a: 0.0, b: 1.0 }],
      },
    },
    remote: {
      duration: 6.0,
      barrier: null,
      cacheRail: true,
      stats: {
        unused: "Skipped",
        firstCompile: "0 compiles",
        resolution: "Restored remotely",
      },
      summary: "On a fresh checkout, Struo restores the settled graph and target outputs straight from the remote cache without downloading crate archives.",
      spans: {
        libc:         [{ p: "cached", a: 0.08, b: 0.22 }],
        serde:        [{ p: "cached", a: 0.10, b: 0.24 }],
        starlark:     [{ p: "cached", a: 0.12, b: 0.28 }],
        serde_derive: [{ p: "cached", a: 0.14, b: 0.28 }],
        starlark_syn: [{ p: "cached", a: 0.16, b: 0.30 }],
        rules:        [{ p: "cached", a: 0.20, b: 0.34 }],
        execpolicy:   [{ p: "cached", a: 0.24, b: 0.40 }],
        rusty_v8:     [{ p: "skipped", a: 0.0, b: 1.0 }],
        ratatui:      [{ p: "skipped", a: 0.0, b: 1.0 }],
        tui:          [{ p: "skipped", a: 0.0, b: 1.0 }],
      },
    },
    leaf: {
      duration: 5.5,
      barrier: null,
      cacheRail: true,
      stats: {
        unused: "Skipped",
        firstCompile: "1 crate rebuilt",
        resolution: "Reused directly",
      },
      summary: "After editing execpolicy/src/main.rs, the workspace watcher reports that only a source file changed. Struo loads the settled graph directly, checks only what the edit touches, and recompiles just the leaf binary.",
      spans: {
        libc:         [{ p: "cached", a: 0.04, b: 0.14 }],
        serde:        [{ p: "cached", a: 0.04, b: 0.14 }],
        starlark:     [{ p: "cached", a: 0.04, b: 0.14 }],
        serde_derive: [{ p: "cached", a: 0.06, b: 0.16 }],
        starlark_syn: [{ p: "cached", a: 0.06, b: 0.16 }],
        rules:        [{ p: "cached", a: 0.08, b: 0.18 }],
        execpolicy:   [{ p: "compile", a: 0.18, b: 0.42 }],
        rusty_v8:     [{ p: "skipped", a: 0.0, b: 1.0 }],
        ratatui:      [{ p: "skipped", a: 0.0, b: 1.0 }],
        tui:          [{ p: "skipped", a: 0.0, b: 1.0 }],
      },
    },
  },
  bazel: {
    cold: {
      duration: 9.0,
      barrier: { a: 0.0, b: 0.38, label: "MODULE EXTENSION BARRIER (WHOLE LOCKFILE)" },
      cacheRail: false,
      stats: {
        unused: "Metadata resolved",
        firstCompile: "After barrier",
        resolution: "Whole workspace",
      },
      summary: "Bazel's module extension resolves the whole workspace lockfile before any target using third-party crates can analyze or compile.",
      spans: {
        libc:         [{ p: "resolve", a: 0.03, b: 0.36 }, { p: "fetch", a: 0.39, b: 0.48 }, { p: "compile", a: 0.48, b: 0.60 }],
        serde:        [{ p: "resolve", a: 0.03, b: 0.36 }, { p: "fetch", a: 0.39, b: 0.50 }, { p: "compile", a: 0.50, b: 0.65 }],
        starlark:     [{ p: "resolve", a: 0.03, b: 0.36 }, { p: "fetch", a: 0.39, b: 0.52 }, { p: "compile", a: 0.52, b: 0.84 }],
        serde_derive: [{ p: "resolve", a: 0.05, b: 0.36 }, { p: "fetch", a: 0.42, b: 0.52 }, { p: "compile", a: 0.58, b: 0.74 }],
        starlark_syn: [{ p: "resolve", a: 0.05, b: 0.36 }, { p: "fetch", a: 0.42, b: 0.52 }, { p: "compile", a: 0.64, b: 0.80 }],
        rules:        [{ p: "compile", a: 0.78, b: 0.90 }],
        execpolicy:   [{ p: "compile", a: 0.88, b: 0.98 }],
        rusty_v8:     [{ p: "resolve", a: 0.03, b: 0.36 }, { p: "skipped", a: 0.38, b: 1.0 }],
        ratatui:      [{ p: "resolve", a: 0.03, b: 0.36 }, { p: "skipped", a: 0.38, b: 1.0 }],
        tui:          [{ p: "resolve", a: 0.10, b: 0.36 }, { p: "skipped", a: 0.38, b: 1.0 }],
      },
    },
    remote: {
      duration: 6.0,
      barrier: { a: 0.0, b: 0.24, label: "SERVER START + EXTENSION" },
      cacheRail: true,
      stats: {
        unused: "Skipped",
        firstCompile: "0 compiles",
        resolution: "MODULE.bazel.lock",
      },
      summary: "With a committed lockfile and warm remote cache, a fresh runner still starts the Bazel server, runs the extension locally, and loads external crate repos before restoring hits.",
      spans: {
        libc:         [{ p: "fetch", a: 0.24, b: 0.38 }, { p: "cached", a: 0.38, b: 0.50 }],
        serde:        [{ p: "fetch", a: 0.24, b: 0.40 }, { p: "cached", a: 0.40, b: 0.54 }],
        starlark:     [{ p: "fetch", a: 0.24, b: 0.44 }, { p: "cached", a: 0.44, b: 0.60 }],
        serde_derive: [{ p: "fetch", a: 0.28, b: 0.42 }, { p: "cached", a: 0.44, b: 0.58 }],
        starlark_syn: [{ p: "fetch", a: 0.28, b: 0.44 }, { p: "cached", a: 0.48, b: 0.62 }],
        rules:        [{ p: "cached", a: 0.56, b: 0.70 }],
        execpolicy:   [{ p: "cached", a: 0.66, b: 0.80 }],
        rusty_v8:     [{ p: "skipped", a: 0.0, b: 1.0 }],
        ratatui:      [{ p: "skipped", a: 0.0, b: 1.0 }],
        tui:          [{ p: "skipped", a: 0.0, b: 1.0 }],
      },
    },
    leaf: {
      duration: 5.5,
      barrier: null,
      cacheRail: true,
      stats: {
        unused: "Skipped",
        firstCompile: "1 crate rebuilt",
        resolution: "Hot JVM daemon",
      },
      summary: "With the Bazel server warm in memory, a leaf edit recompiles only codex-execpolicy while dependencies stay cached.",
      spans: {
        libc:         [{ p: "cached", a: 0.06, b: 0.16 }],
        serde:        [{ p: "cached", a: 0.06, b: 0.16 }],
        starlark:     [{ p: "cached", a: 0.06, b: 0.16 }],
        serde_derive: [{ p: "cached", a: 0.08, b: 0.18 }],
        starlark_syn: [{ p: "cached", a: 0.08, b: 0.18 }],
        rules:        [{ p: "cached", a: 0.10, b: 0.20 }],
        execpolicy:   [{ p: "compile", a: 0.22, b: 0.48 }],
        rusty_v8:     [{ p: "skipped", a: 0.0, b: 1.0 }],
        ratatui:      [{ p: "skipped", a: 0.0, b: 1.0 }],
        tui:          [{ p: "skipped", a: 0.0, b: 1.0 }],
      },
    },
  },
}

function nodeStateAt(spans, t) {
  if (!spans || spans.length === 0) return { phase: "idle", progress: 0 }
  let lastFinished = null
  for (const s of spans) {
    if (t >= s.a && t <= s.b) {
      const progress = s.b > s.a ? (t - s.a) / (s.b - s.a) : 1
      return { phase: s.p, progress }
    }
    if (t > s.b) lastFinished = s.p
  }
  if (lastFinished === "skipped") return { phase: "skipped", progress: 1 }
  if (lastFinished === "cached") return { phase: "done_cached", progress: 1 }
  if (lastFinished === "compile") return { phase: "done", progress: 1 }
  if (lastFinished === "resolve" || lastFinished === "fetch") return { phase: "waiting", progress: 1 }
  return { phase: "idle", progress: 0 }
}

const PHASE_COPY = {
  idle: "waiting for upstream phase",
  waiting: "resolved, queued behind barrier or deps",
  resolve: "reading registry metadata & solving features",
  fetch: "downloading & verifying crate archive",
  compile: "compiling with rustc",
  cached: "restoring from cache",
  done: "compiled & cached",
  done_cached: "restored from cache (0 compiles)",
  skipped: "untouched, not needed by codex-execpolicy",
}

function mountViz(root) {
  const canvas = root.querySelector("canvas[data-part='cargo-viz-canvas']")
  if (!canvas) return
  const ctx = canvas.getContext("2d")
  if (!ctx) return

  const reducedMotion = window.matchMedia("(prefers-reduced-motion: reduce)").matches

  const colors = {
    phosphor: rgbOf(root, "--demo-phosphor"),
    bright: rgbOf(root, "--demo-bright"),
    mid: rgbOf(root, "--demo-mid"),
    dim: rgbOf(root, "--demo-dim"),
    bg: rgbOf(root, "--noora-surface-background-primary"),
  }

  let mode = "struo"
  let scenario = "cold"
  let playing = !reducedMotion
  let t = reducedMotion ? 0.46 : 0.0
  let selectedId = null
  let hoveredId = null
  let visible = true
  let rafId = null
  let lastTs = null
  let width = 820
  let height = 360
  let nodeRects = []

  const modeBtns = Array.from(root.querySelectorAll("[data-viz-mode]"))
  const scenarioBtns = Array.from(root.querySelectorAll("[data-viz-scenario]"))
  const playBtn = root.querySelector("[data-viz-play]")
  const replayBtn = root.querySelector("[data-viz-replay]")
  const scrubber = root.querySelector("[data-viz-scrubber]")
  const statusEl = root.querySelector("[data-viz-status]")
  const statUnused = root.querySelector("[data-viz-stat='unused']")
  const statCompile = root.querySelector("[data-viz-stat='compile']")
  const statResolution = root.querySelector("[data-viz-stat='resolution']")

  function currentSchedule() {
    return SCHEDULES[mode][scenario]
  }

  function syncControls() {
    for (const b of modeBtns) {
      b.setAttribute("aria-pressed", String(b.dataset.vizMode === mode))
    }
    for (const b of scenarioBtns) {
      b.setAttribute("aria-pressed", String(b.dataset.vizScenario === scenario))
    }
    if (playBtn) {
      playBtn.textContent = playing ? "Pause" : "Play"
      playBtn.setAttribute("aria-pressed", String(playing))
    }
    const sched = currentSchedule()
    if (statUnused) statUnused.textContent = sched.stats.unused
    if (statCompile) statCompile.textContent = sched.stats.firstCompile
    if (statResolution) statResolution.textContent = sched.stats.resolution
    updateStatus()
  }

  function updateStatus() {
    if (!statusEl) return
    const sched = currentSchedule()
    const focusId = selectedId || hoveredId
    if (focusId) {
      const node = NODES.find(n => n.id === focusId)
      const st = nodeStateAt(sched.spans[focusId], t)
      statusEl.textContent = `${node.label} (${node.sub}) · ${PHASE_COPY[st.phase]}`
    } else {
      statusEl.textContent = sched.summary
    }
  }

  function resize() {
    const rect = canvas.getBoundingClientRect()
    if (!rect.width) return
    width = rect.width
    height = rect.height
    const dpr = Math.min(window.devicePixelRatio || 1, 3)
    canvas.width = Math.round(width * dpr)
    canvas.height = Math.round(height * dpr)
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0)
    draw()
  }

  function layout() {
    const topPad = currentSchedule().cacheRail ? 58 : 26
    const bottomPad = 24
    const usableH = height - topPad - bottomPad
    const boxW = Math.max(96, Math.min(138, width * 0.175))
    const boxH = Math.max(34, Math.min(44, usableH * 0.15))
    const padX = boxW * 0.56 + 10
    const usableW = Math.max(100, width - padX * 2)
    nodeRects = NODES.map(n => {
      const cx = padX + n.x * usableW
      const cy = topPad + n.y * usableH
      return { node: n, cx, cy, x: cx - boxW / 2, y: cy - boxH / 2, w: boxW, h: boxH }
    })
    return { topPad, usableH, boxW, boxH }
  }

  function drawRoundedRect(x, y, w, h, r) {
    ctx.beginPath()
    ctx.moveTo(x + r, y)
    ctx.arcTo(x + w, y, x + w, y + h, r)
    ctx.arcTo(x + w, y + h, x, y + h, r)
    ctx.arcTo(x, y + h, x, y, r)
    ctx.arcTo(x, y, x + w, y, r)
    ctx.closePath()
  }

  function draw() {
    const sched = currentSchedule()
    const { topPad } = layout()
    ctx.clearRect(0, 0, width, height)

    const byId = Object.fromEntries(nodeRects.map(r => [r.node.id, r]))
    const states = Object.fromEntries(NODES.map(n => [n.id, nodeStateAt(sched.spans[n.id], t)]))

    // Subtle divider separating active codex-execpolicy graph from unused sibling branch
    const divY = topPad + (height - topPad - 24) * 0.76
    ctx.save()
    ctx.strokeStyle = rgba(colors.dim, 0.25)
    ctx.setLineDash([4, 6])
    ctx.beginPath()
    ctx.moveTo(14, divY)
    ctx.lineTo(width - 14, divY)
    ctx.stroke()
    ctx.setLineDash([])
    ctx.fillStyle = rgba(colors.dim, 0.65)
    ctx.font = '10px "Geist Mono", monospace'
    ctx.textAlign = "left"
    ctx.fillText("UNUSED SIBLING BRANCH (codex-tui)", 16, divY + 13)
    ctx.restore()

    // Remote cache rail (in warm remote cache / leaf edit scenarios)
    const railY = 24
    if (sched.cacheRail) {
      ctx.save()
      ctx.strokeStyle = rgba(colors.bright, 0.45)
      ctx.lineWidth = 1
      ctx.beginPath()
      ctx.moveTo(16, railY)
      ctx.lineTo(width - 16, railY)
      ctx.stroke()
      ctx.fillStyle = rgba(colors.phosphor, 0.9)
      ctx.font = '10px "Geist Mono", monospace'
      ctx.textAlign = "left"
      ctx.fillText(scenario === "leaf" ? "LOCAL CACHE + SETTLED GRAPH" : "REMOTE CACHE (CAS + SETTLED GRAPH)", 18, railY - 7)

      // Pulsing rack markers on the rail
      for (let i = 0; i < 6; i++) {
        const rx = 280 + i * ((width - 310) / 5)
        if (rx > width - 24) break
        const pulse = 0.35 + 0.65 * Math.abs(Math.sin(t * Math.PI * 4 + i * 0.9))
        ctx.fillStyle = rgba(colors.phosphor, pulse * 0.85)
        ctx.fillRect(rx - 2, railY - 2, 4, 4)
      }

      // Arcs from cache rail to restoring nodes
      for (const r of nodeRects) {
        const st = states[r.node.id]
        if (st.phase === "cached" || st.phase === "done_cached") {
          const srcX = Math.max(40, Math.min(width - 40, r.cx - 24))
          const alpha = st.phase === "cached" ? 0.85 : 0.22
          ctx.strokeStyle = rgba(colors.bright, alpha)
          ctx.lineWidth = st.phase === "cached" ? 1.5 : 1
          ctx.setLineDash([3, 4])
          ctx.beginPath()
          ctx.moveTo(srcX, railY)
          ctx.quadraticCurveTo(srcX, (railY + r.y) * 0.5, r.cx, r.y)
          ctx.stroke()
          ctx.setLineDash([])
          if (st.phase === "cached") {
            const u = st.progress
            const px = (1 - u) * (1 - u) * srcX + 2 * (1 - u) * u * srcX + u * u * r.cx
            const py = (1 - u) * (1 - u) * railY + 2 * (1 - u) * u * ((railY + r.y) * 0.5) + u * u * r.y
            ctx.shadowColor = rgba(colors.phosphor, 0.9)
            ctx.shadowBlur = 8
            ctx.fillStyle = rgba(colors.phosphor, 1)
            ctx.beginPath()
            ctx.arc(px, py, 3, 0, Math.PI * 2)
            ctx.fill()
            ctx.shadowBlur = 0
          }
        }
      }
      ctx.restore()
    }

    // Dependency edges + streaming packets
    for (const [fromId, toId] of EDGES) {
      const a = byId[fromId]
      const b = byId[toId]
      const stA = states[fromId]
      const stB = states[toId]
      const unusedEdge = !a.node.active || !b.node.active
      const activeFlow = stA.phase === "done" || stA.phase === "done_cached" || stA.phase === "compile"

      ctx.save()
      ctx.beginPath()
      const sx = a.x + a.w
      const sy = a.cy
      const ex = b.x
      const ey = b.cy
      const mx = (sx + ex) * 0.5
      ctx.moveTo(sx, sy)
      ctx.bezierCurveTo(mx, sy, mx, ey, ex, ey)
      if (unusedEdge) {
        ctx.strokeStyle = stA.phase === "resolve" ? rgba(colors.mid, 0.5) : rgba(colors.dim, 0.16)
        ctx.setLineDash([3, 5])
      } else {
        ctx.strokeStyle = activeFlow ? rgba(colors.bright, 0.65) : rgba(colors.dim, 0.28)
      }
      ctx.lineWidth = activeFlow && !unusedEdge ? 1.5 : 1
      ctx.stroke()
      ctx.setLineDash([])

      // Moving phosphor pulse when upstream finishes or is pipelining into downstream
      if (!unusedEdge && (stB.phase === "compile" || (stA.phase === "compile" && stA.progress > 0.35))) {
        const u = (t * 2.8 + (fromId.length * 0.19)) % 1
        const omt = 1 - u
        const px = omt * omt * omt * sx + 3 * omt * omt * u * mx + 3 * omt * u * u * mx + u * u * u * ex
        const py = omt * omt * omt * sy + 3 * omt * omt * u * sy + 3 * omt * u * u * ey + u * u * u * ey
        ctx.shadowColor = rgba(colors.phosphor, 0.85)
        ctx.shadowBlur = 6
        ctx.fillStyle = rgba(colors.phosphor, 0.95)
        ctx.beginPath()
        ctx.arc(px, py, 2.3, 0, Math.PI * 2)
        ctx.fill()
        ctx.shadowBlur = 0
      }
      ctx.restore()
    }

    // Pre-build barrier wall in Bazel mode while active
    if (sched.barrier) {
      const barrierActive = t >= sched.barrier.a && t < sched.barrier.b
      const bx = (byId.libc.x + byId.libc.w + byId.serde_derive.x) * 0.5
      ctx.save()
      ctx.strokeStyle = barrierActive ? rgba(colors.phosphor, 0.9) : rgba(colors.dim, 0.22)
      ctx.lineWidth = barrierActive ? 2 : 1
      ctx.setLineDash(barrierActive ? [6, 4] : [2, 6])
      ctx.beginPath()
      ctx.moveTo(bx, topPad - 6)
      ctx.lineTo(bx, height - 14)
      ctx.stroke()
      ctx.setLineDash([])

      ctx.fillStyle = barrierActive ? rgba(colors.phosphor, 0.95) : rgba(colors.dim, 0.45)
      ctx.font = '10px "Geist Mono", monospace'
      ctx.textAlign = "center"
      const statusTxt = barrierActive ? `${sched.barrier.label} · BLOCKING` : `${sched.barrier.label} · CLEARED`
      ctx.fillText(statusTxt, Math.min(width - 170, Math.max(170, bx + 42)), topPad - 10)
      ctx.restore()
    }

    // Draw nodes
    for (const r of nodeRects) {
      const st = states[r.node.id]
      const focused = r.node.id === selectedId || r.node.id === hoveredId
      ctx.save()

      let fill = rgba(colors.bg, 0.92)
      let stroke = rgba(colors.dim, 0.35)
      let textColor = rgba(colors.dim, 0.72)
      let subColor = rgba(colors.dim, 0.48)

      if (st.phase === "skipped") {
        stroke = rgba(colors.dim, 0.18)
        textColor = rgba(colors.dim, 0.36)
        subColor = rgba(colors.dim, 0.26)
      } else if (st.phase === "resolve") {
        fill = rgba(colors.dim, 0.14)
        stroke = rgba(colors.mid, 0.85)
        textColor = rgba(colors.bright, 0.95)
        subColor = rgba(colors.mid, 0.75)
      } else if (st.phase === "fetch") {
        fill = rgba(colors.dim, 0.2)
        stroke = rgba(colors.bright, 0.9)
        textColor = rgba(colors.phosphor, 0.95)
        subColor = rgba(colors.bright, 0.8)
      } else if (st.phase === "compile") {
        fill = rgba(colors.dim, 0.28)
        stroke = rgba(colors.phosphor, 1)
        textColor = rgba(colors.phosphor, 1)
        subColor = rgba(colors.bright, 0.9)
        ctx.shadowColor = rgba(colors.dim, 0.55)
        ctx.shadowBlur = 12
      } else if (st.phase === "cached") {
        fill = rgba(colors.bright, 0.22)
        stroke = rgba(colors.phosphor, 0.95)
        textColor = rgba(colors.phosphor, 1)
        subColor = rgba(colors.bright, 0.85)
        ctx.shadowColor = rgba(colors.phosphor, 0.5)
        ctx.shadowBlur = 10
      } else if (st.phase === "done" || st.phase === "done_cached") {
        fill = rgba(colors.dim, 0.12)
        stroke = rgba(colors.bright, 0.72)
        textColor = rgba(colors.bright, 0.95)
        subColor = rgba(colors.mid, 0.65)
      }

      if (focused) {
        stroke = rgba(colors.phosphor, 1)
      }

      drawRoundedRect(r.x, r.y, r.w, r.h, 4)
      ctx.fillStyle = fill
      ctx.fill()
      ctx.shadowBlur = 0
      ctx.lineWidth = focused ? 1.75 : 1
      if (st.phase === "skipped" || st.phase === "resolve") {
        ctx.setLineDash([3, 3])
      }
      ctx.strokeStyle = stroke
      ctx.stroke()
      ctx.setLineDash([])

      // Progress bar along the bottom edge of the node during active work
      if (st.phase === "resolve" || st.phase === "fetch" || st.phase === "compile" || st.phase === "cached") {
        const bw = Math.max(2, (r.w - 4) * st.progress)
        ctx.fillStyle = st.phase === "compile" || st.phase === "cached" ? rgba(colors.phosphor, 0.95) : rgba(colors.bright, 0.8)
        ctx.fillRect(r.x + 2, r.y + r.h - 3.5, bw, 2)
      }

      // Label + sub-caption
      ctx.fillStyle = textColor
      ctx.font = '600 11px "Geist Mono", monospace'
      ctx.textAlign = "center"
      ctx.fillText(r.node.label, r.cx, r.y + r.h * 0.44)

      const tag =
        st.phase === "compile" ? "rustc"
        : st.phase === "fetch" ? "downloading"
        : st.phase === "resolve" ? "resolving"
        : st.phase === "cached" ? "cache hit"
        : st.phase === "done_cached" ? "cached"
        : st.phase === "done" ? "built"
        : st.phase === "skipped" ? "skipped"
        : r.node.sub
      ctx.fillStyle = subColor
      ctx.font = '10px "Geist Mono", monospace'
      ctx.fillText(tag, r.cx, r.y + r.h * 0.78)
      ctx.restore()
    }

    if (scrubber) {
      scrubber.value = String(Math.round(t * 1000))
    }
    updateStatus()
  }

  function tick(ts) {
    if (!playing || !visible) {
      rafId = null
      lastTs = null
      return
    }
    if (lastTs == null) lastTs = ts
    const dt = Math.min(0.05, (ts - lastTs) / 1000)
    lastTs = ts
    const sched = currentSchedule()
    t += dt / sched.duration
    if (t > 1.08) t = 0
    draw()
    rafId = requestAnimationFrame(tick)
  }

  function ensureLoop() {
    if (playing && visible && rafId == null) {
      lastTs = null
      rafId = requestAnimationFrame(tick)
    }
  }

  for (const b of modeBtns) {
    b.addEventListener("click", () => {
      mode = b.dataset.vizMode
      t = reducedMotion ? 0.46 : 0
      syncControls()
      draw()
      ensureLoop()
    })
  }

  for (const b of scenarioBtns) {
    b.addEventListener("click", () => {
      scenario = b.dataset.vizScenario
      t = reducedMotion ? 0.46 : 0
      syncControls()
      draw()
      ensureLoop()
    })
  }

  if (playBtn) {
    playBtn.addEventListener("click", () => {
      playing = !playing
      syncControls()
      ensureLoop()
    })
  }

  if (replayBtn) {
    replayBtn.addEventListener("click", () => {
      t = 0
      playing = true
      syncControls()
      draw()
      ensureLoop()
    })
  }

  if (scrubber) {
    scrubber.addEventListener("input", () => {
      playing = false
      t = Number(scrubber.value) / 1000
      syncControls()
      draw()
    })
  }

  function hitTest(ev) {
    const rect = canvas.getBoundingClientRect()
    const x = ev.clientX - rect.left
    const y = ev.clientY - rect.top
    for (const r of nodeRects) {
      if (x >= r.x && x <= r.x + r.w && y >= r.y && y <= r.y + r.h) {
        return r.node.id
      }
    }
    return null
  }

  canvas.addEventListener("pointermove", ev => {
    const id = hitTest(ev)
    if (id !== hoveredId) {
      hoveredId = id
      canvas.style.cursor = id ? "pointer" : "default"
      draw()
    }
  })

  canvas.addEventListener("pointerleave", () => {
    if (hoveredId) {
      hoveredId = null
      draw()
    }
  })

  canvas.addEventListener("click", ev => {
    const id = hitTest(ev)
    selectedId = id === selectedId ? null : id
    draw()
  })

  const ro = new ResizeObserver(resize)
  ro.observe(canvas)

  const io = new IntersectionObserver(
    entries => {
      visible = entries.some(e => e.isIntersecting)
      if (visible) ensureLoop()
    },
    { threshold: 0.1 },
  )
  io.observe(root)

  syncControls()
  resize()
  ensureLoop()
}

export function setupCargoGraphViz(container = document) {
  for (const el of container.querySelectorAll("[data-viz='cargo-graph']")) {
    if (el.dataset.vizMounted) continue
    el.dataset.vizMounted = "true"
    mountViz(el)
  }
}
