defmodule Struo.Graph do
  @moduledoc """
  Targets to build and how they depend on each other.

  Describe a graph in Elixir with `new/1` and `target/4`, or use the one a Struo
  workspace declares with `from_workspace/1`. Build either with `Struo.Build`.

      graph =
        Struo.Graph.new("/srv/jobs/42")
        |> Struo.Graph.target(:genrule, "words",
          srcs: ["words.txt"],
          outs: ["sorted.txt"],
          cmd: "sort $< > $@"
        )
        |> Struo.Graph.target(:genrule, "count",
          srcs: ["./words"],
          outs: ["count.txt"],
          cmd: "wc -l < $< > $@"
        )

  A target takes the same kinds and arguments as in `struo.star`, and has the
  same cache key as one declared there, so a service and the `struo` command line
  reuse each other's results.
  """

  @type t :: %__MODULE__{root: Path.t() | nil, hosted: map() | nil, targets: [map()] | nil}

  @enforce_keys [:root]
  defstruct [:root, :hosted, :targets]

  @doc """
  Starts an empty graph whose targets read their files below `root`.

  Outputs go to `.struo/out` in `root`. If `root` holds a `struo.star`, its
  providers, settings and target kinds apply, but not its targets.
  """
  @spec new(Path.t()) :: t()
  def new(root), do: %__MODULE__{root: Path.expand(root), targets: []}

  @doc "Loads a workspace directory or its struo.star file. `root` in the graph is the directory."
  @spec from_workspace(Path.t()) :: t()
  def from_workspace(path) do
    path = Path.expand(path)
    manifest? = Path.basename(path) == "struo.star" and File.regular?(path)
    %__MODULE__{root: if(manifest?, do: Path.dirname(path), else: path)}
  end

  @doc "Evaluates source as struo.star with named modules and inputs from files."
  @spec from_starlark(String.t(), map()) :: t()
  def from_starlark(source, files \\ %{}) when is_binary(source) and is_map(files) do
    if Map.has_key?(files, "struo.star"), do: raise(ArgumentError, "supply struo.star only once")
    from_files(Map.put(files, "struo.star", source))
  end

  @doc "Loads a trusted snapshot's struo.star, or starts an empty graph if absent. Requires a cache."
  @spec from_files(%{optional(String.t()) => binary() | map()}) :: t()
  def from_files(files) when is_map(files) do
    entries = Map.new(files, fn {path, file} -> {path, entry(file)} end)
    targets = if Map.has_key?(files, "struo.star"), do: nil, else: []
    %__MODULE__{root: nil, hosted: %{version: 1, files: entries}, targets: targets}
  end

  defp entry(file) when is_binary(file) do
    if String.valid?(file), do: file, else: %{base64: Base.encode64(file)}
  end

  defp entry(file), do: file

  @doc """
  Adds a target.

  The part of `name` before its last `/` is the directory its files are relative
  to. `arguments` are the ones the kind takes in `struo.star`, with maps for
  dictionaries. Another target of the same directory is `"./name"`, and one
  elsewhere is `"directory/name"`.
  """
  @spec target(t(), atom() | String.t(), String.t(), keyword() | map()) :: t()
  def target(%__MODULE__{targets: targets} = graph, kind, name, arguments \\ [])
      when is_list(targets) do
    target = Enum.into(arguments, %{kind: to_string(kind), name: name})
    %{graph | targets: targets ++ [target]}
  end
end
