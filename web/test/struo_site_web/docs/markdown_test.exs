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

  test "renders ::: cards as links, with a button that copies a card's prompt" do
    %{html: html} =
      Markdown.render("""
      ::: cards
      - copy [Rust & <b>](/guide/graph/rust): With a prompt.

        Run `struo build` && read <page>.

        Prove that it works.

      - check [Loops](/guide/loops): Without one.
      :::

      After **the** cards.
      """)

    tree = Floki.parse_fragment!(html)

    assert tree |> Floki.find("a[data-part=card-link]") |> Floki.attribute("href") ==
             ["/docs/guide/graph/rust", "/docs/guide/loops"]

    assert tree |> Floki.find("[data-part=title]") |> Enum.map(&String.trim(Floki.text(&1))) ==
             ["Rust & <b>", "Loops"]

    assert [_] = Floki.find(tree, "[data-part=copy-prompt]")
    assert [prompt] = Floki.find(tree, "details [data-part=prompt-text]")

    assert Floki.text(prompt) =~ "Run `struo build` && read <page>.\n\nProve that it works."
    assert Floki.text(prompt) =~ "Stop and ask me before downloading or installing"
    assert Floki.text(prompt) =~ "wait for my approval before trying another installer"

    assert html =~ "After <strong>the</strong> cards."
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

  test "portable gives agents links they can open and cards as a list" do
    markdown = """
    ::: cards
    - copy [Rust](/guide/graph/rust#build): Build it.
    - check [Loops](#loops): Run it.
    :::

    See [the CLI](/docs/reference/cli) and [mise](https://mise.jdx.dev/).
    """

    assert Markdown.portable(markdown, "https://example.com") == """
           - [Rust](https://example.com/docs-markdown/guide/graph/rust#build): Build it.
           - [Loops](#loops): Run it.

           See [the CLI](https://example.com/docs-markdown/reference/cli) and [mise](https://mise.jdx.dev/).

           [Documentation index](https://example.com/llms.txt)
           """
  end

  test "technical sections stay addressable and agents get the details without prompt instructions" do
    source = """
    # Scripts

    ::: cards
    - copy [Check inputs](/reference/checks): Find missing inputs.

      Edit a script for me.
    :::

    <!-- reference -->

    ## Inputs

    Declare files with `input`.
    """

    page = Markdown.render(source)
    assert [_] = Floki.find(Floki.parse_fragment!(page.html), "h2#inputs")
    refute page.html =~ "Technical reference"
    markdown = Markdown.portable(source, "https://example.com")
    assert markdown =~ "https://example.com/docs-markdown/reference/checks"
    assert markdown =~ "## Inputs\n\nDeclare files with `input`."
    refute markdown =~ "Edit a script for me."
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
