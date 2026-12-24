defmodule Struo do
  @moduledoc """
  Cache work and run it on remote execution providers from Elixir.

    * `Struo.Cache` stores content and results, and shares them with the
      `struo` command line
    * `Struo.Graph` describes targets and how they depend on each other, and
      `Struo.Build` builds them on a remote execution provider
    * `Struo.Compute` runs single commands on a remote execution provider
  """

  @typedoc "A content digest: 64 lowercase hexadecimal characters."
  @type digest :: String.t()

  @doc "Returns the digest of a binary without storing it."
  @spec digest(binary()) :: digest()
  def digest(bytes) when is_binary(bytes), do: Struo.Native.digest_bytes(bytes)

  @doc """
  Builds the digest that identifies one piece of work by everything that affects
  its result.

  `inputs` is a list, because order is part of the key. Each entry is a label
  with the bytes, or with the digest of content stored in a cache:

      Struo.action_key("example.compile", [
        {:bytes, "compiler", "gcc-14"},
        {:digest, "source", source_digest}
      ])
  """
  @spec action_key(String.t(), [{:bytes, String.t(), binary()} | {:digest, String.t(), digest()}]) ::
          {:ok, digest()} | {:error, Struo.Error.t()}
  def action_key(namespace, inputs), do: Struo.Native.action_key(namespace, inputs)
end
