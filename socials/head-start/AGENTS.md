# Head Start card

The card for the Head Start benchmark series: a well-known open source project
built with its own tool and with Struo. It is a 16:9 video for X and the Struo
LinkedIn page, with its last frame as a still. It draws the project's real
target graph and replays measured builds on it. Then it shows how often recent
commits invalidate each part of the graph, and ends on build time by distance
to the cache. Rendering, design and approval rules are in
[`../AGENTS.md`](../AGENTS.md); the method is in
[`benchmarks/head-start/AGENTS.md`](../../benchmarks/head-start/AGENTS.md).

## The series

The name says what Struo gives a project's contributors and CI: a head start
on every fresh checkout. Keep that tone everywhere. The project is the guest:
name it with respect, credit its maintainers, and never say or imply that it
or its build tool is slow. Say "struo restores what didn't change", not
"cargo wastes time".

## 1. Fill in the card

The card reads every number from the benchmark's committed `results/`, so a
project needs a full Head Start run first. Copy `helix.json` to
`<project>.json`:

| Field | Value |
| --- | --- |
| `project`, `subtitle` | the project's name as it writes it, and what was built in one short line |
| `results` | the results directory, relative to the repository root |
| `logo`, `logo_mode` | a logo URL pinned to a commit, from the project's own repository and license; `color` or `mono`. Don't commit it |
| `names` | short display names for target IDs that the card labels |
| `scenes` | one build replay each: `scenario` and `profile` from `summary.json`, a `label`, and `edited` with the target ID of the edited file |
| `summary` | the scenario and profile the headline speedup comes from, and a `title` for it |
| `video` | replay `speed`, seconds to `hold` each finished replay, seconds for the `hot` and `summary` scenes, and `fps` |

Replays use one profile throughout; pick the one that matches the post's
claim, usually `same-region` for CI. Then render:

```sh
socials/render.sh socials/head-start/<project>.json
```

This writes `socials/out/head-start-<project>.mp4` and `.png`. Render on an
idle machine, never while a benchmark runs. Watch the video and check the
still. Look at the first frame of each scene, the end of each replay, and the
labels on the heat map; shorten labels that overlap.

## 2. Write the posts

X, normal capitals, under 280 characters, tagging the project's account when it has
one (check the handle on the project's site, don't guess):

```text
Head Start: @<project>

A fresh clone, cache <n> ms away: <x>s vs <y>s with <tool>
<What the history shows, e.g. 55% of the last 500 commits rebuild nothing>

Method, results and how to rerun: <link to benchmarks/head-start/<project>>
```

LinkedIn, on the Struo page: the same facts in sentence case, a few short
paragraphs. Open with the project and what Struo did for it, give the
headline number and the case where Struo is not faster, thank the maintainers,
and link the results. Tag the project's page when it has one.

Both posts need Pedro's approval of the text and the video before posting. He
signs in himself.
