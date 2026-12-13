// If you want to use Phoenix channels, run `mix help phx.gen.channel`
// to get started and then uncomment the line below.
// import "./user_socket.js"

// You can include dependencies in two ways.
//
// The simplest option is to put them in assets/vendor and
// import them using relative paths:
//
//     import "../vendor/some-package.js"
//
// Alternatively, you can `npm install some-package --prefix assets` and import
// them using a path starting with the package name:
//
//     import "some-package"
//
// If you have dependencies that try to import CSS, esbuild will generate a separate `app.css` file.
// To load it, simply add a second `<link>` to your `root.html.heex` file.

// Include phoenix_html to handle method=PUT/DELETE in forms and buttons.
import "phoenix_html"
// Establish Phoenix Socket and LiveView configuration.
import {Socket} from "phoenix"
import {LiveSocket} from "phoenix_live_view"
import {hooks as colocatedHooks} from "phoenix-colocated/struo_site"
import topbar from "../vendor/topbar"
import {setupCodeCopy} from "../docs/shared/hooks/code-copy.js"
import {initCampaignLinks} from "./campaign_links.js"
import {setupCacheCalculator} from "./cache_calculator.js"
import {setupCacheDemo} from "./cache_demo/index.js"
import {setupCargoGraphViz} from "./cargo_graph_viz.js"
import {setupGuideGlobe} from "./guide_globe.js"
import {setupGuideShelf} from "./guide_shelf.js"
import {setupHeroCrt} from "./hero_crt/index.js"
import {setupLanguageKeys} from "./language_keys.js"
import {setupMobileMenu} from "./mobile_menu.js"
import {initPageviews} from "./pageviews.js"
import {setupPromptCard} from "./prompt_card.js"

const csrfToken = document.querySelector("meta[name='csrf-token']").getAttribute("content")
const liveSocket = new LiveSocket("/live", Socket, {
  longPollFallbackMs: 2500,
  params: {_csrf_token: csrfToken},
  hooks: {...colocatedHooks},
})

// Show progress bar on live navigation and form submits
topbar.config({barColors: {0: "#29d"}, shadowColor: "rgba(0, 0, 0, .3)"})
window.addEventListener("phx:page-loading-start", _info => topbar.show(300))
window.addEventListener("phx:page-loading-stop", _info => topbar.hide())

// LiveView reloads a page that the back button restores from the browser's
// cache, so that no LiveView resumes with stale state. These pages hold no
// LiveView, and a reloading page ignores clicks until its script has run
// again, so a restored page is kept as it is. This listener is added before
// LiveView's, which is how it gets to stop it.
window.addEventListener("pageshow", event => {
  if(event.persisted){ event.stopImmediatePropagation() }
}, true)

// connect if there are any LiveViews on the page
liveSocket.connect()
initCampaignLinks()
initPageviews()

// expose liveSocket on window for web console debug logs and latency simulation:
// >> liveSocket.enableDebug()
// >> liveSocket.enableLatencySim(1000)  // enabled for duration of browser session
// >> liveSocket.disableLatencySim()
window.liveSocket = liveSocket

setupCodeCopy(document)
setupHeroCrt(document)
setupCacheDemo(document)
setupCacheCalculator(document)
setupCargoGraphViz(document)
setupGuideGlobe(document)
setupGuideShelf(document)
setupLanguageKeys(document)
setupMobileMenu(document)
setupPromptCard(document)

// The lines below enable quality of life phoenix_live_reload
// development features:
//
//     1. stream server logs to the browser console
//     2. click on elements to jump to their definitions in your code editor
//
if (process.env.NODE_ENV === "development") {
  window.addEventListener("phx:live_reload:attached", ({detail: reloader}) => {
    // Enable server log streaming to client.
    // Disable with reloader.disableServerLogs()
    reloader.enableServerLogs()

    // Open configured PLUG_EDITOR at file:line of the clicked element's HEEx component
    //
    //   * click with "c" key pressed to open at caller location
    //   * click with "d" key pressed to open at function component definition location
    let keyDown
    window.addEventListener("keydown", e => keyDown = e.key)
    window.addEventListener("keyup", _e => keyDown = null)
    window.addEventListener("click", e => {
      if(keyDown === "c"){
        e.preventDefault()
        e.stopImmediatePropagation()
        reloader.openEditorAtCaller(e.target)
      } else if(keyDown === "d"){
        e.preventDefault()
        e.stopImmediatePropagation()
        reloader.openEditorAtDef(e.target)
      }
    }, true)

    window.liveReloader = reloader
  })
}
