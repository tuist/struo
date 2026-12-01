// The globe in the productivity guide's "A cache is a network problem" entry:
// land as phosphor dots on a slowly turning sphere, the cache next to CI in
// US East, and requests from Berlin and Tokyo crossing to it. A packet takes
// longer on the longer route, in proportion to the round trips in the figure.
// Dragging turns the globe. Under reduced motion it holds one frame.
import {LAND_BITS, LAND_POINTS} from "./globe_land.js"

const DEG = Math.PI / 180
const CACHE = {name: "CI + cache", lon: -77.5, lat: 39}
const ROUTES = [
  {name: "Berlin", lon: 13.4, lat: 52.5, trip: 1.8},
  {name: "Tokyo", lon: 139.7, lat: 35.7, trip: 3},
]
const ARC_SAMPLES = 72
const PACKETS = 3
const SPIN_SPEED = 0.1
const ALPHAS = [0.28, 0.48, 0.72, 1]

const toXYZ = (lon, lat) => [
  Math.cos(lat * DEG) * Math.sin(lon * DEG),
  Math.sin(lat * DEG),
  Math.cos(lat * DEG) * Math.cos(lon * DEG),
]

let sphere = null
function sphereDots() {
  if (sphere) return sphere
  const bits = Uint8Array.from(atob(LAND_BITS), c => c.charCodeAt(0))
  const golden = Math.PI * (3 - Math.sqrt(5))
  const land = []
  const sea = []
  for (let i = 0; i < LAND_POINTS; i++) {
    const y = 1 - (2 * (i + 0.5)) / LAND_POINTS
    const r = Math.sqrt(1 - y * y)
    const lon = i * golden
    const point = [r * Math.sin(lon), y, r * Math.cos(lon)]
    if (bits[i >> 3] & (1 << (i & 7))) land.push(...point)
    else if (i % 9 === 0) sea.push(...point)
  }
  sphere = {land: Float32Array.from(land), sea: Float32Array.from(sea)}
  return sphere
}

// A great-circle path from a to b, lifted off the surface in the middle.
function arcPath(a, b) {
  const d = Math.acos(Math.min(1, a[0] * b[0] + a[1] * b[1] + a[2] * b[2]))
  const lift = 0.04 + (0.16 * d) / Math.PI
  const path = []
  for (let i = 0; i <= ARC_SAMPLES; i++) {
    const t = i / ARC_SAMPLES
    const k1 = Math.sin((1 - t) * d) / Math.sin(d)
    const k2 = Math.sin(t * d) / Math.sin(d)
    const h = 1 + lift * Math.sin(Math.PI * t)
    path.push([0, 1, 2].map(axis => (a[axis] * k1 + b[axis] * k2) * h))
  }
  return path
}

function rgbOf(host, color) {
  const probe = document.createElement("span")
  probe.style.color = color
  host.appendChild(probe)
  const resolved = getComputedStyle(probe).color
  probe.remove()
  const ctx = document.createElement("canvas").getContext("2d", {willReadFrequently: true})
  ctx.fillStyle = resolved
  ctx.fillRect(0, 0, 1, 1)
  const [r, g, b] = ctx.getImageData(0, 0, 1, 1).data
  return alpha => `rgb(${r} ${g} ${b} / ${alpha})`
}

