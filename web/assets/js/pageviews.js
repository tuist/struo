// Counts the pages people view on struo.run: after a page renders, it sends
// the page URL and `document.referrer` to tuist.dev, which keeps the site,
// path, referring site and campaign alongside tuist.dev's own pageviews. No
// cookie, storage or identifier is used, so views and visits are counted,
// never unique people. Only struo.run itself reports, so local, preview and
// self-built copies of the site do not.

const ENDPOINT = "https://tuist.dev/api/marketing/pageviews"

export function initPageviews(win = window) {
  // Automated browsers say so; they are not readers.
  if (win.location.hostname !== "struo.run" || win.navigator.webdriver) return false

  const send = (url, referrer) => {
    // A string body goes as text/plain, which needs no CORS preflight.
    const body = JSON.stringify({u: url, r: referrer || ""})
    if (win.navigator.sendBeacon?.(ENDPOINT, body)) return
    win.fetch?.(ENDPOINT, {method: "POST", body, keepalive: true, credentials: "omit", mode: "no-cors"}).catch(() => {})
  }

  const start = () => {
    let current = win.location.href
    send(current, win.document.referrer)

    // LiveView navigation does not reload the document. Patches that only
    // change the query or the hash stay on the same page and are not views.
    win.addEventListener("phx:navigate", () => {
      const next = win.location.href
      if (new URL(next).pathname === new URL(current).pathname) return
      send(next, current)
      current = next
    })
  }

  // A prerendered page the visitor never opens is not a view: count it when
  // it is activated.
  if (win.document.prerendering) {
    win.document.addEventListener("prerenderingchange", start, {once: true})
  } else {
    start()
  }

  return true
}
