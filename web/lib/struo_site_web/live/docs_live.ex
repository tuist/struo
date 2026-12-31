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
          <h1>Explore Struo</h1>
          <p>
            A one-line change shouldn't mean a full rebuild. Struo can reuse a build step's
            result when its inputs and settings match an earlier run.
          </p>
          <p>
            Ask your coding agent where you could save time, or choose a task below.
          </p>
          <div>
            <Noora.Button.button
              label="Connect your agent"
              variant="primary"
              navigate="/docs/guide/harness"
            />
          </div>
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
