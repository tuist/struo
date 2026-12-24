defmodule Struo.ActionResult do
  @moduledoc """
  What a command left behind: its exit code, and digests of its output streams
  and of the files it declared, keyed by path.
  """

  @type t :: %__MODULE__{
          exit_code: integer(),
          stdout: Struo.digest() | nil,
          stderr: Struo.digest() | nil,
          outputs: %{optional(Path.t()) => Struo.digest()}
        }

  defstruct exit_code: 0, stdout: nil, stderr: nil, outputs: %{}
end
