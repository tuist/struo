defmodule Struo.BuildTest do
  use ExUnit.Case, async: true

  alias Struo.{Build, Cache, Error, Graph}

  @moduletag :tmp_dir

  setup %{tmp_dir: dir} do
    {:ok, cache} = Cache.open(root: Path.join(dir, "cache"))
    %{cache: cache}
  end

  defp sources(dir, name) do
    root = Path.join(dir, name)
    File.mkdir_p!(Path.join(root, "app"))
    File.write!(Path.join(root, "app/words.txt"), "pear\napple\nfig\n")
    root
  end

  defp graph(root) do
    Graph.new(root)
    |> Graph.target(:genrule, "app/words",
      srcs: ["words.txt"],
      outs: ["sorted.txt"],
      cmd: "sort $< > $@"
    )
    |> Graph.target("genrule", "app/count", %{
      srcs: ["./words"],
      outs: ["count.txt"],
      cmd: "wc -l < $< | tr -d ' ' > $@; echo counted é"
    })
  end

  defp slow(root, dir) do
    Graph.new(root)
    |> Graph.target(:genrule, "slow",
      outs: ["out"],
      cmd: "touch #{dir}/started; sleep 2; touch #{dir}/finished; echo > $@"
    )
  end

  test "builds a graph, then finds its results in the cache", %{cache: cache, tmp_dir: dir} do
    root = sources(dir, "first")
    owner = self()

    assert {:ok, %Build.Result{targets: targets}} =
             Build.run(graph(root), cache: cache, on_event: &send(owner, &1))

    assert %{"app/words" => _, "app/count" => %Build.Target{cached: false} = count} = targets
    assert [{path, digest}] = Map.to_list(count.outputs)
    assert File.read!(Path.join(root, path)) == "3\n"
    copy = Path.join(dir, "copy")
    assert :ok = Cache.get_tree(cache, digest, copy)
    assert File.read!(copy) == "3\n"

    assert_received {:planned, 2}
    assert_received {:target_started, "app/words"}
    assert_received {:action_finished, %{target: "app/count", exit_code: 0, cached: false}}
    assert_received {:target_finished, %{target: "app/count", succeeded: true}}
    assert log() =~ "counted é\n"

    assert {:ok, %{targets: again}} =
             Build.run(graph(sources(dir, "second")), cache: cache, targets: ["app/count"])

    assert Map.keys(again) == ["app/count"]
    assert again["app/count"].cached
    assert again["app/count"].action_digest == count.action_digest
  end

  test "a hosted manifest selects a cached input by configuration", %{cache: cache, tmp_dir: dir} do
    {:ok, digest} = Cache.put_blob(cache, "selected")

    graph =
      Graph.from_files(%{
        "struo.star" => """
        genrule(name = "copy", srcs = select({"chosen": ["a.txt"], "default": ["b.txt"]}), outs = ["out"], cmd = "cat $< > $@")
        """,
        "a.txt" => %{digest: digest},
        "b.txt" => "default",
        "empty" => %{directory: true}
      })

    assert_raise ArgumentError, ~r/requires a Cache/, fn ->
      Build.run(graph, targets: ["copy"])
    end

    assert {:ok, result} =
             Build.run(graph, cache: cache, targets: ["copy"], config: [token: "chosen"])

    [output] = Map.values(result.targets["copy"].outputs)
    copy = Path.join(dir, "selected")
    assert :ok = Cache.get_tree(cache, output, copy)
    assert File.read!(copy) == "selected"
  end

  test "a hosted graph accepts binary inputs without a manifest", %{cache: cache, tmp_dir: dir} do
    graph =
      Graph.from_files(%{"input" => <<0, 255>>})
      |> Graph.target(:genrule, "copy", srcs: ["input"], outs: ["out"], cmd: "cat $< > $@")

    assert {:ok, result} = Build.run(graph, cache: cache)
    [output] = Map.values(result.targets["copy"].outputs)
    copy = Path.join(dir, "binary")
    assert :ok = Cache.get_tree(cache, output, copy)
    assert File.read!(copy) == <<0, 255>>
  end

  test "a workspace on disk and a graph in Elixir share results", context do
    %{cache: cache, tmp_dir: dir} = context
    root = sources(dir, "workspace")

    File.write!(Path.join(root, "struo.star"), """
    def app():
        genrule(name = "words", srcs = ["words.txt"], outs = ["sorted.txt"], cmd = "sort $< > $@")

    directory("app", app)
    """)

    graph = Graph.from_workspace(Path.join(root, "struo.star"))
    assert graph == Graph.from_workspace(root)

    assert {:ok, %{targets: %{"app/words" => %{cached: false} = declared}}} =
             Build.run(graph, cache: cache, targets: ["app/words"])

    [output] = Map.keys(declared.outputs)
    assert File.exists?(Path.join(graph.root, output))

    assert {:ok, %{targets: %{"app/words" => %{cached: true} = described}}} =
             Build.run(graph(sources(dir, "elixir")), cache: cache, targets: ["app/words"])

    assert described.action_digest == declared.action_digest
  end

  # Erlang starts out discarding the exit status of a process's children.
  test "a graph can ask the machine questions in a new virtual machine", context do
    %{tmp_dir: dir} = context

    File.write!(Path.join(dir, "probe.star"), """
    def _impl(ctx):
        out = declare_output("answer.txt")
        write_path(path = out, content = host_command(["/bin/echo", "hi"]))
        return {}

    probe = target_kind(verbs = [verb("build", ["default"])], impl = _impl)
    """)

    File.write!(Path.join(dir, "struo.star"), """
    load("probe.star", "probe")

    probe(name = "ask")
    """)

    {:ok, vm, _node} = :peer.start_link(%{connection: :standard_io})
    :ok = :peer.call(vm, :code, :add_paths, [:code.get_path()])

    code = """
    {:ok, cache} = Struo.Cache.open(root: Path.join(dir, "new"))
    Struo.Build.run(Struo.Graph.from_workspace(dir), cache: cache, targets: ["ask"])
    """

    {result, _} = :peer.call(vm, Code, :eval_string, [code, [dir: dir]], 60_000)
    assert {:ok, %{targets: %{"ask" => %{outputs: outputs}}}} = result
    assert [path] = Map.keys(outputs)
    assert File.read!(Path.join(dir, path)) == "hi\n"
    :peer.stop(vm)
  end

  test "a started build sends its owner events, then the outcome", context do
    %{cache: cache, tmp_dir: dir} = context
    build = Build.start(graph(sources(dir, "started")), cache: cache)

    assert {[{:planned, 2} | _] = events, {:ok, %Build.Result{targets: targets}}} =
             messages(build.ref)

    assert Enum.any?(events, &match?({:target_finished, %{target: "app/count"}}, &1))
    assert map_size(targets) == 2
    refute_receive {:struo, _, _}, 100
  end

  test "a cancelled build stops its command and sends nothing more", context do
    %{cache: cache, tmp_dir: dir} = context
    build = Build.start(slow(sources(dir, "cancelled"), dir), cache: cache)
    wait_until(fn -> File.exists?(Path.join(dir, "started")) end)
    assert :ok = Build.cancel(build)
    flush()
    refute_receive {:struo, _, _}, 2_500
    refute File.exists?(Path.join(dir, "finished"))
  end

  test "a build stops when the process that started it is killed", context do
    %{cache: cache, tmp_dir: dir} = context
    root = sources(dir, "orphaned")

    owner =
      spawn(fn ->
        Build.start(slow(root, dir), cache: cache)
        Process.sleep(:infinity)
      end)

    wait_until(fn -> File.exists?(Path.join(dir, "started")) end)
    Process.exit(owner, :kill)
    Process.sleep(2_500)
    refute File.exists?(Path.join(dir, "finished"))
  end

  test "a build that prints a lot can leave its logs out", context do
    %{cache: cache, tmp_dir: dir} = context
    build = Build.start(graph(sources(dir, "quiet")), cache: cache, logs: false)
    assert {events, {:ok, _}} = messages(build.ref)
    assert Enum.any?(events, &match?({:action_finished, %{target: "app/count"}}, &1))
    refute Enum.any?(events, &match?({:log, _, _}, &1))
  end

  test "builds a graph of thousands of targets without holding a scheduler", context do
    %{cache: cache, tmp_dir: dir} = context
    root = sources(dir, "large")
    filler = String.duplicate("x", 100)

    unused =
      for index <- 1..5_000 do
        env = Map.new(1..20, &{"NAME_#{&1}", filler})
        %{kind: "genrule", name: "unused#{index}", outs: ["out"], cmd: "echo > $@", env: env}
      end

    graph = graph(root)
    graph = %{graph | targets: graph.targets ++ unused}
    owner = self()

    # A process gets no reports about itself, so another one collects them.
    reports = spawn_link(fn -> forward_reports(owner) end)
    previous = :erlang.system_monitor(reports, [{:long_schedule, 50}])
    build = Build.start(graph, cache: cache, targets: ["app/count"])
    # A report follows once the process has been scheduled out.
    refute_receive {:held_scheduler, _}, 500
    :erlang.system_monitor(previous)
    assert {_events, {:ok, %{targets: %{"app/count" => _}}}} = messages(build.ref)
  end

  test "values nested too deeply are an error", %{cache: cache, tmp_dir: dir} do
    root = sources(dir, "nested")
    build = &Build.run(Graph.target(Graph.new(root), :genrule, "a", env: &1), cache: cache)

    for deep <- [
          Enum.reduce(1..1_000_000, [], fn _, inner -> [inner] end),
          Enum.reduce(1..200, %{}, fn _, inner -> %{"a" => inner} end)
        ] do
      assert {:error, %Error{kind: :invalid_argument, message: message}} = build.(deep)
      assert message =~ "128 levels"
    end

    # Deep enough to need care, and passed on to what checks the graph.
    allowed = Enum.reduce(1..120, [], fn _, inner -> [inner] end)
    assert {:error, %Error{kind: kind}} = build.(allowed)
    assert kind != :invalid_argument

    assert {:error, %Error{kind: :invalid_argument}} = build.([1 | 2])
  end

  test "a large result can be cancelled at any point without waiting", context do
    %{cache: cache} = context
    outputs = Map.new(1..100_000, &{"out/#{&1}", Struo.digest("out")})
    key = Struo.digest("large")
    :ok = Cache.put_action_result(cache, key, %Struo.ActionResult{exit_code: 0, outputs: outputs})
    {microseconds, {:ok, result}} = :timer.tc(fn -> Cache.get_action_result(cache, key) end)
    assert map_size(result.outputs) == 100_000

    waits =
      for step <- 1..24 do
        delay = div(microseconds * step, 20_000)
        ref = make_ref()
        operation = Struo.Native.cache_get_action_result(ref, cache.handle, key)
        Process.sleep(delay)
        {waited, :ok} = :timer.tc(fn -> Struo.Native.cancel(operation) end)
        flush()
        refute_receive {:struo, ^ref, _}, 10

        # The VM survives the same interruption by an exit.
        owner = spawn(fn -> Cache.get_action_result(cache, key) end)
        Process.sleep(delay)
        Process.exit(owner, :kill)
        waited
      end

    assert Enum.max(waits) < 40_000
    assert {:ok, ^result} = Cache.get_action_result(cache, key)
  end

  test "a memory limit too small to load a graph is an error", %{cache: cache, tmp_dir: dir} do
    graph = graph(sources(dir, "limited"))

    for bytes <- [0, 1_000_000] do
      assert {:error, %Error{kind: :misconfigured, message: message}} =
               Build.run(graph, cache: cache, memory_limit: bytes)

      assert message =~ "memory limit"
    end

    assert {:ok, _} = Build.run(graph, cache: cache, memory_limit: 1_000_000_000_000_000)
  end

  test "an event function that raises stops the build", %{cache: cache, tmp_dir: dir} do
    graph = slow(sources(dir, "raised"), dir)

    on_event = fn
      {:target_started, _} -> raise "stop"
      _ -> :ok
    end

    assert_raise RuntimeError, "stop", fn ->
      Build.run(graph, cache: cache, on_event: on_event)
    end

    refute_receive {:struo, _, _}, 2_500
    refute File.exists?(Path.join(dir, "finished"))
  end

  test "errors say what to fix", %{cache: cache, tmp_dir: dir} do
    root = sources(dir, "errors")
    run = &Build.run(&1, [cache: cache] ++ &2)

    assert {:error, %Error{kind: :invalid_graph, code: "unknown_target_kind"} = error} =
             run.(Graph.target(Graph.new(root), :genrul, "app/a"), [])

    assert error.target == "app/a"
    assert hd(error.repairs) =~ "genrule"

    failing =
      Graph.target(Graph.new(root), :genrule, "a", outs: ["b"], cmd: "echo why >&2; exit 7")

    assert {:error, %Error{kind: :build_failed, target: "a", message: message}} =
             run.(failing, [])

    assert message =~ "why"

    assert {:error, %Error{kind: :invalid_graph, message: message}} =
             run.(graph(root), targets: ["app/coutn"])

    assert message =~ "app/count"

    assert {:error, %Error{message: message}} = run.(Graph.new(Path.join(dir, "absent")), [])
    assert message =~ "absent"

    assert {:error, %Error{kind: :misconfigured, message: message}} =
             run.(graph(root), remote: true)

    assert message =~ "use_infrastructure"

    tuple = Graph.target(Graph.new(root), :genrule, "a", env: {:not, :json})
    assert {:error, %Error{kind: :invalid_argument}} = run.(tuple, [])
    assert_raise ArgumentError, fn -> run.(graph(root), remot: true) end
  end

  defp log(text \\ "") do
    receive do
      {:log, _stream, more} -> log(text <> more)
    after
      0 -> text
    end
  end

  defp forward_reports(owner) do
    receive do
      {:monitor, ^owner, :long_schedule, info} -> send(owner, {:held_scheduler, info})
      _ -> :ok
    end

    forward_reports(owner)
  end

  defp messages(ref, events \\ []) do
    receive do
      {:struo, ^ref, {:event, event}} -> messages(ref, [event | events])
      {:struo, ^ref, outcome} -> {Enum.reverse(events), outcome}
    after
      30_000 -> flunk("the build did not finish")
    end
  end

  defp flush do
    receive do
      {:struo, _, _} -> flush()
    after
      0 -> :ok
    end
  end

  defp wait_until(ready?, attempts \\ 1_200) do
    cond do
      ready?.() -> :ok
      attempts == 0 -> flunk("timed out")
      true -> Process.sleep(25) && wait_until(ready?, attempts - 1)
    end
  end
end
