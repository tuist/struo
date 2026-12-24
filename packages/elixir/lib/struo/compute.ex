defmodule Struo.Compute do
  @moduledoc """
  Runs single commands on remote execution providers, with results cached.

      {:ok, cache} = Struo.Cache.open(workspace: "/srv/app")
      {:ok, src} = Struo.Cache.put_tree(cache, "/srv/app/src")
      compute = Struo.Compute.new(workspace: "/srv/app")

      {:ok, run} =
        Struo.Compute.run(compute, cache, ["make", "-C", "src"],
          env: %{"PATH" => "/usr/bin:/bin"},
          inputs: %{"src" => src},
          outputs: ["src/app"],
          timeout: :timer.minutes(10)
        )

      :ok = Struo.Cache.get_tree(cache, run.result.outputs["src/app"], "/srv/out/app")

  `run/4` waits in the calling process without holding a scheduler. To run
  commands side by side, or to stop one, put each in a `Task`: a command stops
  when the process waiting for it exits.
  """

  alias Struo.{ActionResult, Cache, Native}

  defmodule Run do
    @moduledoc """
    The outcome of `Struo.Compute.run/4`. `placement` names the infrastructure
    that ran the command or held its result.
    """

    @type t :: %__MODULE__{
            action_digest: Struo.digest(),
            placement: String.t(),
            cached: boolean(),
            result: Struo.ActionResult.t()
          }

    @enforce_keys [:action_digest, :placement, :cached, :result]
    defstruct @enforce_keys
  end

  @typedoc """
  An execution provider: `:provider` is its name, `:executor` the kind of
  service, and `:environment` and `:properties` what that kind needs.
  """
  @type provider :: %{
          required(:provider) => String.t(),
          optional(:executor) => String.t(),
          optional(:environment) => String.t(),
          optional(:account) => String.t(),
          optional(:project) => String.t(),
          optional(:properties) => %{optional(String.t()) => term()}
        }

  @type t :: %__MODULE__{
          workspace: Path.t() | nil,
          provider: String.t() | nil,
          pool: [provider()],
          state_root: Path.t() | nil
        }

  defstruct workspace: nil, provider: nil, pool: [], state_root: nil

  @doc """
  Chooses where commands run.

    * `:workspace` - uses the execution provider the command line uses in this
      directory
    * `:provider` - uses the infrastructure of that name in the workspace instead
    * `:pool` - uses these providers, in order of preference, without a workspace
    * `:state_root` - keeps cleanup records for remote sandboxes in this
      directory instead of the user's data directory
  """
  @spec new(keyword()) :: t()
  def new(options) do
    compute = struct!(__MODULE__, options)

    if compute.pool == [] and compute.workspace == nil do
      raise ArgumentError, "pass a :workspace or a :pool of providers"
    end

    %{
      compute
      | workspace: compute.workspace && Path.expand(compute.workspace),
        state_root: compute.state_root && Path.expand(compute.state_root)
    }
  end

  @action %{
    env: %{},
    cwd: nil,
    inputs: %{},
    outputs: [],
    cpus: nil,
    memory_bytes: nil,
    timeout: nil,
    platform: nil,
    cache_policy: :read_write,
    accept_undeclared_size: false
  }

  @doc """
  Runs a command, or returns its cached result.

  The command sees only what you pass:

    * `:env` - environment variables
    * `:cwd` - directory to run in, relative to the command's root
    * `:inputs` - map of paths to digests from `Struo.Cache.put_tree/2`
    * `:outputs` - files and directories the command produces
    * `:cpus`, `:memory_bytes` - what the command needs; providers that cannot
      supply it are skipped
    * `:timeout` - milliseconds after which the command is stopped
    * `:platform` - such as `"linux/aarch64"`
    * `:cache_policy` - `:read_write` (default), `:write_only` to always run and
      store the result, or `:off` to always run and store nothing
    * `:accept_undeclared_size` - also use providers that do not say how large
      their machines are
  """
  @spec run(t(), Cache.t(), [String.t(), ...], keyword()) ::
          {:ok, Run.t()} | {:error, Struo.Error.t()}
  def run(%__MODULE__{} = compute, %Cache{handle: handle}, [_ | _] = argv, options \\ []) do
    options = Keyword.validate!(options, Map.to_list(@action))
    action = options |> Map.new() |> Map.put(:argv, argv)

    with {:ok, run} <-
           Native.await(&Native.compute_run(&1, handle, Map.from_struct(compute), action)) do
      {:ok, struct!(Run, %{run | result: struct!(ActionResult, run.result)})}
    end
  end
end
