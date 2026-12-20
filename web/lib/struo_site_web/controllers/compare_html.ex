defmodule StruoSiteWeb.CompareHTML do
  @moduledoc """
  Renders the comparison pages.
  """

  use StruoSiteWeb, :html

  embed_templates "compare_html/*"

  @doc false
  def format_date(date), do: Calendar.strftime(date, "%B %-d, %Y")
end
