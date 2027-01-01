defmodule StruoSiteWeb.CompareControllerTest do
  use StruoSiteWeb.ConnCase

  alias StruoSiteWeb.Endpoint

  test "GET /compare links every comparison", %{conn: conn} do
    response = conn |> get(~p"/compare") |> html_response(200)

    for slug <- ~w(mr-boxington cargo sccache bazel buck2 bazel-alternatives) do
      assert response =~ ~s(href="/compare/#{slug}")
    end
  end

  test "GET /compare/:slug describes the comparison for crawlers", %{conn: conn} do
    response = conn |> get(~p"/compare/mr-boxington") |> html_response(200)

    assert response =~ "<h1>Struo vs mr boxington (mbx): Rust build caching compared</h1>"

    assert response =~
             ~s(<link rel="alternate" type="text/markdown" href="#{Endpoint.url()}/compare-markdown/mr-boxington">)

    [_, json] = Regex.run(~r{<script type="application/ld\+json">(.*?)</script>}s, response)
    graph = Jason.decode!(json)["@graph"]

    article = Enum.find(graph, &(&1["@type"] == "TechArticle"))
    assert article["dateModified"] == "2026-12-20T00:00:00Z"

    faq = Enum.find(graph, &(&1["@type"] == "FAQPage"))
    questions = Enum.map(faq["mainEntity"], & &1["name"])
    assert "Does mr boxington support remote execution?" in questions

    answer =
      Enum.find(
        faq["mainEntity"],
        &(&1["name"] == "Do I have to stop running cargo to use Struo?")
      )

    assert answer["acceptedAnswer"]["text"] =~ "every other Cargo command runs Cargo unchanged"
    refute answer["acceptedAnswer"]["text"] =~ "]("

    breadcrumb = Enum.find(graph, &(&1["@type"] == "BreadcrumbList"))

    assert Enum.map(breadcrumb["itemListElement"], & &1["item"]) == [
             Endpoint.url() <> "/compare",
             Endpoint.url() <> "/compare/mr-boxington"
           ]
  end

  test "GET /compare/:slug returns not found for an unknown comparison", %{conn: conn} do
    assert conn |> get(~p"/compare/unknown") |> html_response(404) =~ "Not Found"
  end

  test "GET /compare-markdown/:slug serves the page as Markdown with absolute links", %{
    conn: conn
  } do
    conn = get(conn, ~p"/compare-markdown/cargo")
    body = response(conn, 200)

    assert get_resp_header(conn, "content-type") == ["text/markdown; charset=utf-8"]
    assert body =~ ~r/\A# Struo vs Cargo/
    assert body =~ "](#{Endpoint.url()}/docs/guide/graph/rust)"
    refute body =~ "](/"
  end

  test "GET /compare-markdown indexes the comparisons", %{conn: conn} do
    body = conn |> get(~p"/compare-markdown") |> response(200)

    assert body =~ "[Struo vs Buck2](#{Endpoint.url()}/compare-markdown/buck2)"
  end
end
