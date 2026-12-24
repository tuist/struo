defmodule Struo.Error do
  @moduledoc """
  A failure Struo reports.

  Match on `kind`, not on `message`, which is written for people:

    * `:not_found` - the content is not cached
    * `:unavailable` - the cache or the provider did not answer; retrying may
      succeed
    * `:refused`, `:unauthenticated` - credentials were rejected or are missing
    * `:misconfigured` - the workspace or the choice of provider needs fixing
    * `:invalid_graph` - the graph, or the choice of what to build, needs fixing.
      When Struo knows the mistake, `code` names it, `target` and `attribute` say
      where it is, and `repairs` how to fix it
    * `:build_failed` - a target of a valid graph did not build. The message
      holds the output of the command that failed, and `target` names its target
    * `:unplaceable` - no provider in the pool can run the command
    * `:execution` - Struo could not start, run or capture the command
    * `:invalid_argument`, `:invalid_digest`, `:invalid_path` - the request needs
      fixing
    * `:corrupt`, `:protocol`, `:exhausted`, `:io`, `:other`, `:internal` -
      everything else

  A command `Struo.Compute` ran that exited with a nonzero status is not an error. Read its
  `exit_code` instead.
  """

  @type t :: %__MODULE__{
          kind: atom(),
          message: String.t(),
          code: String.t() | nil,
          target: String.t() | nil,
          attribute: String.t() | nil,
          repairs: [String.t()]
        }

  defexception [:kind, :message, :code, :target, :attribute, repairs: []]
end
