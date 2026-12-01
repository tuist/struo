// The arrow buttons that page the productivity guide's book shelf sideways.
// The shelf scrolls natively; the buttons are for mice without a sideways wheel.
export function setupGuideShelf(root) {
  const shelf = root.querySelector('[data-part="guide-shelf"]')
  if (!shelf) return

  const list = shelf.querySelector("ol")
  const buttons = shelf.querySelectorAll("[data-direction]")

  const update = () => {
    const end = list.scrollWidth - list.clientWidth - 1
    shelf.toggleAttribute("data-scrollable", end > 0)
    buttons.forEach(button => {
      button.disabled = button.dataset.direction < 0 ? list.scrollLeft <= 0 : list.scrollLeft >= end
    })
  }

  buttons.forEach(button =>
    button.addEventListener("click", () =>
      list.scrollBy({left: Number(button.dataset.direction) * list.clientWidth * 0.75, behavior: "smooth"}),
    ),
  )
  list.addEventListener("scroll", update, {passive: true})
  window.addEventListener("resize", update)
  update()
}
