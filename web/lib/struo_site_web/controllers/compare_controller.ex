defmodule StruoSiteWeb.CompareController do
  use StruoSiteWeb, :controller

  alias StruoSite.Comparisons
  alias StruoSiteWeb.Endpoint

  @index_title "Compare Struo with Cargo, mr boxington, sccache, Bazel, and Buck2"
  @index_description "How Struo compares with the tools teams evaluate it against for Rust " <>
                       "and multi-language builds: what each does well, where each is faster, " <>
                       "and how to test them on your own project."

  def index(conn, _params) do
    conn
    |> assign(:page_title, @index_title)
    |> assign(:meta_description, @index_description)
    |> assign(:og_image, "/images/og/compare.jpg")
    |> assign(:markdown_path, "/compare-markdown")
    |> assign(:breadcrumbs, [{"Compare", "/compare"}])
    |> assign(:comparisons, Comparisons.all())
    |> render(:index)
  end

  def show(conn, %{"slug" => slug}) do
    case Comparisons.get(slug) do
      nil ->
        not_found(conn)

      comparison ->
        conn
        |> assign(:page_title, comparison.title)
        |> assign(:meta_description, comparison.description)
        |> assign(:og_type, "article")
        |> assign(:schema_type, "TechArticle")
        |> assign(:og_image, "/images/og/compare-#{comparison.slug}.jpg")
        |> assign(:published_time, Date.to_iso8601(comparison.reviewed) <> "T00:00:00Z")
        |> assign(:modified_time, Date.to_iso8601(comparison.reviewed) <> "T00:00:00Z")
        |> assign(:markdown_path, "/compare-markdown/#{comparison.slug}")
        |> assign(:faq, comparison.faq)
        |> assign(:breadcrumbs, [
          {"Compare", "/compare"},
          {comparison.tool, "/compare/#{comparison.slug}"}
        ])
        |> assign(:comparison, comparison)
        |> render(:show)
    end
  end

  def markdown(conn, params) do
    case params["slug"] do
      nil -> send_markdown(conn, index_markdown())
      slug -> markdown_for(conn, Comparisons.get(slug))
    end
  end

  defp markdown_for(conn, nil) do
    conn
    |> put_resp_content_type("text/plain")
    |> send_resp(404, "Not found")
  end

  defp markdown_for(conn, comparison) do
    send_markdown(conn, "# #{comparison.title}\n\n#{absolute_links(comparison.markdown)}\n")
  end

  defp send_markdown(conn, markdown) do
    conn
    |> put_resp_content_type("text/markdown")
    |> send_resp(200, markdown)
  end

  defp index_markdown do
    rows =
      Enum.map_join(Comparisons.all(), "\n", fn comparison ->
        "| [Struo vs #{comparison.tool}](#{Endpoint.url()}/compare-markdown/#{comparison.slug}) " <>
          "| #{comparison.brings} | #{comparison.evaluate} |"
      end)

    """
    # #{@index_title}

    #{@index_description}

    | Comparison | What the alternative brings | What to evaluate |
    | --- | --- | --- |
    #{rows}

    Each page is written by the Struo team from each tool's own documentation and
    from benchmark runs kept in the Struo repository. Each says where the other
    tool is faster or does something Struo does not.
    """
  end

  # Markdown served to agents has no page to resolve site-relative links against.
  defp absolute_links(markdown), do: String.replace(markdown, "](/", "](#{Endpoint.url()}/")

  defp not_found(conn) do
    conn
    |> put_status(:not_found)
    |> put_view(StruoSiteWeb.ErrorHTML)
    |> render(:"404")
  end
end
