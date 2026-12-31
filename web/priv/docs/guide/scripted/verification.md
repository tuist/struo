# Verification

A script can succeed even if you forgot to declare an input. You might only notice
when you edit that file and Struo restores an old result. Verification helps you
catch mistakes like this before you share a cached result with your team.

## What to check

- **Can the script run with just the inputs you listed?** Struo runs it in a
  temporary directory with only those files. If it fails because a project file
  is missing, add that file as an input.
- **Do the same inputs produce the same outputs?** Struo runs the script twice
  from scratch and compares the results. A timestamp in a generated file, for
  example, can make the two copies differ.

Both checks run on your computer. They can miss dependencies such as a tool
you have installed or a file the script reads by absolute path.

## Let an agent check the script

A coding agent can run both checks and read the script for dependencies the
checks might miss. Only run these checks if it's safe to repeat the script and
every script it needs.

::: cards
- checkup_list [Check a script](/reference/checks): Find missing inputs and outputs that change between runs.

  Check that a script in this project declares everything its result depends on, and correct its `# struo` lines.

  First ask me which script. Before running it, check the script and every script it needs. If any of them deploys, sends, or changes something outside this project, stop and tell me instead.

  Read https://struo.run/docs-markdown/guide/scripted/caching for the lines and https://struo.run/docs-markdown/reference/checks for the commands.

  Run the script with `struo exec --sandbox inputs -- <interpreter> <script>`, and declare any project file it can't find. Then read the script for what that check can't see: environment variables, tool versions, files outside the project, and downloads. Declare those that can change the result.

  Run `struo exec --verify-reproducible --script -- <interpreter> <script>` to compare two fresh runs. If the outputs differ, tell me why. Ask before you change what the script does.

  Finish by running the script normally twice, and show me that the second run is a cache hit. List the lines you changed and why, and anything you couldn't check.
:::

## Next steps

- [Checks](/reference/checks): run the checks yourself or read a saved report.
- [Inputs and Outputs](/guide/scripted/caching): declare what a check found.
- [Use Struo in CI](/guide/ci): share results with your team.
