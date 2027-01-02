# Cache race

A video of first builds after a fresh clone: a tool without a cache, the same
tool with the caches people use, and Struo with a filled remote cache. Rendering,
design and approval rules are in [`../AGENTS.md`](../AGENTS.md), and the series'
tone in [`../head-start/AGENTS.md`](../head-start/AGENTS.md).

Use it for runs made with `benchmarks/head-start/laravel/bench.py` and
summarized by its `report.py`.

## Fill in the card

Copy `laravel-rust.json` to `<project>.json`:

| Field | Value |
| --- | --- |
| `results` | the run's directory, whose JSON files supply the race times. With a list, `file` names a later directory's file as `DIRECTORY/FILE` |
| `struo` | the Struo binary's name in the run |
| `scenes` | one race each: `file` and `edit` pick the cases, `lanes` the tools. `note` appears when the slowest build ends |
| `end` | closing invitation: a `title` and a few `lines` |
| `poster` | the second shown in the still image |
| `video` | replay `speed`, seconds to `hold` each finished race, seconds for the `end` and `fps` |

## Keep it short and fair

- Use few words and normal capitals. Explain the setup and limits on the benchmark's page, and link that page in the post.
- Show the strongest measured cache setup of the other tool beside the tool without a cache.
- Say in every scene that caches start filled, and keep the version and the simulated connection in the footer.
- Show the next edit in the same scene as the first build, and include a case Struo loses when the run has one.
- Use published releases, or label the build as unpublished.
