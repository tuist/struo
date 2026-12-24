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

  @type t :: %__MODULE__{root: Path.t(), targets: [map()] | nil}

  @enforce_keys [:root]
  defstruct [:root, :targets]

  @doc """
  Starts an empty graph whose targets read their files below `root`.

  Outputs go to `.struo/out` in `root`. If `root` holds a `struo.star`, its
  providers, settings and target kinds apply, but not its targets.
  """
  @spec new(Path.t()) :: t()
  def new(root), do: %__MODULE__{root: Path.expand(root), targets: []}

  @doc "Uses the graph `struo build` loads in the directory `root`."
  @spec from_workspace(Path.t()) :: t()
  def from_workspace(root), do: %__MODULE__{root: Path.expand(root)}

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
