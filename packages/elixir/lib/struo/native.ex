defmodule Struo.Native do
  @moduledoc false

  version = Mix.Project.config()[:version]

  # Set STRUO_NIF_PATH to a library built from a Struo checkout to use it
  # instead of the one published with this version.
  if path = System.get_env("STRUO_NIF_PATH") do
    @on_load :load_local
    @local_path path |> Path.expand() |> Path.rootname() |> String.to_charlist()
    def load_local, do: :erlang.load_nif(@local_path, 0)
  else
    use RustlerPrecompiled,
      otp_app: :struo,
      crate: "struo_nif",
      version: version,
      base_url: "https://github.com/tuist/struo/releases/download/#{version}",
      nif_versions: ["2.15"],
      targets: [
        "aarch64-apple-darwin",
        "aarch64-unknown-linux-gnu",
        "x86_64-apple-darwin",
        "x86_64-pc-windows-msvc",
        "x86_64-unknown-linux-gnu"
      ]
  end

  # Starts native work and waits for its message without holding a scheduler.
  # The work stops if this process exits, or is interrupted while it waits.
  def await(start) do
    reference = make_ref()
    operation = start.(reference)

    receive do
      {:struo, ^reference, {:ok, value}} ->
        # Keeps the operation referenced until its outcome has arrived.
        _ = operation
        {:ok, value}

      {:struo, ^reference, {:error, %Struo.Error{} = error}} ->
        {:error, error}
    end
  end

  def cancel(_operation), do: nif_error()
  def digest_bytes(_bytes), do: nif_error()
  def action_key(_namespace, _inputs), do: nif_error()
  def cache_open(_reference, _root, _workspace, _infrastructure), do: nif_error()
  def cache_put_blob(_reference, _cache, _bytes), do: nif_error()
  def cache_put_file(_reference, _cache, _path), do: nif_error()
  def cache_put_tree(_reference, _cache, _path), do: nif_error()
  def cache_get_blob(_reference, _cache, _digest), do: nif_error()
  def cache_get_blob_to_file(_reference, _cache, _digest, _path), do: nif_error()
  def cache_get_tree(_reference, _cache, _digest, _path), do: nif_error()
  def cache_has_blob(_reference, _cache, _digest), do: nif_error()
  def cache_put_action_result(_reference, _cache, _action, _result), do: nif_error()
  def cache_get_action_result(_reference, _cache, _action), do: nif_error()
  def cache_forget_action(_reference, _cache, _action), do: nif_error()
  def cache_stats(_reference, _cache), do: nif_error()
  def cache_collect_garbage(_reference, _cache, _max_bytes), do: nif_error()
  def build_run(_reference, _cache, _request, _events), do: nif_error()
  def compute_run(_reference, _cache, _compute, _action), do: nif_error()

  defp nif_error, do: :erlang.nif_error(:nif_not_loaded)
end
