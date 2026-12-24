defmodule Struo.Cache do
  @moduledoc """
  A Struo cache: content stored by digest, and the results of finished work.

  Open a cache once and share it. The handle can be used from any process:

      {:ok, cache} = Struo.Cache.open(workspace: "/srv/app")
      {:ok, digest} = Struo.Cache.put_blob(cache, "hello")
      {:ok, "hello"} = Struo.Cache.get_blob(cache, digest)

  Calls wait in the calling process without holding a scheduler. If that
  process exits, the work it was waiting for stops.
  """

  alias Struo.{ActionResult, Native}

  @enforce_keys [:handle]
  defstruct [:handle]

  @opaque t :: %__MODULE__{handle: reference()}
  @type result(value) :: {:ok, value} | {:error, Struo.Error.t()}

  @typedoc """
  Cache and execution providers that override the ones a workspace and the user's
  configuration declare.

  `:providers` maps names to the arguments `infrastructure(...)` takes in
  `struo.star`. `:cache` and `:execution` choose among them by name, or with a map as
  `use_infrastructure(...)` takes. `:credentials` maps the names of environment
  variables that providers read to values. They replace the variables of this
  process, for this cache only.
  """
  @type infrastructure :: %{
          optional(:providers) => %{optional(String.t()) => map()},
          optional(:cache) => String.t() | map(),
          optional(:execution) => String.t() | map(),
          optional(:credentials) => %{optional(String.t()) => String.t()}
        }

  @doc """
  Opens a cache. Without options, it is the local cache the command line uses.

    * `:workspace` - opens the cache the command line uses in this directory,
      including a remote one its `struo.star` configures
    * `:root` - keeps local entries in this directory instead
    * `:infrastructure` - a `t:infrastructure/0` that overrides what the workspace and
      the environment choose. Builds and commands that use this cache find its
      providers too

  A service can choose a server and its credentials while it runs:

      Struo.Cache.open(
        infrastructure: %{
          providers: %{
            "farm" => %{
              kind: "reapi",
              url: "grpcs://build.example.com",
              auth: %{kind: "bearer", token_env: "FARM_TOKEN"}
            }
          },
          cache: "farm",
          execution: "farm",
          credentials: %{"FARM_TOKEN" => token}
        }
      )
  """
  @spec open(workspace: Path.t(), root: Path.t(), infrastructure: infrastructure()) ::
          result(t())
  def open(options \\ []) do
    options = Keyword.validate!(options, [:workspace, :root, :infrastructure])
    {root, workspace} = {path(options[:root]), path(options[:workspace])}

    with {:ok, handle} <-
           Native.await(&Native.cache_open(&1, root, workspace, options[:infrastructure])) do
      {:ok, %__MODULE__{handle: handle}}
    end
  end

  @doc "Stores a binary and returns its digest."
  @spec put_blob(t(), binary()) :: result(Struo.digest())
  def put_blob(%__MODULE__{handle: handle}, bytes) when is_binary(bytes) do
    Native.await(&Native.cache_put_blob(&1, handle, bytes))
  end

  @doc "Stores a file without loading it into memory and returns its digest."
  @spec put_file(t(), Path.t()) :: result(Struo.digest())
  def put_file(%__MODULE__{handle: handle}, path) do
    Native.await(&Native.cache_put_file(&1, handle, path(path)))
  end

  @doc "Stores a file or directory and returns the digest a command's input takes."
  @spec put_tree(t(), Path.t()) :: result(Struo.digest())
  def put_tree(%__MODULE__{handle: handle}, path) do
    Native.await(&Native.cache_put_tree(&1, handle, path(path)))
  end

  @doc "Reads a blob. Content that is not cached is a `:not_found` error."
  @spec get_blob(t(), Struo.digest()) :: result(binary())
  def get_blob(%__MODULE__{handle: handle}, digest) do
    Native.await(&Native.cache_get_blob(&1, handle, digest))
  end

  @doc "Writes a blob to a file and returns its size in bytes."
  @spec get_blob_to_file(t(), Struo.digest(), Path.t()) :: result(non_neg_integer())
  def get_blob_to_file(%__MODULE__{handle: handle}, digest, path) do
    Native.await(&Native.cache_get_blob_to_file(&1, handle, digest, path(path)))
  end

  @doc "Restores a file or directory stored by `put_tree/2` or produced by a command."
  @spec get_tree(t(), Struo.digest(), Path.t()) :: :ok | {:error, Struo.Error.t()}
  def get_tree(%__MODULE__{handle: handle}, digest, path) do
    done(Native.await(&Native.cache_get_tree(&1, handle, digest, path(path))))
  end

  @doc "Returns whether a blob is cached."
  @spec has_blob(t(), Struo.digest()) :: result(boolean())
  def has_blob(%__MODULE__{handle: handle}, digest) do
    Native.await(&Native.cache_has_blob(&1, handle, digest))
  end

  @doc "Saves the result of work your program did under its action digest."
  @spec put_action_result(t(), Struo.digest(), ActionResult.t()) ::
          :ok | {:error, Struo.Error.t()}
  def put_action_result(%__MODULE__{handle: handle}, action, %ActionResult{} = result) do
    done(
      Native.await(&Native.cache_put_action_result(&1, handle, action, Map.from_struct(result)))
    )
  end

  @doc "Returns the result saved under an action digest, or `{:ok, nil}` when there is none."
  @spec get_action_result(t(), Struo.digest()) :: result(ActionResult.t() | nil)
  def get_action_result(%__MODULE__{handle: handle}, action) do
    with {:ok, %{} = result} <-
           Native.await(&Native.cache_get_action_result(&1, handle, action)) do
      {:ok, struct!(ActionResult, result)}
    end
  end

  @doc "Removes a saved result, not the blobs it names, and returns whether there was one."
  @spec forget_action(t(), Struo.digest()) :: result(boolean())
  def forget_action(%__MODULE__{handle: handle}, action) do
    Native.await(&Native.cache_forget_action(&1, handle, action))
  end

  @doc "Counts the entries and bytes in the local cache."
  @spec stats(t()) ::
          result(%{
            blob_count: non_neg_integer(),
            blob_bytes: non_neg_integer(),
            action_count: non_neg_integer(),
            action_bytes: non_neg_integer()
          })
  def stats(%__MODULE__{handle: handle}), do: Native.await(&Native.cache_stats(&1, handle))

  @doc """
  Removes the least recently used local entries until the cache holds at most
  `max_bytes`.

  Entries used within the last hour are kept, so running work does not lose its
  inputs. The command line collects its cache on its own; a service that runs
  for weeks should call this periodically.
  """
  @spec collect_garbage(t(), non_neg_integer()) ::
          result(%{
            bytes_before: non_neg_integer(),
            bytes_after: non_neg_integer(),
            removed: non_neg_integer()
          })
  def collect_garbage(%__MODULE__{handle: handle}, max_bytes)
      when is_integer(max_bytes) and max_bytes >= 0 do
    Native.await(&Native.cache_collect_garbage(&1, handle, max_bytes))
  end

  defp done({:ok, _}), do: :ok
  defp done(error), do: error

  defp path(nil), do: nil
  defp path(path), do: Path.expand(path)
end
