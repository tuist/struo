defmodule StruoSiteWeb.Docs.Reading do
  @moduledoc "Related reading for pages without an authored list, including generated references."

  @links %{
    start: "[Getting started](/guide/getting-started): check the result of your first run.",
    graph: "[Graph](/guide/graph): connect targets through their inputs and outputs.",
    project:
      "[Project types](/guide/graph/ecosystems): check what Struo reads from existing files.",
    manifest: "[Manifest](/reference/manifest): look up the settings in `struo.star`.",
    kinds: "[Target kinds](/reference/prelude): find a declaration for the work you need.",
    example:
      "[`struo query example`](/reference/cli/query/example): retrieve a starter by kind and name.",
    schema:
      "[`struo query schema`](/reference/cli/query/schema): check which attributes a target accepts.",
    incremental:
      "[Incremental builds](/guide/local-execution/incremental-builds): see which steps run again after an edit.",
    miss: "[Cache misses](/guide/memory/evidence): find out why a step ran again.",
    restore:
      "[Restore a cached file](/examples/restore-a-file): delete an output and recover it without rerunning the script.",
    cache:
      "[Local cache](/guide/local-execution/local-cache): inspect disk usage and set a size limit.",
    shared: "[Remote cache](/guide/infrastructure): share results between machines.",
    remote:
      "[Remote execution](/guide/infrastructure/remote-execution): choose which work to send to a worker.",
    ci: "[CI build cache](/guide/ci): control which jobs can publish results.",
    scripts:
      "[Inputs and outputs](/guide/scripted/caching): tell Struo when a saved result is safe to reuse.",
    chain:
      "[Trace a script dependency](/examples/script-dependency): change one input and see which scripts run.",
    checks:
      "[Input verification](/guide/scripted/verification): test a script with only its declared inputs.",
    tests: "[Testing](/guide/graph/testing): run one test and inspect failures.",
    affected:
      "[Preview affected tests](/examples/affected-tests): compare two changes without running the tests.",
    selection: "[Test selection](/guide/graph/test-selection): choose tests from changed paths.",
    agent: "[Connect your agent](/guide/harness): verify the project directory and permissions.",
    tools: "[MCP tools](/reference/mcp/tools): look up arguments and example results.",
    playbook:
      "[What agents can do](/guide/agent-playbook): follow a task from inspection to verification.",
    secrets: "[Secrets](/guide/security/secrets): grant a step access to a credential.",
    access:
      "[Access records](/guide/security/access-records): check which steps requested a secret.",
    loops: "[Loops](/guide/loops): define steps, decisions and stopping conditions.",
    triggers:
      "[Triggers](/guide/infrastructure/triggers): choose which workflows respond to an event.",
    provider:
      "[Provider contracts](/reference/infrastructure): choose the contracts your service needs.",
    walkthrough:
      "[Building a provider](/reference/infrastructure/providers): verify cache reuse with a second client.",
    artifacts:
      "[Artifacts](/guide/infrastructure/artifacts): publish a build for others to download.",
    lint: "[Linting](/guide/graph/linting): run code checks alongside your tests.",
    rust: "[Rust](/guide/graph/rust): build a project from its Cargo manifest.",
    swift: "[Swift packages](/guide/graph/swift-packages): compare a package build with SwiftPM.",
    xcode: "[Xcode projects](/guide/graph/apple/xcode): build an existing scheme.",
    bazel: "[Bazel](/guide/graph/bazel): check which rules Struo supports.",
    sdk: "[SDKs](/guide/sdk): choose a library for your language.",
    modules: "[Modules](/reference/modules): define a target kind with its own actions.",
    progress: "[Progress file](/reference/progress): follow a command as it runs."
  }

  def source(file) do
    text = File.read!(file)

    path =
      file
      |> Path.relative_to(StruoSiteWeb.Docs.root())
      |> Path.rootname()
      |> String.replace_suffix("/index", "")

    case String.split(text, ~r/^## (?:Next steps|Read next)$/m, parts: 2) do
      [body, links] ->
        body <> "## Read next" <> links

      [body] ->
        links = Enum.map_join(related(path), "\n", &"- #{Map.fetch!(@links, &1)}")
        String.trim_trailing(body) <> "\n\n## Read next\n\n" <> links <> "\n"
    end
  end

  defp related("examples"), do: [:project, :start]
  defp related("examples/restore-a-file"), do: [:chain, :scripts]
  defp related("examples/script-dependency"), do: [:checks, :graph]
  defp related("examples/affected-tests"), do: [:selection, :tests]
  defp related("guide/sdk"), do: [:graph, :remote]
  defp related("guide/security"), do: [:access, :ci]
  defp related("reference/sdk"), do: [:sdk, :shared]
  defp related("reference/manifest"), do: [:graph, :loops]
  defp related("reference/memory"), do: [:miss, :playbook]
  defp related("reference/events"), do: [:access, :progress]
  defp related("reference/infrastructure"), do: [:walkthrough, :shared]
  defp related("reference/infrastructure/cache"), do: [:walkthrough, :shared]
  defp related("reference/infrastructure/execution"), do: [:remote, :provider]
  defp related("reference/infrastructure/artifacts"), do: [:artifacts, :provider]
  defp related("reference/mcp"), do: [:agent, :tools]
  defp related("reference/mcp/tools"), do: [:playbook, :agent]
  defp related("reference/modules/linting"), do: [:lint, :modules]
  defp related("reference/modules"), do: [:schema, :kinds]
  defp related("reference/prelude/artifact"), do: [:artifacts, :ci]
  defp related("reference/prelude/bazel_" <> _), do: [:bazel, :schema]
  defp related("reference/prelude/rust_" <> _), do: [:rust, :schema]
  defp related("reference/prelude/cargo_" <> _), do: [:rust, :graph]
  defp related("reference/prelude/swift_package_" <> _), do: [:swift, :schema]
  defp related("reference/prelude/xcode_" <> _), do: [:xcode, :schema]
  defp related("reference/prelude/script" <> _), do: [:scripts, :chain]
  defp related("reference/prelude/loop"), do: [:loops, :triggers]

  defp related("reference/prelude/" <> kind) do
    if String.ends_with?(kind, "_test"), do: [:tests, :selection], else: [:schema, :kinds]
  end

  defp related("reference/prelude"), do: [:project, :modules]

  defp related("reference/cli/" <> command) do
    case String.split(command, "/") do
      ["query", "docs"] -> [:tools, :playbook]
      ["query", "example"] -> [:kinds, :schema]
      ["query", "schema"] -> [:kinds, :example]
      ["query", "verification"] -> [:checks, :scripts]
      ["query", "script"] -> [:scripts, :chain]
      ["query", "evidence"] -> [:miss, :playbook]
      ["query", "loop" <> _] -> [:loops, :triggers]
      ["query", "test" <> _] -> [:tests, :affected]
      [_, "trigger" <> _] -> [:triggers, :loops]
      [_, "artifacts"] -> [:artifacts, :ci]
      ["query", "affected-tests"] -> [:affected, :selection]
      ["query", "workflows"] -> [:triggers, :loops]
      ["query" | _] -> [:graph, :project]
      ["cache" | _] -> [:cache, :restore]
      ["evidence" | _] -> [:miss, :playbook]
      ["loop" | _] -> [:loops, :triggers]
      ["runtime" | _] -> [:progress, :tools]
      ["test"] -> [:tests, :affected]
      ["exec"] -> [:restore, :scripts]
      ["mcp"] -> [:agent, :tools]
      ["build"] -> [:incremental, :miss]
      ["artifact" | _] -> [:artifacts, :ci]
      ["lint"] -> [:lint, :tests]
      ["cargo"] -> [:rust, :incremental]
      ["swift"] -> [:swift, :incremental]
      ["xcodebuild"] -> [:xcode, :incremental]
      ["bazel"] -> [:bazel, :incremental]
      [name | _] when name in ~w(auth connect) -> [:shared, :secrets]
      [name | _] when name in ~w(edit lock toolchain) -> [:manifest, :graph]
      _ -> [:project, :incremental]
    end
  end

  defp related(_), do: [:start, :manifest]
end
