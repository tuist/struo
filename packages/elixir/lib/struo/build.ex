defmodule Struo.Build do
  @moduledoc """
  Builds the targets of a `Struo.Graph`, on a remote execution provider or on this
  machine.

  `run/2` waits for the outcome:

      {:ok, result} = Struo.Build.run(graph, remote: "farm")
      for {path, _digest} <- result.targets["count"].outputs do
        File.read!(Path.join(graph.root, path))
      end

  `start/2` returns at once and sends the calling process messages, which suits a
  `GenServer`:

      def handle_call({:build, graph}, _from, state) do
        build = Struo.Build.start(graph, remote: "farm")
        {:reply, :ok, %{state | build: build}}
      end

      def handle_info({:struo, ref, message}, %{build: %{ref: ref}} = state) do
        case message do
          {:event, event} -> # progress, described below
          {:ok, %Struo.Build.Result{}} -> # every target was built
          {:error, %Struo.Error{}} -> # the build failed
        end
      end

  The last message is `{:ok, result}` or `{:error, error}`.

  A build belongs to the process that started it. It stops when that process
  exits, or when `cancel/1` is called. Commands on this machine are killed. A
  remote execution server may finish a command it has already started.

  ## Events

    * `{:planned, count}` - `count` more targets are going to be built
    * `{:target_started, target}`
    * `{:action_finished, %{target:, name:, succeeded:, cached:, exit_code:, duration_ms:}}`
    * `{:target_finished, %{target:, succeeded:, cached:, duration_ms:}}`
    * `{:log, :stdout | :stderr, text}` - what the running commands print. Commands
      that run at the same time share one log
    * `{:dropped, count}` - the build produced events faster than they could be sent
  """

  alias Struo.{Cache, Graph, Native}

  defmodule Result do
    @moduledoc "The outcome of a build, with each requested target by name."

    @type t :: %__MODULE__{targets: %{optional(String.t()) => Struo.Build.Target.t()}}

    defstruct targets: %{}
  end

  defmodule Target do
    @moduledoc """
    A target that was built.

    `outputs` maps each output's path, relative to the graph's root, to its digest.
    Take paths from here, because their directory depends on the provider and settings.
    `Struo.Cache.get_tree/3` restores a file from its digest. Snapshot builds remove
    their temporary files. The digest is `nil` for an output that is not in the cache.
    """

    @type t :: %__MODULE__{
            kind: String.t(),
            cached: boolean(),
            action_digest: Struo.digest(),
            outputs: %{optional(Path.t()) => Struo.digest() | nil}
          }

    defstruct [:kind, :cached, :action_digest, outputs: %{}]
  end

  @type event ::
          {:planned, non_neg_integer()}
          | {:target_started, String.t()}
          | {:action_finished, map()}
          | {:target_finished, map()}
          | {:log, :stdout | :stderr, String.t()}
          | {:dropped, non_neg_integer()}

  @type t :: %__MODULE__{ref: reference(), operation: reference()}

  @enforce_keys [:ref, :operation]
  defstruct [:ref, :operation]

  @options [
    targets: [],
    remote: false,
    cache: nil,
    config: %{},
    memory_limit: nil,
    logs: true
  ]

  @doc """
  Starts a build and returns a handle whose `ref` tags its messages.

    * `:targets` - names of the targets to build, with what they depend on.
      Without it, a graph made with `Struo.Graph.new/1` builds all of its targets
    * `:remote` - where commands run. `true` uses the provider that the
      infrastructure `:cache` was opened with chooses, or else the `struo.star` in the
      graph's root. A string uses the infrastructure of that name in either, and a map
      is a `t:Struo.Compute.provider/0`. The default runs commands on this machine
    * `:cache` - a `Struo.Cache` to use instead of the one the graph's root configures
    * `:config` - build settings such as `%{os: "linux"}`, as `--config` takes
    * `:memory_limit` - bytes of memory to reserve for this build's work on this
      machine. Builds share a budget of two thirds of the machine's memory, and one
      waits until its part is free, so this also decides how many run at once. The
      default is a quarter of the budget, and at least 1 GiB, with `:remote`, and
      all of it without. A limit above the budget reserves all of it, and one below
      512 MiB is a `:misconfigured` error
    * `:logs` - whether to send `:log` events. The default is `true`. Every event
      waits in the mailbox until the process reads it, so pass `false` when nobody
      reads the logs of commands that print a lot
  """
  @spec start(Graph.t(), keyword()) :: t()
  def start(%Graph{} = graph, options \\ []) do
    options = Keyword.validate!(options, @options)
    ref = make_ref()
    %__MODULE__{ref: ref, operation: native(ref, graph, options, events(options))}
  end

  @doc """
  Builds a graph and waits for the outcome, without holding a scheduler.

  Takes the options of `start/2`, and `:on_event`, a function called in the calling
  process with each event. To stop a build early, run it in a `Task`.
  """
  @spec run(Graph.t(), keyword()) :: {:ok, Result.t()} | {:error, Struo.Error.t()}
  def run(%Graph{} = graph, options \\ []) do
    {on_event, options} = Keyword.pop(options, :on_event)
    options = Keyword.validate!(options, @options)
    ref = make_ref()
    operation = native(ref, graph, options, if(on_event, do: events(options), else: :none))

    try do
      wait(ref, on_event)
    after
      # These only do something when `on_event` raised.
      Native.cancel(operation)
      flush(ref)
    end
  end

  @doc """
  Stops a build. It sends nothing more once this returns, though messages it had
  already sent may still be in the mailbox.
  """
  @spec cancel(t()) :: :ok
  def cancel(%__MODULE__{operation: operation}), do: Native.cancel(operation)

  defp wait(ref, on_event) do
    receive do
      {:struo, ^ref, {:event, event}} ->
        on_event.(event)
        wait(ref, on_event)

      {:struo, ^ref, outcome} ->
        outcome
    end
  end

  defp flush(ref) do
    receive do
      {:struo, ^ref, _} -> flush(ref)
    after
      0 -> :ok
    end
  end

  defp events(options), do: if(options[:logs], do: :all, else: :progress)

  defp native(ref, graph, options, events) do
    if graph.hosted && not is_struct(options[:cache], Cache) do
      raise ArgumentError, "a hosted graph requires a Cache"
    end

    cache = with %Cache{handle: handle} <- options[:cache], do: handle

    request = %{
      root: graph.root,
      targets: graph.targets,
      select: options[:targets],
      remote: options[:remote],
      config:
        Map.new(options[:config], fn {key, value} -> {to_string(key), to_string(value)} end),
      memory_limit: options[:memory_limit]
    }

    request = if graph.hosted, do: Map.put(request, :hosted, graph.hosted), else: request
    Native.build_run(ref, cache, request, events)
  end
end
