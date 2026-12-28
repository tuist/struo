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
         "Guides and reference for Struo: get started, cache scripts, describe a typed build " <>
           "graph, and connect a remote cache and remote execution.",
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
           adjacent_pages: Sidebar.adjacent_pages(current_slug),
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
    ~H"""
    <.layout current_slug="/docs" tab={:guides} headings={[]} markdown="">
      <div id="docs-overview">
        <section data-part="hero">
          <h1>Struo documentation</h1>
          <p>
            Struo is an automation language. You describe your builds, tests, scripts, and
            workflows once, and people, CI, and coding agents all run them the same way.
          </p>
          <p>
            Remote caching, remote execution, and observability come from the infrastructure
            providers you choose. You can change providers without rewriting your automation.
          </p>
        </section>
        <Containers.cards cards={overview_cards()} heading_level={2} />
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
        <nav data-part="page-navigation" aria-label="Adjacent documentation pages">
          <.link
            :if={@adjacent_pages.previous}
            navigate={@adjacent_pages.previous.slug}
            data-part="previous-page"
          >
            <span>Previous</span>
            <strong>{@adjacent_pages.previous.label}</strong>
          </.link>
          <.link
            :if={@adjacent_pages.next}
            navigate={@adjacent_pages.next.slug}
            data-part="next-page"
          >
            <span>Next</span>
            <strong>{@adjacent_pages.next.label}</strong>
          </.link>
        </nav>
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
        icon: "player_play",
        title: "Getting Started",
        description: "Pick what you want to do, and give its prompt to your agent.",
        href: "/docs/guide/getting-started"
      },
      %{
        icon: "bulb",
        title: "Key Concepts",
        description: "Learn the seven words the guide uses, with one example.",
        href: "/docs/guide/concepts"
      },
      %{
        icon: "file_text",
        title: "Scripts",
        description: "Skip a script when nothing it reads has changed.",
        href: "/docs/guide/scripted"
      },
      %{
        icon: "folders",
        title: "Your Project",
        description: "Find the guide for the kind of project you have.",
        href: "/docs/guide/graph/ecosystems"
      },
      %{
        icon: "parentheses",
        title: "Language",
        description: "Describe what your project is made of and the workflows around it.",
        href: "/docs/guide/language"
      },
      %{
        icon: "server",
        title: "Infrastructure",
        description: "Choose who provides your remote cache and remote execution.",
        href: "/docs/guide/infrastructure"
      },
      %{
        icon: "checkup_list",
        title: "Use Struo in CI",
        description: "Share finished work between CI and your team.",
        href: "/docs/guide/ci"
      },
      %{
        icon: "message_circle",
        title: "Coding Agents",
        description: "Let an agent build, test, and reuse your team's results.",
        href: "/docs/guide/harness"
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
