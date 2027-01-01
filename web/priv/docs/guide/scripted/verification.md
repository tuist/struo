# Script Input Verification

A script can pass on your computer because it finds a configuration file you forgot to list. Run it with just the files you listed to catch missing inputs before sharing the result.

You can also compare two fresh runs. A timestamp in a generated file, for example, can give you different results from the same inputs.

::: cards
- checkup_list [Verify a script](/reference/checks): Ask your agent to look for missing inputs and compare two fresh runs.

  Find a cached script in this project. Read https://struo.run/docs-markdown/reference/checks and https://struo.run/docs-markdown/guide/scripted/caching. Check that the script and its dependencies are safe to repeat before running them. Test with only declared inputs, then compare two fresh runs. Show me missing declarations, any differences in outputs, and what the checks couldn't establish. Ask before changing behavior.
:::

<!-- reference -->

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

Ask the agent to check for environment variables, tool versions, downloads and
files outside the project. After correcting the declarations, run the script
twice normally and look for a cache hit on the second run.

## Next steps

- [Checks](/reference/checks): run the checks yourself or read a saved report.
- [Inputs and Outputs](/guide/scripted/caching): declare what a check found.
- [Use Struo in CI](/guide/ci): share results with your team.
