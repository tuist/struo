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
    miss: "[What ran](/guide/memory/evidence): find out why a step ran again.",
    restore:
      "[Restore a cached file](/examples/restore-a-file): delete an output and recover it without rerunning the script.",
    cache:
      "[Local cache](/guide/local-execution/local-cache): inspect disk usage and set a size limit.",
    shared: "[Remote cache](/guide/infrastructure): share results between machines.",
    remote:
      "[Remote execution](/guide/infrastructure/remote-execution): choose which work to send to a worker.",
    ci: "[CI](/guide/ci): share results between jobs and decide which ones can publish them.",
    scripts: "[Scripts](/guide/scripted): tell Struo when a saved result is safe to reuse.",
    chain:
      "[Trace a script dependency](/examples/script-dependency): change one input and see which scripts run.",
    checks:
      "[Find an input you forgot](/guide/scripted#find-an-input-you-forgot): test a script with only its declared inputs.",
    tests: "[Testing](/guide/graph/testing): run one test and inspect failures.",
    affected:
      "[Preview affected tests](/examples/affected-tests): compare two changes without running the tests.",
    selection: "[Test selection](/guide/graph/test-selection): choose tests from changed paths.",
    agent: "[Connect your agent](/guide/harness): let a coding agent use these tools.",
    tools: "[MCP tools](/reference/mcp/tools): look up arguments and example results.",
    secrets: "[Secrets](/guide/security/secrets): grant a step access to a credential.",
    access:
      "[Access records](/guide/security/secrets#see-which-steps-used-a-secret): check which steps requested a secret.",
    loops: "[Loops](/guide/loops): define steps, decisions and stopping conditions.",
    triggers:
      "[Triggers](/guide/infrastructure/triggers): choose which workflows respond to an event.",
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

      # The front page is already a list of links.
      [body] when path == "guide" ->
        body

      [body] ->
        links = Enum.map_join(related(path), "\n", &"- #{Map.fetch!(@links, &1)}")
        String.trim_trailing(body) <> "\n\n## Read next\n\n" <> links <> "\n"
    end
  end

  defp related("examples"), do: [:project, :kinds]
  defp related("examples/restore-a-file"), do: [:chain, :scripts]
  defp related("examples/script-dependency"), do: [:checks, :graph]
  defp related("examples/affected-tests"), do: [:selection, :tests]
  defp related("guide/sdk"), do: [:graph, :remote]
  defp related("reference/sdk"), do: [:sdk, :shared]
  defp related("reference/manifest"), do: [:graph, :loops]
  defp related("reference/events"), do: [:access, :progress]
  defp related("reference/infrastructure/cache" <> _), do: [:walkthrough, :shared]
  defp related("reference/infrastructure/execution"), do: [:walkthrough, :remote]
  defp related("reference/infrastructure/artifacts"), do: [:walkthrough, :artifacts]
  defp related("reference/mcp"), do: [:agent, :tools]
  defp related("reference/mcp/tools"), do: [:agent, :loops]
  defp related("reference/modules/linting"), do: [:lint, :modules]
  defp related("reference/modules"), do: [:schema, :kinds]
  defp related("reference/modules/loops"), do: [:loops, :triggers]
  defp related("reference/modules/secrets"), do: [:secrets, :access]
  defp related("reference/modules/tests"), do: [:tests, :selection]
  defp related("reference/modules/" <> _), do: [:modules, :example]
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

  defp related("reference/cli/" <> command), do: command |> String.split("/") |> related_command()
  defp related(_), do: [:start, :manifest]

  defp related_command(["query", "docs"]), do: [:tools, :agent]
  defp related_command(["query", "example"]), do: [:kinds, :schema]
  defp related_command(["query", "schema"]), do: [:kinds, :example]
  defp related_command(["query", "verification"]), do: [:checks, :scripts]
  defp related_command(["query", "script"]), do: [:scripts, :chain]
  defp related_command(["query", "evidence"]), do: [:miss, :agent]
  defp related_command(["query", "loop" <> _]), do: [:loops, :triggers]
  defp related_command(["query", "test" <> _]), do: [:tests, :affected]
  defp related_command([_, "trigger" <> _]), do: [:triggers, :loops]
  defp related_command([_, "artifacts"]), do: [:artifacts, :ci]
  defp related_command(["query", "affected-tests"]), do: [:affected, :selection]
  defp related_command(["query", "workflows"]), do: [:triggers, :loops]
  defp related_command(["query" | _]), do: [:graph, :project]
  defp related_command(["cache" | _]), do: [:cache, :restore]
  defp related_command(["evidence" | _]), do: [:miss, :agent]
  defp related_command(["loop" | _]), do: [:loops, :triggers]
  defp related_command(["runtime" | _]), do: [:progress, :tools]
  defp related_command(["test"]), do: [:tests, :affected]
  defp related_command(["exec"]), do: [:restore, :scripts]
  defp related_command(["mcp"]), do: [:agent, :tools]
  defp related_command(["build"]), do: [:incremental, :miss]
  defp related_command(["artifact" | _]), do: [:artifacts, :ci]
  defp related_command(["lint"]), do: [:lint, :tests]
  defp related_command(["cargo"]), do: [:rust, :incremental]
  defp related_command(["swift"]), do: [:swift, :incremental]
  defp related_command(["xcodebuild"]), do: [:xcode, :incremental]
  defp related_command(["bazel"]), do: [:bazel, :incremental]
  defp related_command([name | _]) when name in ~w(auth connect), do: [:shared, :secrets]
  defp related_command([name | _]) when name in ~w(edit lock toolchain), do: [:manifest, :graph]
  defp related_command(_), do: [:project, :incremental]
end
