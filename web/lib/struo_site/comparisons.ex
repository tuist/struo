defmodule StruoSite.Comparisons do
  @moduledoc """
  Compiles the comparison pages under `priv/compare/*.md` into the application.
  Each page compares Struo with one tool people evaluate it against.
  """

  use NimblePublisher,
    build: StruoSite.Comparisons.Comparison,
    from: Application.app_dir(:struo_site, "priv/compare/*.md"),
    as: :comparisons,
    html_converter: StruoSite.Blog.MarkdownConverter

  alias StruoSite.Comparisons.Comparison

  @comparisons Enum.sort_by(@comparisons, & &1.order)

  @spec all() :: [Comparison.t()]
  def all, do: @comparisons

  @spec get(String.t()) :: Comparison.t() | nil
  def get(slug), do: Enum.find(all(), &(&1.slug == slug))

  @doc "The most recent review date across all comparisons."
  @spec last_reviewed() :: Date.t()
  def last_reviewed, do: all() |> Enum.map(& &1.reviewed) |> Enum.max(Date)
end
