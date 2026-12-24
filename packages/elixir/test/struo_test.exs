defmodule StruoTest do
  use ExUnit.Case, async: true

  alias Struo.{ActionResult, Cache, Compute, Error}

  @moduletag :tmp_dir

  setup %{tmp_dir: dir} do
    {:ok, cache} = Cache.open(root: Path.join(dir, "cache"))

    compute =
      Compute.new(
        pool: [%{provider: "here", executor: "local"}],
        state_root: Path.join(dir, "state")
      )

    %{cache: cache, compute: compute}
  end

  defp shell(compute, cache, command, options \\ []) do
    options = Keyword.merge([env: %{"PATH" => "/usr/bin:/bin"}, timeout: 60_000], options)
    Compute.run(compute, cache, ["/bin/sh", "-c", command], options)
  end

  test "stores content by digest", %{cache: cache, tmp_dir: dir} do
    bytes = <<0, 255, "é">>
    assert {:ok, digest} = Cache.put_blob(cache, bytes)
    assert digest == Struo.digest(bytes)
    assert {:ok, ^bytes} = Cache.get_blob(cache, digest)
    assert {:ok, true} = Cache.has_blob(cache, digest)
    assert {:ok, false} = Cache.has_blob(cache, Struo.digest("missing"))

    path = Path.join(dir, "nested/copy")
    assert {:ok, 4} = Cache.get_blob_to_file(cache, digest, path)
    assert File.read!(path) == bytes
    assert {:ok, ^digest} = Cache.put_file(cache, path)

    assert {:error, %Error{kind: :not_found}} = Cache.get_blob(cache, Struo.digest("missing"))
    assert {:error, %Error{kind: :invalid_digest}} = Cache.get_blob(cache, "nope")
  end

  test "saves results under an action key", %{cache: cache} do
    source = Struo.digest("source")
    inputs = [{:bytes, "tool", "cc"}, {:digest, "source", source}]
    assert {:ok, action} = Struo.action_key("compile", inputs)
    assert {:ok, reordered} = Struo.action_key("compile", Enum.reverse(inputs))
    assert reordered != action
    assert {:error, %Error{kind: :invalid_digest}} = Struo.action_key("x", [{:digest, "a", "b"}])

    result = %ActionResult{exit_code: 3, stdout: source, outputs: %{"out/app" => source}}
    assert {:ok, nil} = Cache.get_action_result(cache, action)
    assert :ok = Cache.put_action_result(cache, action, result)
    assert {:ok, ^result} = Cache.get_action_result(cache, action)
    assert {:ok, %{action_count: 1}} = Cache.stats(cache)
    assert {:ok, true} = Cache.forget_action(cache, action)
    assert {:ok, false} = Cache.forget_action(cache, action)
  end

  test "garbage collection keeps recently used entries", %{cache: cache} do
    {:ok, digest} = Cache.put_blob(cache, "recent")
    assert {:ok, %{removed: 0}} = Cache.collect_garbage(cache, 0)
    assert {:ok, true} = Cache.has_blob(cache, digest)
  end

  test "opening a cache takes one location", %{tmp_dir: dir} do
    assert {:error, %Error{kind: :invalid_argument}} = Cache.open(root: dir, workspace: dir)
    assert_raise ArgumentError, fn -> Cache.open(path: dir) end
  end

  test "a cache takes infrastructure while the program runs", %{tmp_dir: dir} do
    shared = Path.join(dir, "shared")
    File.mkdir_p!(shared)

    open = fn name, extra ->
      Cache.open(
        root: Path.join(dir, name),
        infrastructure:
          Map.merge(
            %{
              providers: %{
                "files" => %{kind: :object_store, url: "file://" <> shared},
                "here" => %{kind: "local"}
              },
              cache: "files",
              execution: "here"
            },
            extra
          )
      )
    end

    assert {:ok, first} = open.("first", %{})
    assert {:ok, %{placement: "here", cached: false}} = shell(Compute.new(), first, "true")
    assert {:ok, digest} = Cache.put_blob(first, "shared")
    assert {:ok, second} = open.("second", %{})
    assert {:ok, "shared"} = Cache.get_blob(second, digest)

    assert {:error, %Error{kind: :invalid_argument, message: message}} =
             open.("third", %{credentials: %{"FARM_TOKEN" => nil}})

    assert message =~ "FARM_TOKEN"

    assert {:error, %Error{kind: :misconfigured, message: message}} =
             open.("third", %{providers: %{"files" => %{kind: "object_store", ulr: "x"}}})

    assert message =~ "`ulr`"

    assert {:error, %Error{message: message}} =
             open.("third", %{credentials: %{"FARM_TOKEN" => {:secret, "424242"}}})

    refute message =~ "424242"
  end

  test "runs a command from digests and reuses its result", context do
    %{cache: cache, compute: compute, tmp_dir: dir} = context
    source = Path.join(dir, "source")
    File.mkdir_p!(source)
    File.write!(Path.join(source, "input.txt"), "hello\n")
    {:ok, digest} = Cache.put_tree(cache, source)
    options = [inputs: %{"src" => digest}, outputs: ["result.txt"]]
    command = "tr a-z A-Z < src/input.txt > result.txt"

    assert {:ok, %{cached: false, placement: "here"} = first} =
             shell(compute, cache, command, options)

    restored = Path.join(dir, "restored.txt")
    assert :ok = Cache.get_tree(cache, first.result.outputs["result.txt"], restored)
    assert File.read!(restored) == "HELLO\n"

    assert {:ok, %{cached: true} = second} = shell(compute, cache, command, options)
    assert second.action_digest == first.action_digest

    assert {:ok, %{cached: false}} =
             shell(compute, cache, command, [cache_policy: :off] ++ options)
  end

  test "a command that fails is a result, and one that cannot run is an error", context do
    %{cache: cache, compute: compute} = context
    assert {:ok, %{result: %{exit_code: 7}}} = shell(compute, cache, "exit 7")

    assert {:error, %Error{kind: :unplaceable, message: message}} =
             shell(compute, cache, "true", cpus: 1_000_000)

    assert message =~ "here"

    assert {:error, %Error{kind: :invalid_argument}} =
             shell(compute, cache, "true", platform: "linux")

    assert_raise ArgumentError, fn -> shell(compute, cache, "true", cpu: 1) end

    assert {:error, %Error{kind: :invalid_argument, message: message}} =
             shell(Compute.new(), cache, "true")

    assert message =~ "infrastructure"
  end

  # Only a library built without `--release` holds the panic.
  @tag :debug_library
  test "a panic in the library is an error, and later calls work", context do
    %{cache: cache, compute: compute} = context

    assert {:error, %Error{kind: :internal, message: message}} =
             Compute.run(compute, cache, ["struo-test-panic"])

    assert message =~ "a test asked for this"
    assert {:ok, %{result: %{exit_code: 0}}} = shell(compute, cache, "true")
  end

  test "a command stops when the process waiting for it exits", context do
    %{cache: cache, compute: compute, tmp_dir: dir} = context
    started = Path.join(dir, "started")
    finished = Path.join(dir, "finished")

    task =
      Task.async(fn ->
        shell(compute, cache, "touch #{started}; sleep 2; touch #{finished}", cache_policy: :off)
      end)

    wait_until(fn -> File.exists?(started) end)
    assert Task.shutdown(task, :brutal_kill) == nil
    Process.sleep(2_500)
    refute File.exists?(finished)
  end

  test "running commands leaves schedulers free", %{cache: cache, compute: compute} do
    count = System.schedulers_online() * 4

    tasks =
      for index <- 1..count do
        Task.async(fn -> shell(compute, cache, "sleep 1; echo #{index}", cache_policy: :off) end)
      end

    Process.sleep(200)
    {microseconds, _} = :timer.tc(fn -> Enum.each(1..1_000, fn _ -> Process.sleep(0) end) end)
    assert microseconds < 500_000

    assert Enum.all?(
             Task.await_many(tasks, 120_000),
             &match?({:ok, %{result: %{exit_code: 0}}}, &1)
           )
  end

  defp wait_until(ready?, attempts \\ 200) do
    cond do
      ready?.() -> :ok
      attempts == 0 -> flunk("timed out")
      true -> Process.sleep(25) && wait_until(ready?, attempts - 1)
    end
  end
end