export function setupGuideGlobe(root) {
  const host = root.querySelector('[data-part="guide-globe"]')
  if (!host) return

  const canvas = host.querySelector("canvas")
  const ctx = canvas.getContext("2d")
  const reduced = window.matchMedia("(prefers-reduced-motion: reduce)").matches
  const {land, sea} = sphereDots()
  const cache = toXYZ(CACHE.lon, CACHE.lat)
  const routes = ROUTES.map(route => ({...route, at: toXYZ(route.lon, route.lat)}))
  routes.forEach(route => (route.path = arcPath(route.at, cache)))

  const colors = {
    dot: rgbOf(host, "var(--demo-dim)"),
    mid: rgbOf(host, "var(--demo-mid)"),
    bright: rgbOf(host, "var(--demo-bright)"),
    phosphor: rgbOf(host, "var(--demo-phosphor)"),
    line: rgbOf(host, "var(--demo-line)"),
  }
  const font = getComputedStyle(host).fontFamily

  let width = 0
  let height = 0
  let spin = 30 * DEG
  let tilt = 0.38
  let time = 0
  let frame = null
  let last = 0
  let dragging = false

  const draw = () => {
    const cs = Math.cos(spin)
    const ss = Math.sin(spin)
    const ct = Math.cos(tilt)
    const st = Math.sin(tilt)
    // Only the northern half shows, where every site and route is: the center
    // sits on the bottom edge, with room above the rim for the arcs.
    const radius = Math.min(width * 0.46, height * 0.84)
    const cx = width / 2
    const cy = height
    const project = (x, y, z) => {
      const x1 = x * cs + z * ss
      const z1 = -x * ss + z * cs
      const y2 = y * ct - z1 * st
      const z2 = y * st + z1 * ct
      return [cx + x1 * radius, cy - y2 * radius, z2, x1 * x1 + y2 * y2 > 1]
    }
    const visible = p => p[2] > 0 || p[3]

    ctx.clearRect(0, 0, width, height)

    const glow = ctx.createRadialGradient(cx, cy, radius * 0.6, cx, cy, radius * 1.25)
    glow.addColorStop(0, colors.dot(0.06))
    glow.addColorStop(1, colors.dot(0))
    ctx.fillStyle = glow
    ctx.fillRect(0, 0, width, height)
    ctx.beginPath()
    ctx.arc(cx, cy, radius, 0, Math.PI * 2)
    ctx.strokeStyle = colors.line(0.6)
    ctx.lineWidth = 1
    ctx.stroke()

    ctx.fillStyle = colors.dot(0.14)
    for (let i = 0; i < sea.length; i += 3) {
      const [x, y, z] = project(sea[i], sea[i + 1], sea[i + 2])
      if (z > 0) ctx.fillRect(x, y, 1, 1)
    }

    const levels = ALPHAS.map(() => new Path2D())
    const size = Math.min(2, Math.max(0.8, radius * 0.009))
    for (let i = 0; i < land.length; i += 3) {
      const [x, y, z] = project(land[i], land[i + 1], land[i + 2])
      if (z <= 0) continue
      levels[Math.min(ALPHAS.length - 1, Math.floor(z * ALPHAS.length))].rect(
        x - size / 2,
        y - size / 2,
        size,
        size,
      )
    }
    levels.forEach((path, level) => {
      ctx.fillStyle = colors.dot(ALPHAS[level])
      ctx.fill(path)
    })

    ctx.lineWidth = 1.5
    ctx.lineCap = "round"
    for (const route of routes) {
      const points = route.path.map(p => project(...p))
      ctx.strokeStyle = colors.mid(0.55)
      ctx.setLineDash([4, 6])
      ctx.beginPath()
      for (let i = 1; i < points.length; i++) {
        if (!visible(points[i - 1]) || !visible(points[i])) continue
        ctx.moveTo(points[i - 1][0], points[i - 1][1])
        ctx.lineTo(points[i][0], points[i][1])
      }
      ctx.stroke()
      ctx.setLineDash([])

      if (reduced) continue
      ctx.shadowColor = colors.bright(0.9)
      ctx.shadowBlur = 8
      for (let k = 0; k < PACKETS; k++) {
        const u = (time / route.trip + k / PACKETS) % 1
        const head = Math.round(u * ARC_SAMPLES)
        for (let tail = 0; tail < 8 && head - tail >= 0; tail++) {
          const p = points[head - tail]
          if (!visible(p)) continue
          ctx.fillStyle = colors.phosphor(1 - tail / 8)
          ctx.beginPath()
          ctx.arc(p[0], p[1], tail === 0 ? 2.4 : 1.4, 0, Math.PI * 2)
          ctx.fill()
        }
      }
      ctx.shadowBlur = 0
    }

    ctx.font = `12px ${font}`
    ctx.textBaseline = "middle"
    const marker = (at, name, isCache) => {
      const [x, y, z] = project(...at)
      if (z <= 0) return
      const fade = Math.min(1, z * 4)
      if (isCache && !reduced) {
        const pulse = (time % 2) / 2
        ctx.strokeStyle = colors.bright((1 - pulse) * 0.8 * fade)
        ctx.beginPath()
        ctx.arc(x, y, 5 + pulse * 16, 0, Math.PI * 2)
        ctx.stroke()
      }
      ctx.shadowColor = colors.bright(0.9)
      ctx.shadowBlur = 10
      ctx.fillStyle = (isCache ? colors.phosphor : colors.bright)(fade)
      ctx.beginPath()
      ctx.arc(x, y, isCache ? 4.5 : 3.5, 0, Math.PI * 2)
      ctx.fill()
      ctx.shadowBlur = 0
      ctx.fillStyle = colors.bright(fade)
      ctx.fillText(name, x + 10, y)
    }
    marker(cache, CACHE.name, true)
    routes.forEach(route => marker(route.at, route.name, false))
  }

  const tick = now => {
    frame = requestAnimationFrame(tick)
    const dt = Math.min((now - last) / 1000, 0.1)
    last = now
    time += dt
    if (!dragging) spin += SPIN_SPEED * dt
    draw()
  }
  const start = () => {
    if (reduced || frame !== null) return
    last = performance.now()
    frame = requestAnimationFrame(tick)
  }
  const stop = () => {
    if (frame !== null) cancelAnimationFrame(frame)
    frame = null
  }

  new ResizeObserver(() => {
    const rect = host.getBoundingClientRect()
    const dpr = Math.min(window.devicePixelRatio || 1, 3)
    width = rect.width
    height = rect.height
    canvas.width = Math.round(width * dpr)
    canvas.height = Math.round(height * dpr)
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0)
    draw()
  }).observe(host)

  new IntersectionObserver(([entry]) => (entry.isIntersecting ? start() : stop())).observe(host)

  let lastX = 0
  let lastY = 0
  canvas.addEventListener("pointerdown", event => {
    dragging = true
    lastX = event.clientX
    lastY = event.clientY
    canvas.setPointerCapture(event.pointerId)
  })
  canvas.addEventListener("pointermove", event => {
    if (!dragging) return
    const scale = 3 / Math.min(width, height)
    spin += (event.clientX - lastX) * scale
    tilt = Math.max(0.1, Math.min(0.9, tilt + (event.clientY - lastY) * scale))
    lastX = event.clientX
    lastY = event.clientY
    if (frame === null) draw()
  })
  const release = () => (dragging = false)
  canvas.addEventListener("pointerup", release)
  canvas.addEventListener("pointercancel", release)
}
