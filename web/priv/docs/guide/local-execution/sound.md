# The Sound of Your Build

Follow your build without switching back to the terminal. Run `struo --sound build app` to hear different cues for [cache hits](/guide/concepts#cache), new work and failures. A cache hit means Struo reused a saved result.

Leave out `--sound` for a quiet build or a quick exit. The music can play for up to half a minute after the build finishes.

::: cards
- checkup_list [Try build sound locally](/reference/cli/build): Run a safe target and check audio availability.

  Help me try Struo's build sound on this machine. Read https://struo.run/docs-markdown/guide/local-execution/sound for exact steps, event cues, and Linux requirements.

  Choose an existing safe local build or test target and inspect what it runs. Check for an audio device, then run it with --sound and report the exact command and exit status. Ask me which cues I heard if you cannot listen. Report a missing device or library as a limitation, not proof that sound worked. Account for the ending delay and show the equivalent command without sound for a quick exit.

  Keep changes local. Do not install system packages, change audio settings, start remote work, run deployment actions, or commit.
:::

<!-- reference -->

## Turn on sound

```sh
struo --sound build services/api/Api
struo --sound test --all
struo --sound exec -- npm ci
```

Sound is off unless you add the option. It works with `build`, `test`, `run`, `exec`, `lint`,
and the `xcodebuild`, `swift`, `bazel`, and `cargo` wrappers.

If there is no audio device, as on most CI machines, the command runs normally and you hear
nothing. On Linux, you may see messages from the audio system in the terminal.

After the command finishes, Struo waits for the music to end, which can add up to half a
minute. Leave out `--sound` when you need a quick exit.

## What you hear

### Each command has its own piece

The same command always plays the same chords at the same speed. `struo build
services/api/Api` always sounds like itself, and `struo test --all` sounds different.

### A pad that follows the run

A slow background sound plays during the run, with quiet notes that speed up when Struo is
busy. Events change it for the next 15 to 20 seconds:

| Event | Sound |
| --- | --- |
| Cache hit | A ringing bell. The background gets brighter. |
| New work | A short brass note. The background gets warmer. |
| Failure | A low thump. The background gets darker. |

### The ending

| Result | Sound |
| --- | --- |
| Success | A swelling brass note under a rising major chord, or the bells if the last work was a cache hit. |
| Failure | The music shifts to a minor chord and fades. |

## Install audio on minimal Linux images

On Linux, `struo` needs the ALSA sound library to start, even without `--sound`. Small images
such as `debian:*-slim` don't include it:

```sh
apt-get update && apt-get install -y libasound2
```

## Next steps

- [Terminal Integration](/guide/local-execution/terminal-controls): see the status of a run in
  your terminal's tab or notifications.
- [Incremental Builds](/guide/local-execution/incremental-builds): see why a cached build finishes so
  quickly.
