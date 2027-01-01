defmodule StruoSiteWeb.DocsLive do
  @moduledoc """
  Serves the documentation: the landing page (`:index`) and every markdown page
  (`:page`). Pages are resolved and rendered by `StruoSiteWeb.Docs`; the shell,
  sidebar, and table of contents come from `StruoSiteWeb.Docs.Components`.
  """
  use Phoenix.LiveView
  use Noora

  import Phoenix.HTML, only: [raw: 1]
  import StruoSiteWeb.Docs.Components

  alias StruoSiteWeb.Docs
  alias StruoSiteWeb.Docs.Containers
  alias StruoSiteWeb.Docs.Markdown
  alias StruoSiteWeb.Docs.OgImage
  alias StruoSiteWeb.Docs.Sidebar
  alias StruoSiteWeb.Endpoint

  @max_description_length 160

  @impl true
  def mount(_params, _session, socket), do: {:ok, socket}

  @impl true
  def handle_params(_params, _uri, %{assigns: %{live_action: :index}} = socket) do
    {:noreply,
     socket
     |> assign(
       page_title: "Documentation",
       current_slug: "/docs",
       tab: :guides,
       headings: [],
       markdown: "",
       not_found: false,
       meta_description:
         "Diagnose slow builds, share a build cache with CI, and find the tests affected by your changes. Try Struo on one task first.",
       canonical_url: Endpoint.url() <> "/docs",
       head_image: og_image_url("index.jpg")
     )}
  end

  def handle_params(params, _uri, socket) do
    segments = params["path"] || []
    current_slug = "/docs/" <> Enum.join(segments, "/")

    case Docs.get_page(segments) do
      {:ok, page} ->
        {:noreply,
         socket
         |> assign(
           page: page,
           status_item: Sidebar.status_item(current_slug),
           edit_href: edit_href(segments),
           slug_id: Enum.join(segments, "-"),
           current_slug: current_slug,
           tab: Sidebar.tab_for_slug(current_slug),
           headings: page.headings,
           markdown: Markdown.portable(page.markdown, Endpoint.url()),
           page_title: page.title || "Documentation",
           not_found: false,
           meta_description: meta_description(page),
           canonical_url: Endpoint.url() <> current_slug,
           markdown_url: Endpoint.url() <> markdown_href(current_slug),
           head_image: og_image_url(OgImage.slug_to_filename(segments))
         )}

      :error ->
        {:noreply,
         socket
         |> assign(
           current_slug: current_slug,
           tab: Sidebar.tab_for_slug(current_slug),
           headings: [],
           markdown: "",
           page_title: "Page not found",
           not_found: true,
           meta_description: nil,
           canonical_url: nil,
           head_image: og_image_url("index.jpg")
         )}
    end
  end

  # A page describes itself with its opening paragraph. One that opens with a
  # table or code is described by its title.
  defp meta_description(%{description: description}) when is_binary(description),
    do: OgImage.summarize(description, @max_description_length)

  defp meta_description(%{title: title}) when is_binary(title),
    do: "#{title}, in the Struo documentation."

  defp meta_description(_page), do: nil

  @impl true
  def render(%{live_action: :index} = assigns) do
    prompt = """
    Where could this project save build time? Inspect its build and CI files and show me one step we could skip or reuse. Explain what would make it run again.

    Use https://struo.run/docs-markdown/guide/graph/ecosystems to check project support. If Struo MCP is connected, use struo_query_workspace and confirm the project path matches. Distinguish what you verified from what you'd need to measure. Don't run builds, change files or access secrets.
    """

    assigns = assign(assigns, :prompt, prompt)

    ~H"""
    <.layout current_slug="/docs" tab={:guides} headings={[]} markdown="">
      <div id="docs-overview" phx-hook="DocsContent">
        <section data-part="hero">
          <div data-part="intro">
            <h1>Struo documentation</h1>
            <p>
              A one-line change shouldn't mean a full rebuild. Find out which steps your
              project can skip, which tests need to run and what you can reuse from CI.
            </p>
            <div data-part="actions">
              <Noora.Button.button
                label="Connect your agent"
                variant="primary"
                navigate="/docs/guide/harness"
              />
              <.link navigate="/docs/guide/getting-started#installation">Install Struo →</.link>
            </div>
          </div>
          <div data-prose>
            <Containers.cards
              style="::: cards prompt"
              cards={[
                %{
                  title: "How Struo reads your project",
                  href: "/docs/guide",
                  prompt: @prompt
                }
              ]}
            />
          </div>
        </section>
        <h2>What do you want to do?</h2>
        <Containers.cards cards={overview_cards()} heading_level={3} />
        <nav data-part="topics" aria-label="Browse documentation">
          <.link navigate="/docs/guide/graph/ecosystems">Project types</.link>
          <.link navigate="/docs/guide/language">Language</.link>
          <.link navigate="/docs/guide/infrastructure">Infrastructure</.link>
          <.link navigate="/docs/guide/security">Security</.link>
          <.link navigate="/docs/guide/sdk">SDKs</.link>
          <.link navigate="/docs/examples">Try an example →</.link>
        </nav>
      </div>
    </.layout>
    """
  end

  def render(%{not_found: true} = assigns) do
    ~H"""
    <.layout current_slug={@current_slug} tab={@tab} headings={[]} markdown="">
      <article data-prose>
        <h1>Page not found</h1>
        <p>We could not find a documentation page at <code>{@current_slug}</code>.</p>
        <p><.link navigate="/docs">Back to the documentation home</.link></p>
      </article>
    </.layout>
    """
  end

  def render(assigns) do
    ~H"""
    <.layout
      current_slug={@current_slug}
      tab={@tab}
      headings={@headings}
      markdown={@markdown}
    >
      <article id={"docs-body-#{@slug_id}"} data-prose phx-hook="DocsContent">
        <%= if @status_item do %>
          <% [title, body] = split_title(@page.html) %>
          {raw(title)}
          <.toolchain_status item={@status_item} />
          {raw(body)}
        <% else %>
          {raw(@page.html)}
        <% end %>
      </article>
      <footer id="docs-page-footer">
        <div data-part="markdown-link">
          <span>View</span>
          <.link_button
            label="as Markdown"
            variant="primary"
            size="large"
            href={markdown_href(@current_slug)}
          />
        </div>
        <div :if={@edit_href} data-part="edit-row">
          <.link_button
            label="Edit this page"
            variant="primary"
            size="large"
            href={@edit_href}
          >
            <:icon_left><.icon name="pencil" /></:icon_left>
          </.link_button>
        </div>
      </footer>
    </.layout>
    """
  end

  defp overview_cards do
    [
      %{
        icon: "folders",
        title: "Skip unchanged work",
        description:
          "Edit one library and reuse the parts of your build that don't depend on it.",
        href: "/docs/guide/local-execution/incremental-builds"
      },
      %{
        icon: "users",
        title: "Share a build cache with CI",
        description: "Reuse what a teammate or a previous CI job built, even on a fresh machine.",
        href: "/docs/guide/ci"
      },
      %{
        icon: "checkup_list",
        title: "Run affected tests",
        description: "See which tests depend on the files you changed before you run them.",
        href: "/docs/guide/graph/test-selection"
      },
      %{
        icon: "file_text",
        title: "Reuse script results",
        description: "Restore the files a script produced when its inputs haven't changed.",
        href: "/docs/guide/scripted"
      },
      %{
        icon: "server",
        title: "Build remotely",
        description: "Send a build to a more powerful machine or a different operating system.",
        href: "/docs/guide/infrastructure/remote-execution"
      },
      %{
        icon: "reload",
        title: "Automate a workflow",
        description: "Run checks, retry a step, or pause for a teammate's decision.",
        href: "/docs/guide/loops"
      }
    ]
  end

  # The status notice sits right under the page title.
  defp split_title(html) do
    case String.split(html, "</h1>", parts: 2) do
      [title, body] -> [title <> "</h1>", body]
      [body] -> ["", body]
    end
  end

  defp og_image_url(filename), do: StruoSiteWeb.Endpoint.url() <> "/docs/og/" <> filename

  defp markdown_href("/docs/" <> rest), do: "/docs-markdown/" <> rest
  defp markdown_href(_), do: "/docs-markdown"

  defp edit_href(["reference", "cli" | _]), do: nil
  defp edit_href(["reference", "mcp", "tools"]), do: nil
  defp edit_href(["reference", "events"]), do: nil

  defp edit_href(segments) do
    {:ok, source} = Docs.source_path(segments)
    relative = Path.relative_to(source, Docs.root())
    "https://github.com/tuist/struo/edit/main/web/priv/docs/#{relative}"
  end
end
