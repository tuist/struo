# shellcheck shell=bash

seed_locked_mix_package() {
  export MIX_HOME="${MIX_HOME:-$SPEC_ORIGINAL_HOME/.mix}"
  elixir -e '
Mix.start()
Mix.Local.append_archives()
{:ok, _} = Application.ensure_all_started(:hex)
[source, lockfile] = System.argv()
cache = Path.join([Hex.State.fetch!(:cache_home), "packages", "hexpm", "locked_greeting-0.1.0.tar"])
files =
  source
  |> Path.join("**/*")
  |> Path.wildcard()
  |> Enum.filter(&File.regular?/1)
  |> Enum.map(fn path -> {path |> Path.relative_to(source) |> String.to_charlist(), File.read!(path)} end)
{:ok, archive} = :mix_hex_tarball.create(%{"name" => "locked_greeting", "version" => "0.1.0", "build_tools" => ["mix"]}, files)
File.mkdir_p!(Path.dirname(cache))
File.write!(cache, archive.tarball)
lock = File.read!(lockfile)
lock = String.replace(lock, String.duplicate("0", 64), Base.encode16(archive.inner_checksum, case: :lower))
lock = String.replace(lock, String.duplicate("1", 64), Base.encode16(archive.outer_checksum, case: :lower))
File.write!(lockfile, lock)
' -- "$1" "$2"
}
