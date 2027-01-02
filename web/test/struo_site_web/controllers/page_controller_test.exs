defmodule StruoSiteWeb.PageControllerTest do
  use StruoSiteWeb.ConnCase

  test "GET /", %{conn: conn} do
    conn = get(conn, ~p"/")
    response = html_response(conn, 200)

    assert response =~
             "<h1>Remote caching and execution<br>for the projects you already have</h1>"

    assert response =~
             ~s(property="og:title" content="Remote caching and execution for the projects you already have")

    assert response =~ "An open-source language and automation engine"
    assert response =~ "Start with supported project definitions or existing scripts."
    assert response =~ "eligible actions on compatible remote workers."
    assert response =~ "Languages, project adapters, and SDKs"
    assert response =~ "/compare/bazel-alternatives"
    assert response =~ "Built with"
    assert response =~ "Help us find the gaps"
    assert response =~ "Build Struo from the latest sources"
    assert response =~ "https://discord.gg/fTpB5e3rRp"
    assert response =~ ~s(aria-label="GitHub")
    assert response =~ ~s(aria-label="Discord")
  end

  test "GET / includes resource, community, and social links in the footer", %{conn: conn} do
    footer =
      conn
      |> get(~p"/")
      |> html_response(200)
      |> Floki.parse_document!()
      |> Floki.find("footer[data-part=site-footer]")

    assert footer |> Floki.find("h2") |> Enum.map(&Floki.text/1) ==
             ["Resources", "Community", "Socials"]

    for {label, href} <- [
          {"Documentation", "/docs/guide"},
          {"Blog", "/blog"},
          {"Changelog", "/changelog"},
          {"Productivity guide", "/productivity"},
          {"Privacy policy", "/privacy"},
          {"GitHub", "https://github.com/tuist/struo"},
          {"Issues", "https://github.com/tuist/struo/issues"},
          {"Discord", "https://discord.gg/fTpB5e3rRp"},
          {"X", "https://x.com/runstruo"},
          {"LinkedIn", "https://www.linkedin.com/company/runstruo"},
          {"YouTube", "https://www.youtube.com/@struorun"}
        ] do
      assert footer |> Floki.find(~s(a[href="#{href}"])) |> Floki.text() == label
    end
  end

  test "GET / attributes Struo to Tuist in its structured data", %{conn: conn} do
    response = conn |> get(~p"/") |> html_response(200)

    [_, json] = Regex.run(~r{<script type="application/ld\+json">(.*?)</script>}s, response)
    graph = Map.new(Jason.decode!(json)["@graph"], &{&1["@type"], &1})

    assert %{"name" => "Tuist", "url" => "https://tuist.dev", "@id" => tuist} =
             graph["Organization"]

    assert graph["WebSite"]["publisher"] == %{"@id" => tuist}
    assert graph["SoftwareApplication"]["author"] == %{"@id" => tuist}

    assert graph["SoftwareApplication"]["description"] ==
             StruoSiteWeb.Layouts.default_description()

    refute graph["BlogPosting"]
    assert response =~ ~s(<meta name="author" content="Tuist">)
  end

  test "GET /privacy describes the site's own analytics", %{conn: conn} do
    response = conn |> get(~p"/privacy") |> html_response(200)

    assert response =~ "Privacy policy"
    assert response =~ "one-way hash"
    assert response =~ "mailto:contact@tuist.dev"
  end

  test "GET /productivity describes the guide as an article for search and answer engines",
       %{conn: conn} do
    response = conn |> get(~p"/productivity") |> html_response(200)

    assert response =~ ~r{property="og:image" content="[^"]+/images/og/productivity\.jpg"}

    assert response =~ "The cache costs about 12s per job."

    [_, json] = Regex.run(~r{<script type="application/ld\+json">(.*?)</script>}s, response)
    article = Enum.find(Jason.decode!(json)["@graph"], &(&1["@type"] == "Article"))

    assert article["headline"] == "You might not need more compute"
    assert article["datePublished"] == "2026-11-30T00:00:00Z"
    assert article["author"] == %{"@id" => "https://tuist.dev/#organization"}
  end

  test "permanently redirects the removed Connect a Project guide", %{conn: conn} do
    conn = get(conn, "/docs/guide/infrastructure/connect")

    assert redirected_to(conn, 301) ==
             "/docs/guide/infrastructure/tuist#create-and-connect-a-project"
  end

  test "the provider integration guide moved to the reference", %{conn: conn} do
    conn = get(conn, "/docs/guide/infrastructure/providers")
    assert redirected_to(conn, 301) == "/docs/reference/infrastructure/providers"
  end

  test "the Tuist test selection guide moved to the neutral one", %{conn: conn} do
    conn = get(conn, "/docs/guide/infrastructure/tuist-tests")
    assert redirected_to(conn, 301) == "/docs/guide/graph/test-selection"
  end

  test "the unchanged builds guide moved to incremental builds", %{conn: conn} do
    conn = get(conn, "/docs/guide/local-execution/unchanged-builds")
    assert redirected_to(conn, 301) == "/docs/guide/local-execution/incremental-builds"
  end

  test "merged pages redirect to the page that holds them, in both formats", %{conn: conn} do
    for prefix <- ["/docs", "/docs-markdown"],
        {from, to} <- [
          {"guide/graph/starlark", "guide/syntax"},
          {"guide/graph/system-dependencies", "guide/tools"},
          {"guide/scripted/connecting", "guide/scripted"},
          {"reference/checks", "guide/scripted"},
          {"guide/security/access-records", "guide/security/secrets"},
          {"guide/infrastructure/github-actions", "guide/infrastructure/triggers/ci"},
          {"guide/memory/reviews", "guide/memory/evidence"},
          {"reference/infrastructure", "reference/infrastructure/providers"}
        ] do
      assert redirected_to(get(conn, "#{prefix}/#{from}"), 301) == "#{prefix}/#{to}"
    end
  end

  test "Cache CLI redirects to the reference in both formats", %{conn: conn} do
    for prefix <- ["/docs", "/docs-markdown"] do
      response = get(conn, "#{prefix}/guide/scripted/runtime")
      assert redirected_to(response, 301) == "#{prefix}/reference/cache-cli"
    end
  end

  test "the Bazel alternatives guide moved to the comparisons", %{conn: conn} do
    conn = get(conn, "/docs/guide/bazel-alternatives")
    assert redirected_to(conn, 301) == "/compare/bazel-alternatives"

    page = build_conn() |> get("/compare/bazel-alternatives") |> html_response(200)
    assert page =~ ~s(<h2 id="compare-struo-with-bazel-and-buck2">)
  end

  test "removed linter references redirect to the commands that replace them", %{conn: conn} do
    conn = get(conn, "/docs/reference/prelude/ruff_lint")
    assert redirected_to(conn, 301) == "/docs/guide/graph/linting#use-another-linter"
  end

  test "removed execution provider guides redirect to Tuist workers", %{conn: conn} do
    conn = get(conn, "/docs/guide/infrastructure/e2b")

    assert redirected_to(conn, 301) ==
             "/docs/guide/infrastructure/tuist#run-actions-on-tuist-workers"
  end
end
