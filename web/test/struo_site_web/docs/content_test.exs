defmodule StruoSiteWeb.Docs.ContentTest do
  use ExUnit.Case, async: true

  alias StruoSiteWeb.Docs
  alias StruoSiteWeb.Docs.MovedHeadings
  alias StruoSiteWeb.Docs.Sidebar

  test "every documentation page appears in exactly one sidebar" do
    slugs =
      Sidebar.groups()
      |> Enum.flat_map(&Sidebar.pages/1)
      |> Enum.map(& &1.slug)

    assert length(slugs) == length(Enum.uniq(slugs)), "duplicate sidebar pages"

    for slug <- slugs do
      assert {:ok, _} = Docs.source_path(segments(slug)), "missing sidebar page: #{slug}"
    end

    for file <- Path.wildcard(Path.join(Docs.root(), "**/*.md")) do
      slug = page_slug(file)

      assert slug in slugs, "published page is absent from navigation: #{slug}"
    end
  end

  test "documentation links resolve to pages and existing anchors" do
    pages =
      Map.new(Path.wildcard(Path.join(Docs.root(), "**/*.md")), fn file ->
        {:ok, page} = Docs.get_page(segments(page_slug(file)))
        tree = Floki.parse_fragment!(page.html)

        if page_slug(file) != "/docs/guide" do
          assert [_] = Floki.find(tree, "h2#read-next")
          related = Floki.attribute(tree, "#read-next ~ * a", "href")
          assert length(Enum.uniq(related)) >= 2, file
          refute page_slug(file) in related, file
        end

        {file,
         %{
           links: Floki.attribute(tree, "a", "href"),
           ids: MapSet.new(Floki.attribute(tree, "[id]", "id"))
         }}
      end)

    failures =
      for {source, page} <- pages,
          href <- page.links,
          uri = URI.merge("https://docs.example.invalid" <> page_slug(source), href),
          uri.host == "docs.example.invalid",
          is_binary(uri.path),
          String.starts_with?(uri.path, "/docs/"),
          failure = link_failure(pages, uri),
          not is_nil(failure) do
        "#{Path.relative_to(source, Docs.root())}: #{failure} #{href}"
      end

    assert failures == [], Enum.join(failures, "\n")
  end

  test "moved headings are gone from their page and lead to existing sections" do
    ids = fn slug ->
      {:ok, page} = Docs.get_page(segments(slug))
      page.html |> Floki.parse_fragment!() |> Floki.attribute("[id]", "id")
    end

    failures =
      for page <- MovedHeadings.pages(),
          slug = "/docs/" <> page,
          {heading, to} <- MovedHeadings.for_page(slug),
          uri = URI.parse(to),
          heading in ids.(slug) or (uri.fragment && uri.fragment not in ids.(uri.path)) do
        "#{slug}##{heading} -> #{to}"
      end

    assert failures == [], Enum.join(failures, "\n")
  end

  defp link_failure(pages, uri) do
    case Docs.source_path(segments(uri.path)) do
      {:ok, destination} ->
        anchor_failure(pages[destination], uri.fragment)

      :error ->
        "missing page"
    end
  end

  defp anchor_failure(_page, fragment) when fragment in [nil, ""], do: nil

  defp anchor_failure(page, fragment) do
    if !MapSet.member?(page.ids, URI.decode(fragment)), do: "missing anchor"
  end

  defp page_slug(file) do
    "/docs/" <>
      (file
       |> Path.relative_to(Docs.root())
       |> String.replace_suffix(".md", "")
       |> String.replace_suffix("/index", ""))
  end

  defp segments("/docs/" <> path), do: String.split(path, "/", trim: true)
end
