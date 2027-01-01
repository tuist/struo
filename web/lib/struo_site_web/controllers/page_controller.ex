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

  @moved_pages Map.merge(
                 %{
                   "/docs" => "/docs/guide",
                   "/docs-markdown" => "/docs-markdown/guide",
                   "/docs/guide/scripted/verification" => "/docs/reference/checks",
                   "/docs/guide/security" => "/docs/guide/security/secrets",
                   "/docs/guide/memory" => "/docs/guide/memory/evidence",
                   "/docs-markdown/guide/scripted/verification" =>
                     "/docs-markdown/reference/checks",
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
                   "/docs/guide/scripted/tools" => "/docs/guide/scripted/dependencies",
                   "/docs/guide/scripted/runtime" => "/docs/reference/cache-cli",
                   "/docs-markdown/guide/scripted/runtime" =>
                     "/docs-markdown/reference/cache-cli",
                   "/docs/guide/scripted/checks" => "/docs/reference/checks",
                   "/docs/guide/infrastructure/sprites" =>
                     "/docs/guide/infrastructure#available-providers"
                 },
                 Map.new(
                   @removed_execution_providers,
                   &{"/docs/guide/infrastructure/#{&1}",
                    "/docs/guide/infrastructure/tuist#run-actions-on-tuist-workers"}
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
