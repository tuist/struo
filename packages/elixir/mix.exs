defmodule Struo.MixProject do
  use Mix.Project

  # The release writes its version here. An installed package compiles on its
  # user's machine and downloads the native library of this version.
  @version "0.0.0"
  @source_url "https://github.com/tuist/struo"

  def project do
    [
      app: :struo,
      version: @version,
      elixir: "~> 1.15",
      deps: deps(),
      package: package(),
      description: "Cache work and run it on remote execution providers with Struo",
      source_url: @source_url,
      homepage_url: "https://struo.run",
      docs: [main: "readme", extras: ["README.md"], source_ref: @version]
    ]
  end

  def application, do: [extra_applications: [:logger]]

  defp deps do
    [
      {:rustler_precompiled, "~> 0.10"},
      {:ex_doc, "~> 0.38", only: :dev, runtime: false}
    ]
  end

  defp package do
    [
      licenses: ["MIT"],
      links: %{
        "GitHub" => @source_url,
        "Documentation" => "https://struo.run/docs/guide/sdk/elixir"
      },
      files: ["lib", "checksum-*.exs", "mix.exs", "README.md"]
    ]
  end
end
