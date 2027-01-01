defmodule StruoSiteWeb.Docs.Containers do
  @moduledoc """
  Rewrites VitePress `:::` containers into HTML that survives MDEx.

    * `::: tip Title` ... `:::` becomes a `noora-alert-src` placeholder div whose
      inner content stays markdown; `StruoSiteWeb.Docs.HTML.build_alerts/1` later
      turns it into a real Noora alert.
    * `::: code-group` becomes the Noora code-group markup (tabbed panels), each
      panel holding a `<pre><code>` that the code-window wrapper picks up.
    * `::: cards` turns each `- icon_name [Title](/path): Description.` line into a
      card that links to the path, with a Noora icon. Lines indented by two spaces
      below it are a prompt for a coding agent, which the card has a button to copy.
    * `::: actions` draws each ``- `struo verb target`: first → second`` line as a
      command followed by the actions it leads to.
    * `::: illustration name` shows `priv/docs/illustrations/name.svg`. The Markdown
      inside describes the drawing for screen readers and for agents.
  """

  import Phoenix.Component, only: [link: 1, sigil_H: 2]

  @icons_path Path.join([File.cwd!(), "deps", "noora", "lib", "noora", "icons"])
  @copy_icon @icons_path |> Path.join("copy.svg") |> File.read!() |> String.trim()
  @copy_check_icon @icons_path |> Path.join("check.svg") |> File.read!() |> String.trim()

  @card_regex ~r/^- (\w+) \[([^\]]+)\]\(([^)]+)\): (.+)$/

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

      trimmed in ["::: cards", "::: cards setup", "::: cards prompt"] ->
        walk(rest, {:cards, trimmed, []}, out)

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

  defp walk([line | rest], {:cards, style, acc}, out) do
    if String.trim_trailing(line) == ":::" do
      walk(rest, :normal, [render_cards(Enum.reverse(acc), style) | out])
    else
      walk(rest, {:cards, style, [line | acc]}, out)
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

  @doc """
  Linked cards, each with a title, a description, and a large faded Noora icon.

  Pass `heading_level` when the titles should be headings of the page.
  """
  def cards(%{style: "::: cards", cards: [%{prompt: prompt}]} = assigns) when is_binary(prompt) do
    cards(%{assigns | style: "::: cards prompt"})
  end

  def cards(%{style: style} = assigns) when style in ["::: cards setup", "::: cards prompt"] do
    label = if style == "::: cards setup", do: "Setup prompt", else: "Agent prompt"
    assigns = Map.put(assigns, :label, label)

    ~H"""
    <div :for={card <- @cards} data-part="prompt-preview">
      <div data-part="code-window">
        <div data-part="bar">
          <div data-part="language">{@label}</div>
          <button
            type="button"
            class="noora-ghost-button"
            data-part="copy"
            data-variant="secondary"
            data-size="large"
            aria-label={"Copy " <> String.downcase(@label)}
          >
            <span data-part="copy-icon"><Noora.Icon.icon name="copy" /></span>
            <span data-part="copy-check-icon"><Noora.Icon.icon name="check" /></span>
          </button>
        </div>
        <div data-part="code">{prompt_source(card.prompt, true)}</div>
        <details data-part="prompt-expansion">
          <summary><span>Show full prompt</span><span>Show less</span></summary>
        </details>
      </div>
      <.link {destination(card.href)}>{card.title}</.link>
    </div>
    """
  end

  def cards(assigns) do
    assigns = Map.put_new(assigns, :heading_level, nil)

    ~H"""
    <div data-part="feature-cards">
      <div :for={card <- @cards} data-part="feature-card">
        <.link {destination(card.href)} data-part="card-link">
          <div data-part="image">
            <div
              data-part="title"
              role={@heading_level && "heading"}
              aria-level={@heading_level}
            >
              {card.title}
            </div>
            <span data-part="icon" aria-hidden="true"><Noora.Icon.icon name={card.icon} /></span>
          </div>
          <div data-part="body">{card.description}</div>
        </.link>
        <details :if={card[:prompt]} data-part="prompt-preview">
          <summary>Preview prompt</summary>
          <div data-part="prompt-text">{prompt_source(card.prompt, false)}</div>
        </details>
        <Noora.Button.button
          :if={card[:prompt]}
          type="button"
          label="Copy prompt"
          variant="secondary"
          size="large"
          data-part="copy-prompt"
          aria-label={"Copy prompt: " <> card.title}
        >
          <:icon_left><Noora.Icon.icon name="copy" /></:icon_left>
        </Noora.Button.button>
      </div>
    </div>
    """
  end

  defp destination("/" <> _ = path), do: [navigate: path]
  defp destination(href), do: [href: href]

  # Line breaks as entities, so the prompt doesn't end the HTML block early.
  defp prompt_source(prompt, task_first) do
    rule =
      "Stop and ask me before downloading or installing tools or dependencies. If setup fails, wait for my approval before trying another installer."

    source =
      "If struo_read_docs is available, use it for Struo links. Pass the path after /docs-markdown/ as page. Otherwise use the links."

    prompt = String.trim(prompt)
    paragraphs = if task_first, do: [prompt, source, rule], else: [source, prompt, rule]

    paragraphs
    |> Enum.join("\n\n")
    |> escape()
    |> String.replace("\n", "&#10;")
    |> Phoenix.HTML.raw()
  end

  # Development builds add comments and line breaks that would end the HTML
  # block early in Markdown.
  defp render_cards(lines, style) do
    cards = lines |> Enum.reduce([], &parse_card_line/2) |> Enum.reverse()

    html =
      %{cards: cards, style: style, __changed__: nil}
      |> cards()
      |> Phoenix.HTML.Safe.to_iodata()
      |> IO.iodata_to_binary()
      |> String.replace(~r/<!--.*?-->/s, "")
      |> String.replace(~r/\s*\n\s*/, " ")
      |> String.trim()

    "\n" <> html <> "\n"
  end

  defp parse_card_line(line, cards) do
    line = String.trim_trailing(line)

    case {line, Regex.run(@card_regex, line), cards} do
      {_, [_, icon, title, href, description], _} ->
        [%{icon: icon, title: title, href: href, description: description, prompt: nil} | cards]

      {"", _, [%{prompt: prompt} = card | rest]} when prompt != nil ->
        [%{card | prompt: prompt <> "\n"} | rest]

      {"", _, _} ->
        cards

      {"  " <> text, _, [%{prompt: nil} = card | rest]} ->
        [%{card | prompt: text} | rest]

      {"  " <> text, _, [card | rest]} ->
        [%{card | prompt: card.prompt <> "\n" <> text} | rest]

      _ ->
        raise ArgumentError,
              "expected `- icon_name [Title](/path): Description.` in `::: cards`, got: #{line}"
    end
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
