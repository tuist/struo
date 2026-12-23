This is a Phoenix application that serves the Struo marketing site and the documentation (under `/docs`).

## CSS And Styling

- Use `data-part` attributes as CSS selectors instead of classes.
- Keep cards at 8px radius or less.
- Do not add a new styling framework unless the project needs it.
- The docs and marketing surfaces both build on the Noora design system and its tokens.

## Infrastructure Providers

- Ship each new provider with its guide and an entry in the Infrastructure Providers sidebar: Tuist first, then the other providers in alphabetical order. Follow the guide's Capabilities, Prerequisites, Configuration, Usage, and Cleanup structure, and state a limit at the step it affects instead of in a section of its own; distinguish execution from cache support and unverified live behavior.
- Start each provider guide's Capabilities section with a table covering at least shared cache, remote execution, artifact publication, project setup, and authentication. Provider-specific flows such as `struo connect` belong in that provider's guide, not in provider-neutral pages.
- Give each provider's sidebar entry a single-color Noora outline icon, such as `brand_tuist`, or a generic one that names what it is, such as `server` or `database`. Do not vendor its official logo or favicon.
- Document a Struo feature in its own guide under a neutral name, even when only one provider supports it. Say in the guide that it needs a provider and which ones support it, and link there from the provider's page.
- Protocols that many services implement, such as the Bazel Remote APIs, are not providers. List their guides under Infrastructure, not Infrastructure Providers.
- Mark an experimental or beta page with `status:` on its sidebar item, which shows the badge in the sidebar and the notice under the page title. Do not put the status in the label.

## Links To Tuist

- `assets/js/campaign_links.js` tags links to tuist.dev when they are followed, so pages need no hand-written campaign. Hand-tag only links read without JavaScript, such as Markdown served to agents (`/docs-markdown`), with `utm_source=struo.run&utm_medium=referral&utm_campaign=cross-site&utm_content=<placement>` before any `#fragment`. Configuration defaults and structured-data IDs stay plain.

## Code Snippets

- Fence Starlark, such as `struo.star` files and target kind code, as `starlark`. It gets Python's highlighting and a Starlark label. Use `python` only for real Python.

## Changelog

- When you ship a substantive user-facing change, add an entry under `priv/changelog/`
  as a markdown file named `YYYY-MM-DD-short-slug.md` with `title` and `date`
  frontmatter. Entries appear on `/changelog` and in the RSS/Atom feeds.
- Small visual and aesthetic refinements do not need a changelog entry.

## Running

Use the repository toolchain through mise:

```sh
mise exec -- mix setup
mise exec -- mix phx.server
mise exec -- mix precommit
```
