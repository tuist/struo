defmodule StruoSiteWeb.Docs.Containers do
  @moduledoc """
  Rewrites VitePress `:::` containers into HTML that survives MDEx.

    * `::: tip Title` ... `:::` becomes a `noora-alert-src` placeholder div whose
      inner content stays markdown; `StruoSiteWeb.Docs.HTML.build_alerts/1` later
      turns it into a real Noora alert.
    * `::: code-group` becomes the Noora code-group markup (tabbed panels), each
      panel holding a `<pre><code>` that the code-window wrapper picks up.
    * `::: prompt [Title](/path)` shows a prompt for a coding agent in a box with a
      copy button, and links to the path below it.
    * `::: examples` turns each `- [Title](/path) (Needs): Description.` line into a
      row of a panel. `Needs` names what the reader must have installed.
    * `::: actions` draws each ``- `struo verb target`: first → second`` line as a
      command followed by the actions it leads to.
    * `::: illustration name` shows `priv/docs/illustrations/name.svg`. The Markdown
      inside describes the drawing for screen readers and for agents.
  """

  import Phoenix.Component, only: [link: 1, sigil_H: 2]

  @icons_path Path.join([File.cwd!(), "deps", "noora", "lib", "noora", "icons"])
  @copy_icon @icons_path |> Path.join("copy.svg") |> File.read!() |> String.trim()
  @copy_check_icon @icons_path |> Path.join("check.svg") |> File.read!() |> String.trim()

  @example_regex ~r/^- \[([^\]]+)\]\(([^)]+)\) \(([^)]+)\): (.+)$/

  @actions_regex ~r/^- `struo (\S+) (\S+)`: (.+)$/

  @statuses %{
    "tip" => "success",
    "info" => "information",
    "note" => "information",
    "details" => "information",
    "warning" => "warning",
    "danger" => "error",
    "caution" => "error"
  }

  @doc "Translate `:::` containers in `markdown` to HTML blocks."
  @spec preprocess(String.t()) :: String.t()
  def preprocess(markdown) do
    markdown
    |> String.split("\n")
    |> walk(:normal, [])
    |> Enum.reverse()
    |> Enum.join("\n")
  end

  defp walk([], _state, out), do: out

  defp walk([line | rest], :normal, out) do
    trimmed = String.trim_trailing(line)

    cond do
      trimmed == "::: code-group" ->
        walk(rest, {:code_group, []}, out)

      trimmed == "::: examples" ->
        walk(rest, {:examples, []}, out)

      captures = Regex.run(~r/^::: prompt \[([^\]]+)\]\(([^)]+)\)$/, trimmed) ->
        [_, title, href] = captures
        walk(rest, {:prompt, title, href, []}, out)

      trimmed == "::: actions" ->
        walk(rest, {:actions, []}, out)

      captures = Regex.run(~r/^::: illustration ([\w-]+)$/, trimmed) ->
        walk(rest, {:illustration, Enum.at(captures, 1), []}, out)

      captures = Regex.run(~r/^:::\s+(\w+)\s*(.*)$/, trimmed) ->
        [_, type, title] = captures

        if Map.has_key?(@statuses, type) do
          walk(rest, {:alert, Map.fetch!(@statuses, type), String.trim(title), []}, out)
        else
          walk(rest, :normal, [line | out])
        end

      true ->
        walk(rest, :normal, [line | out])
    end
  end

  defp walk([line | rest], {:alert, status, title, acc}, out) do
    if String.trim_trailing(line) == ":::" do
      walk(rest, :normal, [render_alert(status, title, Enum.reverse(acc)) | out])
    else
      walk(rest, {:alert, status, title, [line | acc]}, out)
    end
  end

  defp walk([line | rest], {:code_group, acc}, out) do
    if String.trim_trailing(line) == ":::" do
      walk(rest, :normal, [render_code_group(Enum.reverse(acc)) | out])
    else
      walk(rest, {:code_group, [line | acc]}, out)
    end
  end

  defp walk([line | rest], {:examples, acc}, out) do
    if String.trim_trailing(line) == ":::" do
      walk(rest, :normal, [render_examples(Enum.reverse(acc)) | out])
    else
      walk(rest, {:examples, [line | acc]}, out)
    end
  end

  defp walk([line | rest], {:prompt, title, href, acc}, out) do
    if String.trim_trailing(line) == ":::" do
      prompt = acc |> Enum.reverse() |> Enum.join("\n")
      html = html_block(&prompt/1, %{title: title, href: href, prompt: prompt})
      walk(rest, :normal, [html | out])
    else
      walk(rest, {:prompt, title, href, [line | acc]}, out)
    end
  end

  defp walk([line | rest], {:actions, acc}, out) do
    if String.trim_trailing(line) == ":::" do
      walk(rest, :normal, [render_actions(Enum.reverse(acc)) | out])
    else
      walk(rest, {:actions, [line | acc]}, out)
    end
  end

  defp walk([line | rest], {:illustration, name, acc}, out) do
    if String.trim_trailing(line) == ":::" do
      walk(rest, :normal, [render_illustration(name, Enum.reverse(acc)) | out])
    else
      walk(rest, {:illustration, name, [line | acc]}, out)
    end
  end

  defp prompt(assigns) do
    ~H"""
    <div data-part="prompt-preview">
      <div data-part="code-window">
        <div data-part="bar">
          <div data-part="language">Setup prompt</div>
          <button
            type="button"
            class="noora-ghost-button"
            data-part="copy"
            data-variant="secondary"
            data-size="large"
            aria-label="Copy setup prompt"
          >
            <span data-part="copy-icon"><Noora.Icon.icon name="copy" /></span>
            <span data-part="copy-check-icon"><Noora.Icon.icon name="check" /></span>
          </button>
        </div>
        <div data-part="code">{prompt_source(@prompt)}</div>
        <details data-part="prompt-expansion">
          <summary><span>Show full prompt</span><span>Show less</span></summary>
        </details>
      </div>
      <.link {destination(@href)}>{@title}</.link>
    </div>
    """
  end

  defp examples(assigns) do
    ~H"""
    <ul data-part="examples">
      <li :for={example <- @examples}>
        <.link {destination(example.href)} data-part="card-link">
          <span data-part="title">{example.title}</span>
          <span data-part="needs">{example.needs}</span>
          <span data-part="description">{example.description}</span>
        </.link>
      </li>
    </ul>
    """
  end

  defp destination("/" <> _ = path), do: [navigate: path]
  defp destination(href), do: [href: href]

  # Line breaks as entities, so the prompt doesn't end the HTML block early.
  defp prompt_source(prompt) do
    [
      String.trim(prompt),
      "If struo_read_docs is available, use it for Struo links. Pass the path after /docs-markdown/ as page. Otherwise use the links.",
      "Stop and ask me before downloading or installing tools or dependencies. If setup fails, wait for my approval before trying another installer."
    ]
    |> Enum.join("\n\n")
    |> escape()
    |> String.replace("\n", "&#10;")
    |> Phoenix.HTML.raw()
  end

  # Development builds add comments and line breaks that would end the HTML
  # block early in Markdown.
  defp html_block(component, assigns) do
    html =
      assigns
      |> Map.put(:__changed__, nil)
      |> component.()
      |> Phoenix.HTML.Safe.to_iodata()
      |> IO.iodata_to_binary()
      |> String.replace(~r/<!--.*?-->/s, "")
      |> String.replace(~r/\s*\n\s*/, " ")
      |> String.trim()

    "\n" <> html <> "\n"
  end

  defp render_examples(lines) do
    examples =
      for line <- lines, String.trim(line) != "" do
        case Regex.run(@example_regex, String.trim_trailing(line)) do
          [_, title, href, needs, description] ->
            %{title: title, href: href, needs: needs, description: description}

          nil ->
            raise ArgumentError,
                  "expected `- [Title](/path) (Needs): Description.` in `::: examples`, got: #{line}"
        end
      end

    html_block(&examples/1, %{examples: examples})
  end

  defp render_actions(lines) do
    rows =
      Enum.map_join(lines, "", fn line ->
        case Regex.run(@actions_regex, String.trim_trailing(line)) do
          [_, verb, target, actions] ->
            steps =
              actions
              |> String.split("→")
              |> Enum.map_join("", &"<li>#{&1 |> String.trim() |> escape()}</li>")

            ~s(<div data-part="row"><span data-part="command"><span>struo </span>) <>
              ~s(<span data-part="verb">#{escape(verb)} </span>) <>
              ~s(<span data-part="target">#{escape(target)}</span></span>) <>
              ~s(<ol data-part="steps">#{steps}</ol></div>)

          nil ->
            raise ArgumentError,
                  "expected ``- `struo verb target`: first → second`` in `::: actions`, got: #{line}"
        end
      end)

    ~s(\n<div data-part="actions-diagram"><div data-part="legend">) <>
      ~s(<span data-part="verb">Verb</span> <span data-part="target">Target</span> ) <>
      ~s(<span data-part="step">Action</span></div>#{rows}</div>\n)
  end

  defp render_illustration(name, lines) do
    svg =
      StruoSiteWeb.Docs.root()
      |> Path.join("illustrations/#{name}.svg")
      |> File.read!()
      |> String.replace(~r/\s*\n\s*/, "")

    ~s(\n<div data-part="illustration"><div data-part="drawing" aria-hidden="true">#{svg}</div>) <>
      ~s(<div data-part="description">\n\n#{Enum.join(lines, "\n")}\n\n</div></div>\n)
  end

  defp render_alert(status, title, lines) do
    "\n<div class=\"noora-alert-src\" data-status=\"#{status}\" data-title=\"#{escape(title)}\">\n\n" <>
      Enum.join(lines, "\n") <>
      "\n\n</div>\n"
  end

  defp render_code_group(lines) do
    blocks = parse_fences(lines, nil, [])

    tabs =
      blocks
      |> Enum.with_index()
      |> Enum.map_join("", fn {{_lang, label, _code}, index} ->
        selected = if index == 0, do: ~s( data-selected="true"), else: ""
        ~s(<button data-part="tab" data-index="#{index}"#{selected}>#{escape(label)}</button>)
      end)

    panels =
      blocks
      |> Enum.with_index()
      |> Enum.map_join("", fn {{lang, _label, code}, index} ->
        hidden = if index == 0, do: "", else: ~s( data-hidden="true")
        body = Enum.join(code, "\n")
        source = body |> escape() |> String.replace("\n", "&#10;")

        # Embed a real markdown fence (surrounded by blank lines) so MDEx renders
        # and syntax-highlights it; the surrounding div passes through as raw HTML.
        ~s(<div data-part="panel" data-index="#{index}"#{hidden}><template data-part="copy-source">#{source}</template>\n\n```#{lang}\n#{body}\n```\n\n</div>)
      end)

    copy_button =
      ~s(<button data-part="copy" class="noora-ghost-button" data-variant="secondary" data-size="large" aria-label="Copy code"><span data-part="copy-icon">#{@copy_icon}</span><span data-part="copy-check-icon">#{@copy_check_icon}</span></button>)

    ~s(\n<div class="code-group"><div data-part="header"><div data-part="tabs">) <>
      tabs <>
      ~s(</div>) <>
      copy_button <>
      ~s(</div><div data-part="panels">) <>
      panels <>
      ~s(</div></div>\n)
  end

  defp parse_fences([], nil, acc), do: Enum.reverse(acc)

  defp parse_fences([], {lang, label, code}, acc),
    do: Enum.reverse([{lang, label, Enum.reverse(code)} | acc])

  defp parse_fences([line | rest], nil, acc) do
    case Regex.run(~r/^```(\S+)?\s*(?:\[([^\]]*)\])?\s*$/, line) do
      [_, lang] -> parse_fences(rest, {lang, lang, []}, acc)
      [_, lang, label] -> parse_fences(rest, {lang, fallback(label, lang), []}, acc)
      _ -> parse_fences(rest, nil, acc)
    end
  end

  defp parse_fences([line | rest], {lang, label, code}, acc) do
    if String.trim_trailing(line) == "```" do
      parse_fences(rest, nil, [{lang, label, Enum.reverse(code)} | acc])
    else
      parse_fences(rest, {lang, label, [line | code]}, acc)
    end
  end

  defp fallback("", lang), do: lang
  defp fallback(label, _lang), do: label

  defp escape(text), do: text |> Phoenix.HTML.html_escape() |> Phoenix.HTML.safe_to_string()
end
