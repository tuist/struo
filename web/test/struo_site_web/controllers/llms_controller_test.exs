defmodule StruoSiteWeb.LlmsControllerTest do
  use StruoSiteWeb.ConnCase

  test "GET /llms.txt indexes docs pages as Markdown, grouped like the sidebar", %{conn: conn} do
    body = conn |> get(~p"/llms.txt") |> response(200)
    site = StruoSiteWeb.Endpoint.url()

    assert body =~ ~r/\A# Struo\n\n> /
    assert body =~ "## The language\n"
    assert body =~ "- [Getting started](#{site}/docs-markdown/guide/getting-started): "

    for "/docs/" <> path <- StruoSiteWeb.Docs.paths() do
      assert body =~ "(#{site}/docs-markdown/#{path})", "missing Markdown link: #{path}"
    end

    assert body =~ "## Comparisons\n"
    assert body =~ "(#{site}/compare-markdown/mr-boxington): "

    {connection, _} = :binary.match(body, "/guide/harness)")
    {providers, _} = :binary.match(body, "## Infrastructure")
    assert body =~ "## Providers\n"
    assert body =~ "## Provider contracts\n"
    assert connection < providers
  end
end
