// Schematic of resolution, downloads, and compilation in Struo's graph.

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

const NODES = [
  { id: "base", label: "base", sub: "registry", x: 0.11, y: 0.24, active: true },
  { id: "codec", label: "codec", sub: "registry", x: 0.11, y: 0.44, active: true },
  { id: "syntax", label: "syntax", sub: "registry", x: 0.11, y: 0.64, active: true },
  { id: "derive", label: "derive", sub: "proc-macro", x: 0.38, y: 0.34, active: true },
  { id: "parser", label: "parser", sub: "registry", x: 0.38, y: 0.64, active: true },
  { id: "library", label: "library", sub: "workspace", x: 0.65, y: 0.44, active: true },
  { id: "app", label: "app", sub: "binary", x: 0.89, y: 0.44, active: true },
  { id: "unused_a", label: "unused-a", sub: "registry", x: 0.11, y: 0.88, active: false },
  { id: "unused_b", label: "unused-b", sub: "registry", x: 0.38, y: 0.88, active: false },
  { id: "other", label: "other-tool", sub: "workspace", x: 0.65, y: 0.88, active: false },
]

const EDGES = [
  ["base", "derive"],
  ["codec", "derive"],
  ["codec", "library"],
  ["derive", "library"],
  ["syntax", "parser"],
  ["parser", "library"],
  ["library", "app"],
  ["unused_a", "other"],
  ["unused_b", "other"],
]

const SCHEDULES = {
  struo: {
    duration: 4.5,
    spans: {
      base:    [{ p: "resolve", a: 0.02, b: 0.08 }, { p: "fetch", a: 0.08, b: 0.15 }, { p: "compile", a: 0.17, b: 0.30 }],
      codec:   [{ p: "resolve", a: 0.02, b: 0.09 }, { p: "fetch", a: 0.09, b: 0.19 }, { p: "compile", a: 0.19, b: 0.34 }],
      syntax:  [{ p: "resolve", a: 0.04, b: 0.12 }, { p: "fetch", a: 0.12, b: 0.25 }, { p: "compile", a: 0.25, b: 0.56 }],
      derive:  [{ p: "resolve", a: 0.08, b: 0.14 }, { p: "fetch", a: 0.14, b: 0.22 }, { p: "compile", a: 0.35, b: 0.44 }],
      parser:  [{ p: "resolve", a: 0.10, b: 0.16 }, { p: "fetch", a: 0.16, b: 0.26 }, { p: "compile", a: 0.57, b: 0.70 }],
      library: [{ p: "compile", a: 0.71, b: 0.83 }],
      app:     [{ p: "compile", a: 0.84, b: 0.98 }],
      unused_a: [{ p: "skipped", a: 0.0, b: 1.0 }],
      unused_b: [{ p: "skipped", a: 0.0, b: 1.0 }],
      other:    [{ p: "skipped", a: 0.0, b: 1.0 }],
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
  if (lastFinished === "compile") return { phase: "done", progress: 1 }
  if (lastFinished === "resolve" || lastFinished === "fetch") return { phase: "waiting", progress: 1 }
  return { phase: "idle", progress: 0 }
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

  let playing = !reducedMotion
  let t = reducedMotion ? 0.3 : 0.0
  let visible = true
  let rafId = null
  let lastTs = null
  let width = 820
  let height = 350
  let nodeRects = []

  function currentSchedule() {
    return SCHEDULES.struo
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
    const topPad = 26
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
    return { topPad }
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

    const divY = topPad + (height - topPad - 24) * 0.76
    ctx.save()
    ctx.strokeStyle = rgba(colors.dim, 0.25)
    ctx.setLineDash([4, 6])
    ctx.beginPath()
    ctx.moveTo(14, divY)
    ctx.lineTo(width - 14, divY)
    ctx.stroke()
    ctx.setLineDash([])
    ctx.fillStyle = rgba(colors.mid, 0.9)
    ctx.font = '10px "Geist Mono", monospace'
    ctx.textAlign = "left"
    ctx.fillText("UNUSED BRANCH", 16, divY + 13)
    ctx.restore()

    for (const [fromId, toId] of EDGES) {
      const a = byId[fromId]
      const b = byId[toId]
      const stA = states[fromId]
      const stB = states[toId]
      const unusedEdge = !a.node.active || !b.node.active
      const activeFlow = stA.phase === "done" || stA.phase === "compile"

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

    for (const r of nodeRects) {
      const st = states[r.node.id]
      ctx.save()

      let fill = rgba(colors.bg, 0.92)
      let stroke = rgba(colors.dim, 0.35)
      let textColor = rgba(colors.bright, 0.85)
      let subColor = rgba(colors.mid, 0.85)

      if (st.phase === "skipped") {
        stroke = rgba(colors.dim, 0.18)
        textColor = rgba(colors.mid, 0.8)
        subColor = rgba(colors.mid, 0.75)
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
      } else if (st.phase === "done") {
        fill = rgba(colors.dim, 0.12)
        stroke = rgba(colors.bright, 0.72)
        textColor = rgba(colors.bright, 0.95)
        subColor = rgba(colors.mid, 0.65)
      }

      drawRoundedRect(r.x, r.y, r.w, r.h, 4)
      ctx.fillStyle = fill
      ctx.fill()
      ctx.shadowBlur = 0
      ctx.lineWidth = 1
      if (st.phase === "skipped" || st.phase === "resolve") {
        ctx.setLineDash([3, 3])
      }
      ctx.strokeStyle = stroke
      ctx.stroke()
      ctx.setLineDash([])

      if (st.phase === "resolve" || st.phase === "fetch" || st.phase === "compile") {
        const bw = Math.max(2, (r.w - 4) * st.progress)
        ctx.fillStyle = st.phase === "compile" ? rgba(colors.phosphor, 0.95) : rgba(colors.bright, 0.8)
        ctx.fillRect(r.x + 2, r.y + r.h - 3.5, bw, 2)
      }

      ctx.fillStyle = textColor
      ctx.font = '600 11px "Geist Mono", monospace'
      ctx.textAlign = "center"
      ctx.fillText(r.node.label, r.cx, r.y + r.h * 0.44)

      const tag =
        st.phase === "compile" ? "rustc"
        : st.phase === "fetch" ? "downloading"
        : st.phase === "resolve" ? "resolving"
        : st.phase === "done" ? "built"
        : st.phase === "skipped" ? "skipped"
        : r.node.sub
      ctx.fillStyle = subColor
      ctx.font = '10px "Geist Mono", monospace'
      ctx.fillText(tag, r.cx, r.y + r.h * 0.78)
      ctx.restore()
    }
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
    if (t >= 1) {
      t = 1
      playing = false
    }
    draw()
    rafId = playing ? requestAnimationFrame(tick) : null
  }

  function ensureLoop() {
    if (playing && visible && rafId == null) {
      lastTs = null
      rafId = requestAnimationFrame(tick)
    }
  }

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
