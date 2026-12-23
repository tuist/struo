defmodule StruoSiteWeb.ChangelogControllerTest do
  use StruoSiteWeb.ConnCase, async: true

  test "documentation links in entries open a page", %{conn: conn} do
    paths =
      conn
      |> get("/changelog")
      |> html_response(200)
      |> Floki.parse_document!()
      |> Floki.attribute("a", "href")
      |> Enum.filter(&String.starts_with?(&1, ["/docs/", "/guide", "/reference"]))
      |> Enum.map(&URI.parse(&1).path)
      |> Enum.uniq()

    assert "/docs/reference/infrastructure/cache" in paths

    broken = Enum.reject(paths, &(get(conn, &1).status in [200, 301]))
    assert broken == []
  end
end
