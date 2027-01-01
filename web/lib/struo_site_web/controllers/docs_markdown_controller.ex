defmodule StruoSiteWeb.DocsMarkdownController do
  @moduledoc """
  Serves the markdown source of a documentation page.

  Useful for "view as markdown" links and for tools or agents that prefer the
  source over rendered HTML. Path resolution and traversal safety are handled by
  `StruoSiteWeb.Docs`.
  """
  use StruoSiteWeb, :controller

  alias StruoSiteWeb.Docs
  alias StruoSiteWeb.Docs.Markdown
  alias StruoSiteWeb.Endpoint

  def show(conn, params) do
    segments = params["path"] || []

    case Docs.source_path(segments) do
      {:ok, file} ->
        conn
        |> put_resp_content_type("text/markdown")
        |> send_resp(200, file |> Docs.Reading.source() |> Markdown.portable(Endpoint.url()))

      :error ->
        conn
        |> put_resp_content_type("text/plain")
        |> send_resp(404, "Not found")
    end
  end
end
