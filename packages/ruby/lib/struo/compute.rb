# frozen_string_literal: true

module Struo
  # The outcome of Compute#run. `placement` names the infrastructure that ran
  # the action or held its result.
  Run = Struct.new(:action_digest, :placement, :cached, :result, keyword_init: true) do
    alias_method :cached?, :cached

    def success?
      result.exit_code.zero?
    end
  end

  # Runs commands on remote execution providers, with results cached.
  class Compute
    CACHE_POLICIES = %i[read_write write_only off].freeze

    # `provider` names an infrastructure of the cache's workspace. `pool` lists
    # providers in order of preference instead, as hashes with `:provider` and
    # optional `:executor`, `:environment` and `:properties`.
    def initialize(provider: nil, pool: nil, state_root: nil)
      @options = { provider: provider, pool: pool, state_root: state_root&.to_s }.compact.freeze
    end

    # Runs a command and blocks until it ends, or returns its cached result.
    # Other threads keep running. When the calling thread is interrupted, for
    # example by Timeout or Thread#kill, the command is stopped.
    def run(cache, argv, env: {}, cwd: nil, inputs: {}, outputs: [], cpus: nil, memory_bytes: nil,
            timeout: nil, platform: nil, cache_policy: :read_write, accept_undeclared_size: false)
      raise ArgumentError, "argv must be a non-empty Array" unless argv.is_a?(Array) && !argv.empty?
      unless CACHE_POLICIES.include?(cache_policy)
        raise ArgumentError, "cache_policy must be one of #{CACHE_POLICIES.map(&:inspect).join(", ")}"
      end

      action = {
        argv: argv.map(&:to_s),
        env: env.to_h { |name, value| [name.to_s, value.to_s] },
        cwd: cwd&.to_s,
        inputs: inputs.transform_keys(&:to_s),
        outputs: outputs.map(&:to_s),
        cpus: cpus,
        memory_bytes: memory_bytes,
        timeout_ms: timeout && (timeout * 1000).ceil,
        platform: platform,
        cache_policy: cache_policy,
        accept_undeclared_size: accept_undeclared_size,
      }.compact
      state = Native.operation(:struo_compute_submit_json, cache.selection(**@options, action: action))
      raise Error.new("the command was cancelled", kind: :cancelled) if state.fetch("state") == "cancelled"

      Run.new(
        action_digest: state.fetch("action_digest"),
        placement: state.fetch("placement"),
        cached: state.fetch("cached"),
        result: ActionResult.from_native(state.fetch("result")),
      )
    end
  end
end
