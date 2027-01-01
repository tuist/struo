defmodule StruoSiteWeb.Docs.MarkdownTest do
  use ExUnit.Case, async: true

  alias StruoSiteWeb.Docs.Markdown

  test "extracts the title and headings" do
    result = Markdown.render("# Getting Started\n\n## First\n\n### Second")

    assert result.title == "Getting Started"
    assert [%{level: 2, id: "first", text: "First"}, %{level: 3, id: "second"}] = result.headings
  end

  test "rewrites internal links under /docs" do
    %{html: html} = Markdown.render("[a](/guide/why) [b](/reference/manifest) [c](https://x.com)")

    assert html =~ ~s(href="/docs/guide/why")
    assert html =~ ~s(href="/docs/reference/manifest")
    assert html =~ ~s(href="https://x.com")
  end

  test "wraps code blocks in the Noora code-window" do
    %{html: html} = Markdown.render("```sh\nls\n```")

    assert html =~ ~s(data-part="code-window")
    assert html =~ ~s(data-part="language")
    assert html =~ ~s(data-part="copy-source")
  end

  test "labels Starlark and Python snippets with their own language" do
    %{html: html} =
      Markdown.render("""
      ```starlark
      glob(["<a>"])
      ```

      ```python
      print("hi")
      ```
      """)

    tree = Floki.parse_fragment!(html)

    assert tree |> Floki.find(~s([data-part="language"])) |> Enum.map(&Floki.text/1) ==
             ["starlark", "python"]

    assert html =~ "glob([&quot;&lt;a&gt;&quot;])"
  end

  test "renders ::: tip as a Noora alert" do
    %{html: html} = Markdown.render("::: tip Heads Up\nBe precise.\n:::\n")

    assert html =~ ~s(class="noora-alert")
    assert html =~ ~s(data-status="success")
    assert html =~ "Heads Up"
    assert html =~ "Be precise."
  end

  test "renders ::: code-group as tabbed panels" do
    markdown = """
    ::: code-group
    ```python [Python]
    print("hi")
    ```

    ```ruby [Ruby]
    puts "hi"
    ```
    :::
    """

    %{html: html} = Markdown.render(markdown)

    assert html =~ ~s(class="code-group")
    assert html =~ ~s(data-part="tab")
    assert html =~ "Python"
    assert html =~ "Ruby"
  end

  test "renders ::: prompt with its text ready to copy" do
    %{html: html} =
      Markdown.render("""
      ::: prompt [Rust & <b>](/guide/graph/rust)
      Run `struo build` && read <page>.

      Prove that it works.
      :::

      After **the** prompt.
      """)

    tree = Floki.parse_fragment!(html)

    assert [_] = Floki.find(tree, "a[href='/docs/guide/graph/rust']")
    assert [_] = Floki.find(tree, "button[data-part=copy]")

    prompt = tree |> Floki.find("[data-part=code]") |> Floki.text()
    assert prompt =~ "Run `struo build` && read <page>.\n\nProve that it works."
    assert prompt =~ "Stop and ask me before downloading or installing"

    assert html =~ "After <strong>the</strong> prompt."
  end

  test "renders ::: examples as linked rows that say what they need" do
    markdown = """
    ::: examples
    - [Build a module](/examples/go) (Go): Edit one package.
    :::
    """

    row = markdown |> Markdown.render() |> Map.fetch!(:html) |> Floki.parse_fragment!()

    assert [_] = Floki.find(row, "[data-part=examples] a[href='/docs/examples/go']")
    assert row |> Floki.find("[data-part=needs]") |> Floki.text() == "Go"

    assert Markdown.portable(markdown, "https://example.com") =~
             "- [Build a module](https://example.com/docs-markdown/examples/go) (Go): Edit one package."
  end

  test "renders ::: actions as a command with its actions in order" do
    markdown = """
    ::: actions
    - `struo run app`: compile → start <it>
    :::

    After **the** diagram.
    """

    %{html: html} = Markdown.render(markdown)
    tree = Floki.parse_fragment!(html)

    assert tree |> Floki.find("[data-part=command]") |> Floki.text() == "struo run app"

    assert tree |> Floki.find("[data-part=steps] li") |> Enum.map(&Floki.text/1) ==
             ["compile", "start <it>"]

    assert html =~ "After <strong>the</strong> diagram."

    assert Markdown.portable(markdown, "https://example.com") == """
           - `struo run app`: compile → start <it>

           After **the** diagram.

           [Documentation index](https://example.com/llms.txt)
           """
  end

  test "renders ::: illustration as a drawing with a text description" do
    markdown = """
    ::: illustration loop
    1. Run the **tests**.
    :::

    After **the** drawing.
    """

    %{html: html} = Markdown.render(markdown)
    tree = Floki.parse_fragment!(html)

    assert [_] = Floki.find(tree, "[data-part=drawing][aria-hidden=true] svg")
    assert tree |> Floki.find("[data-part=description] strong") |> Floki.text() == "tests"
    assert html =~ "After <strong>the</strong> drawing."

    assert Markdown.portable(markdown, "https://example.com") ==
             "1. Run the **tests**.\n\nAfter **the** drawing.\n\n[Documentation index](https://example.com/llms.txt)\n"
  end

  test "portable gives agents links they can open and leaves prompts out" do
    markdown = """
    ::: prompt [Rust](/guide/graph/rust#build)
    Edit a script for me.
    :::

    See [the CLI](/docs/reference/cli) and [mise](https://mise.jdx.dev/).
    """

    assert Markdown.portable(markdown, "https://example.com") == """
           [Rust](https://example.com/docs-markdown/guide/graph/rust#build)

           See [the CLI](https://example.com/docs-markdown/reference/cli) and [mise](https://mise.jdx.dev/).

           [Documentation index](https://example.com/llms.txt)
           """
  end

  test "wraps tables for the NooraTable hook" do
    %{html: html} = Markdown.render("| a | b |\n| - | - |\n| 1 | 2 |")

    assert html =~ ~s(class="noora-table")
    assert html =~ ~s(phx-hook="NooraTable")
  end

  test "gives headings anchor links" do
    %{html: html} = Markdown.render("## My Section")

    assert html =~ ~s(class="heading-anchor")
    assert html =~ ~s(data-part="hash")
  end

  test "keeps the raw markdown for the copy-page feature" do
    %{markdown: markdown} = Markdown.render("---\nnext: false\n---\n\n# Title\n\nBody")

    assert markdown =~ "# Title"
    refute markdown =~ "next: false"
  end
end
