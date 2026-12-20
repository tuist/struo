defmodule StruoSiteWeb.StructuredData do
  @moduledoc """
  The schema.org description every page carries in its head. It names Tuist as
  the organization that makes and publishes Struo, so search engines attribute
  the site, the software, and its blog posts to Tuist.
  """

  alias StruoSiteWeb.Docs.Sidebar
  alias StruoSiteWeb.Endpoint
  alias StruoSiteWeb.Layouts

  @organization_id "https://tuist.dev/#organization"
  @repository "https://github.com/tuist/struo"

  @doc "The JSON-LD graph for a page, as text that is safe inside a script element."
  def json_ld(assigns) do
    site = Endpoint.url()

    graph =
      [organization(), website(site), software(site)] ++
        article(assigns, site) ++
        docs_page(assigns, site) ++ breadcrumbs(assigns, site) ++ faq_page(assigns, site)

    Jason.encode!(%{"@context" => "https://schema.org", "@graph" => graph}, escape: :html_safe)
  end

  defp organization do
    %{
      "@type" => "Organization",
      "@id" => @organization_id,
      "name" => "Tuist",
      "url" => "https://tuist.dev",
      "sameAs" => ["https://github.com/tuist"]
    }
  end

  defp website(site) do
    %{
      "@type" => "WebSite",
      "@id" => site <> "/#website",
      "name" => "Struo",
      "alternateName" => "Struo by Tuist",
      "url" => site <> "/",
      "publisher" => %{"@id" => @organization_id}
    }
  end

  defp software(site) do
    %{
      "@type" => "SoftwareApplication",
      "@id" => site <> "/#software",
      "name" => "Struo",
      "url" => site <> "/",
      "description" => Layouts.default_description(),
      "applicationCategory" => "DeveloperApplication",
      "isAccessibleForFree" => true,
      "license" => "https://opensource.org/license/mit",
      "sameAs" => [@repository],
      "author" => %{"@id" => @organization_id},
      "publisher" => %{"@id" => @organization_id}
    }
  end

  defp article(%{og_type: "article", conn: conn} = assigns, site) do
    url = assigns[:canonical_url] || site <> conn.request_path

    authors =
      for author <- assigns[:authors] || [], do: %{"@type" => "Person", "name" => author.name}

    [
      %{
        "@type" => assigns[:schema_type] || "BlogPosting",
        "@id" => url <> "#article",
        "url" => url,
        "headline" => assigns[:page_title],
        "description" => assigns[:meta_description],
        "datePublished" => assigns[:published_time],
        "author" => if(authors == [], do: %{"@id" => @organization_id}, else: authors),
        "publisher" => %{"@id" => @organization_id},
        "isPartOf" => %{"@id" => site <> "/#website"}
      }
      |> put_present("dateModified", assigns[:modified_time])
    ]
  end

  defp article(_assigns, _site), do: []

  defp put_present(map, _key, nil), do: map
  defp put_present(map, key, value), do: Map.put(map, key, value)

  # Marketing pages that sit in a section, such as a comparison under /compare,
  # list their trail as `{name, path}` pairs.
  defp breadcrumbs(%{breadcrumbs: [_ | _] = trail, conn: conn} = assigns, site) do
    url = assigns[:canonical_url] || site <> conn.request_path

    crumbs =
      trail
      |> Enum.with_index(1)
      |> Enum.map(fn {{name, path}, position} ->
        %{"@type" => "ListItem", "position" => position, "name" => name, "item" => site <> path}
      end)

    [%{"@type" => "BreadcrumbList", "@id" => url <> "#breadcrumb", "itemListElement" => crumbs}]
  end

  defp breadcrumbs(_assigns, _site), do: []

  defp faq_page(%{faq: [_ | _] = faq, conn: conn} = assigns, site) do
    url = assigns[:canonical_url] || site <> conn.request_path

    questions =
      Enum.map(faq, fn %{question: question, answer: answer} ->
        %{
          "@type" => "Question",
          "name" => question,
          "acceptedAnswer" => %{"@type" => "Answer", "text" => answer}
        }
      end)

    [%{"@type" => "FAQPage", "@id" => url <> "#faq", "url" => url, "mainEntity" => questions}]
  end

  defp faq_page(_assigns, _site), do: []

  # A documentation page is a technical article placed in the docs hierarchy, so
  # search engines and answer engines can show where it sits.
  defp docs_page(%{canonical_url: url, current_slug: "/docs/" <> _ = slug} = assigns, site)
       when is_binary(url) do
    trail = Enum.filter(Sidebar.trail(slug), & &1.slug)

    crumbs =
      [%{label: "Documentation", slug: "/docs"} | trail]
      |> Enum.with_index(1)
      |> Enum.map(fn {crumb, position} ->
        %{
          "@type" => "ListItem",
          "position" => position,
          "name" => crumb.label,
          "item" => site <> crumb.slug
        }
      end)

    [
      %{
        "@type" => "TechArticle",
        "@id" => url <> "#article",
        "url" => url,
        "headline" => assigns[:page_title],
        "description" => assigns[:meta_description],
        "inLanguage" => "en",
        "about" => %{"@id" => site <> "/#software"},
        "author" => %{"@id" => @organization_id},
        "publisher" => %{"@id" => @organization_id},
        "isPartOf" => %{"@id" => site <> "/#website"}
      },
      %{"@type" => "BreadcrumbList", "@id" => url <> "#breadcrumb", "itemListElement" => crumbs}
    ]
  end

  defp docs_page(_assigns, _site), do: []
end
