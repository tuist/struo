defmodule StruoSiteWeb.PageController do
  use StruoSiteWeb, :controller

  def home(conn, _params) do
    conn
    |> assign(:page_title, "Remote caching and execution for the projects you already have")
    |> assign(:meta_description, StruoSiteWeb.Layouts.default_description())
    |> assign(:og_image, "/images/og/home.jpg")
    |> render(:home)
  end

  def productivity(conn, _params) do
    conn
    |> assign(:page_title, "You might not need more compute")
    |> assign(:og_type, "article")
    |> assign(:schema_type, "Article")
    |> assign(:og_image, "/images/og/productivity.jpg")
    |> assign(:published_time, "2026-11-30T00:00:00Z")
    |> assign(
      :meta_description,
      "Bigger runners, more cores, and a cache step in CI often cost more than they save. " <>
        "A field guide to using the compute you have smarter, in the age of agents."
    )
    |> render(:productivity)
  end

  def privacy(conn, _params) do
    conn
    |> assign(:page_title, "Privacy policy")
    |> assign(
      :meta_description,
      "What struo.run collects when you read it: page views counted without cookies or " <>
        "any identifier stored on your device."
    )
    |> render(:privacy)
  end

  @removed_execution_providers ~w(blaxel boat cloudflare daytona docker e2b langsmith
    microsandbox northflank opensandbox runloop tensorlake together vercel)

  @removed_lint_kinds ~w(ruff_lint eslint_lint golangci_lint swiftlint_lint detekt_lint
    credo_lint rubocop_lint sarif_lint)

  # Pages that became part of another one, moved in both formats.
  @merged_pages %{
    "guide/graph/starlark" => "guide/syntax",
    "guide/graph/system-dependencies" => "guide/tools",
    "guide/scripted/caching" => "guide/scripted",
    "guide/scripted/connecting" => "guide/scripted",
    "guide/scripted/dependencies" => "guide/tools",
    "guide/security/access-records" => "guide/security/secrets",
    "guide/local-execution/terminal-controls" => "reference",
    "guide/local-execution/sound" => "reference",
    "guide/infrastructure/github-actions" => "guide/infrastructure/triggers/ci",
    "guide/infrastructure/buildkite" => "guide/infrastructure/triggers/ci",
    "guide/memory/reviews" => "guide/memory/evidence",
    "reference/checks" => "guide/scripted",
    "reference/memory" => "guide/memory/evidence",
    "reference/infrastructure" => "reference/infrastructure/providers"
  }

  @moved_pages Map.merge(
                 %{
                   "/docs" => "/docs/guide",
                   "/docs-markdown" => "/docs-markdown/guide",
                   "/docs/guide/scripted/verification" => "/docs/guide/scripted",
                   "/docs/guide/security" => "/docs/guide/security/secrets",
                   "/docs/guide/memory" => "/docs/guide/memory/evidence",
                   "/docs-markdown/guide/scripted/verification" =>
                     "/docs-markdown/guide/scripted",
                   "/docs-markdown/guide/security" => "/docs-markdown/guide/security/secrets",
                   "/docs-markdown/guide/memory" => "/docs-markdown/guide/memory/evidence",
                   "/docs/guide/agent-playbook" => "/docs/guide/harness",
                   "/docs-markdown/guide/agent-playbook" => "/docs-markdown/guide/harness",
                   "/docs/guide/bazel-alternatives" => "/compare/bazel-alternatives",
                   "/docs-markdown/guide/bazel-alternatives" =>
                     "/compare-markdown/bazel-alternatives",
                   "/docs/guide/infrastructure/connect" =>
                     "/docs/guide/infrastructure/tuist#create-and-connect-a-project",
                   "/docs/guide/infrastructure/providers" =>
                     "/docs/reference/infrastructure/providers",
                   "/docs/guide/infrastructure/tuist-tests" => "/docs/guide/graph/test-selection",
                   "/docs/guide/local-execution/unchanged-builds" =>
                     "/docs/guide/local-execution/incremental-builds",
                   "/docs/guide/scripted/tools" => "/docs/guide/tools",
                   "/docs/guide/scripted/runtime" => "/docs/reference/cache-cli",
                   "/docs-markdown/guide/scripted/runtime" =>
                     "/docs-markdown/reference/cache-cli",
                   "/docs/guide/scripted/checks" => "/docs/guide/scripted",
                   "/docs/guide/infrastructure/sprites" =>
                     "/docs/guide/infrastructure#available-providers"
                 },
                 Map.new(
                   @removed_execution_providers,
                   &{"/docs/guide/infrastructure/#{&1}",
                    "/docs/guide/infrastructure/tuist#run-actions-on-tuist-workers"}
                 )
                 |> Map.merge(
                   for prefix <- ["/docs", "/docs-markdown"],
                       {from, to} <- @merged_pages,
                       into: %{} do
                     {"#{prefix}/#{from}", "#{prefix}/#{to}"}
                   end
                 )
                 |> Map.merge(
                   Map.new(
                     @removed_lint_kinds,
                     &{"/docs/reference/prelude/#{&1}",
                      "/docs/guide/graph/linting#use-another-linter"}
                   )
                 )
               )

  def moved_paths, do: Map.keys(@moved_pages)

  def moved(conn, _params) do
    conn
    |> put_status(:moved_permanently)
    |> redirect(to: Map.fetch!(@moved_pages, conn.request_path))
  end
end
