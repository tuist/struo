// The "is your CI cache worth it" calculator on the productivity page. A hit
// downloads the cache; a miss rebuilds and uploads it again.
export function setupCacheCalculator(root) {
  const calculator = root.querySelector("#cache-calculator")
  if (!calculator) return

  const input = name => calculator.querySelector(`input[name="${name}"]`)
  const output = name => calculator.querySelector(`output[data-for="${name}"]`)
  const presets = calculator.querySelectorAll('[data-part="calc-preset"]')

  const seconds = value =>
    value >= 60 ? `${Math.floor(value / 60)}m ${Math.round(value % 60)}s` : `${Math.round(value)}s`
  const megabytes = value => (value >= 1000 ? `${(value / 1000).toFixed(1)} GB` : `${value} MB`)

  const render = () => {
    const size = Number(input("size").value)
    const throughput = Number(input("throughput").value)
    const rebuild = Number(input("rebuild").value)
    const hit = Number(input("hit").value) / 100

    const transfer = size / throughput
    const withCache = hit * transfer + (1 - hit) * (rebuild + transfer)
    const longest = Math.max(rebuild, withCache)

    output("size").value = megabytes(size)
    output("throughput").value = `${throughput} MB/s`
    output("rebuild").value = seconds(rebuild)
    output("hit").value = `${Math.round(hit * 100)}%`
    output("without").value = seconds(rebuild)
    output("with").value = seconds(withCache)

    calculator.querySelector('[data-kind="without"] > span').style.width = `${(rebuild / longest) * 100}%`
    calculator.querySelector('[data-kind="with"] > span').style.width = `${(withCache / longest) * 100}%`

    const difference = rebuild - withCache
    const verdict = calculator.querySelector('[data-part="calc-verdict"]')
    verdict.dataset.state = difference > 0 ? "saves" : "costs"
    verdict.textContent =
      difference > 0
        ? `The cache saves about ${seconds(difference)} per job.`
        : `The cache costs about ${seconds(-difference)} per job. Skipping it would be faster.`

    presets.forEach(preset =>
      preset.setAttribute("aria-pressed", String(Number(preset.dataset.throughput) === throughput)),
    )
  }

  presets.forEach(preset =>
    preset.addEventListener("click", () => {
      input("throughput").value = preset.dataset.throughput
      render()
    }),
  )
  calculator.addEventListener("input", render)
  render()
}
