defmodule StruoSite.Comparisons.Comparison do
  @moduledoc false

  @enforce_keys [:slug, :title, :description, :tool, :brings, :evaluate, :reviewed, :order]
  defstruct [
    :slug,
    :title,
    :description,
    :tool,
    :brings,
    :evaluate,
    :reviewed,
    :order,
    :body,
    :markdown,
    faq: []
  ]

  @type t :: %__MODULE__{
          slug: String.t(),
          title: String.t(),
          description: String.t(),
          tool: String.t(),
          brings: String.t(),
          evaluate: String.t(),
          reviewed: Date.t(),
          order: integer(),
          body: String.t(),
          markdown: String.t(),
          faq: [%{question: String.t(), answer: String.t()}]
        }

  @faq_heading "## Frequently asked questions"

  @doc false
  def build(filename, attributes, body) do
    [_frontmatter, markdown] = filename |> File.read!() |> String.split("\n---\n", parts: 2)
    markdown = String.trim(markdown)

    struct!(__MODULE__, %{
      slug: filename |> Path.basename() |> Path.rootname(),
      title: Map.fetch!(attributes, :title),
      description: Map.fetch!(attributes, :description),
      tool: Map.fetch!(attributes, :tool),
      brings: Map.fetch!(attributes, :brings),
      evaluate: Map.fetch!(attributes, :evaluate),
      reviewed: attributes |> Map.fetch!(:reviewed) |> Date.from_iso8601!(),
      order: Map.fetch!(attributes, :order),
      body: body,
      markdown: markdown,
      faq: faq(markdown)
    })
  end

  # The questions under the FAQ heading, as plain text, for FAQPage structured data.
  defp faq(markdown) do
    case String.split(markdown, @faq_heading, parts: 2) do
      [_, section] ->
        [section | _] = String.split(section, ~r/^## /m, parts: 2)

        section
        |> String.split(~r/^### /m, trim: true)
        |> Enum.flat_map(&question/1)

      [_] ->
        []
    end
  end

  defp question(entry) do
    case String.split(entry, "\n", parts: 2) do
      [question, answer] when answer != "" ->
        [%{question: String.trim(question), answer: plain_text(answer)}]

      _ ->
        []
    end
  end

  defp plain_text(markdown) do
    markdown
    |> String.replace(~r/\[([^\]]+)\]\([^)]+\)/, "\\1")
    |> String.replace(~r/[`*]/, "")
    |> String.split()
    |> Enum.join(" ")
  end
end
