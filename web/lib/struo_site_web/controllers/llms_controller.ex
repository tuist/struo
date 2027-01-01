defmodule StruoSiteWeb.LlmsController do
  @moduledoc """
  Serves `/llms.txt`: the documentation index in the https://llmstxt.org format,
  so coding agents and answer engines find each page's Markdown source and what
  it covers. Sections and order follow the docs sidebar.
  """
  use StruoSiteWeb, :controller

  alias StruoSite.Comparisons
  alias StruoSiteWeb.Docs
  alias StruoSiteWeb.Docs.OgImage
  alias StruoSiteWeb.Docs.Sidebar
  alias StruoSiteWeb.Endpoint
  alias StruoSiteWeb.Layouts

  def index(conn, _params) do
    conn
    |> put_resp_content_type("text/plain")
    |> send_resp(200, render_index())
  end

  defp render_index do
    sections =
      Enum.map_join(Sidebar.groups(), "\n", fn group ->
        links =
          group
          |> Sidebar.pages()
          |> Enum.flat_map(&link/1)

        if links == [], do: "", else: "## #{group.label}\n\n#{Enum.join(links, "\n")}\n"
      end)

    """
    # Struo

    > #{Layouts.default_description()}

    If your MCP server offers `struo_search_docs` and `struo_read_docs`, use them for the installed version's documentation.
    Before inspecting a project, call `struo_query_workspace` to check the project path and loading errors.
    Start with [Users](#{Endpoint.url()}/docs-markdown/guide) for project setup,
    [Providers](#{Endpoint.url()}/docs-markdown/reference/infrastructure/providers) to implement a service,
    [Examples](#{Endpoint.url()}/docs-markdown/examples) for runnable checks, or
    [Reference](#{Endpoint.url()}/docs-markdown/reference) for exact commands, settings and tools.

    #{sections}
    #{comparisons()}\
    """
  end

  defp comparisons do
    links =
      Enum.map_join(Comparisons.all(), "\n", fn comparison ->
        "- [#{comparison.title}](#{Endpoint.url()}/compare-markdown/#{comparison.slug}): " <>
          comparison.description
      end)

    "## Comparisons\n\n#{links}\n"
  end

  defp link(%{slug: "/docs/" <> path, label: label}) do
    case Docs.get_page(String.split(path, "/")) do
      {:ok, page} ->
        url = Endpoint.url() <> "/docs-markdown/" <> path
        title = page.title || label

        description =
          if page.description, do: ": " <> OgImage.summarize(page.description, 200), else: ""

        ["- [#{title}](#{url})#{description}"]

      :error ->
        []
    end
  end
end
