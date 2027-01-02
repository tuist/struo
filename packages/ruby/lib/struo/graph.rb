# frozen_string_literal: true

module Struo
  # A graph that could not be built. `target` is the target at fault, when it is
  # known. `code`, `attribute` and `repairs` say what to change in the graph.
  class BuildError < Error
    attr_reader :code, :target, :attribute, :repairs

    def initialize(message = nil, kind: :other, code: nil, target: nil, attribute: nil, repairs: [])
      super(message, kind: kind)
      @code = code
      @target = target
      @attribute = attribute
      @repairs = repairs
    end
  end

  # A target Graph#build built. `outputs` maps each path, relative to the graph's
  # root, to the digest Cache#get_tree restores it from, or to nil when it is not
  # in the cache.
  BuiltTarget = Struct.new(:kind, :cached, :action_digest, :outputs, keyword_init: true) do
    alias_method :cached?, :cached
  end

  # Targets to build and how they depend on each other. A target has the same
  # cache key as the same one in `struo.star`, so programs and the command line
  # reuse each other's results.
  class Graph
    # The graph `struo build` loads from a workspace directory or its struo.star
    # file. Name what to build in the `targets` of #build.
    def self.from_workspace(root)
      new(root, targets: nil)
    end

    # Evaluates `source` as struo.star, with named modules and inputs from `files`.
    def self.from_starlark(source, files = {})
      raise ArgumentError, "expected Starlark source text" unless source.is_a?(String)
      raise ArgumentError, "supply struo.star only once" if files.key?("struo.star")

      from_files(files.merge("struo.star" => source))
    end

    # A trusted snapshot. Loads struo.star if present, otherwise accepts targets.
    def self.from_files(files)
      entries = files.transform_values do |file|
        if file.is_a?(Hash)
          file.transform_values(&:dup)
        elsif file.is_a?(String) && file.encoding == Encoding::BINARY
          { base64: [file].pack("m0") }
        else
          file.dup
        end
      end
      new(nil, hosted: { version: 1, files: entries }, targets: entries.key?("struo.star") ? nil : [])
    end

    # An empty graph whose targets read their files below `root`. If `root` holds
    # a `struo.star`, its settings and target kinds apply, but not its targets.
    def initialize(root, targets: [], hosted: nil)
      @root = File.expand_path(root) unless hosted
      @hosted = hosted
      @targets = targets&.dup
    end

    # Adds a target with the arguments its kind takes in `struo.star`. The part of
    # `name` before its last `/` is the directory its files are relative to.
    def target(kind, name, **arguments)
      raise ArgumentError, "the targets of a workspace are declared in its struo.star" unless @targets

      @targets << { **arguments, kind: kind.to_s, name: name.to_s }
      self
    end

    # Builds targets and returns a Hash of BuiltTarget by name, or raises
    # BuildError. Other threads keep running, and the build stops when the calling
    # thread is interrupted, for example by Timeout or Thread#kill.
    #
    # `targets` names what to build, by default every target added to the graph.
    # `remote` is where commands run: true for the provider the workspace chooses,
    # the name of one it declares, or a Hash as Compute takes in `pool`. `cache` is
    # used instead of the one the root configures, and `config` holds the settings
    # `--config` takes.
    #
    # `memory_limit` is the bytes of memory to reserve for work on this machine.
    # Builds share two thirds of its memory, and one waits until its part is free.
    # The default is a quarter of that, and at least 1 GiB, with `remote`, and all
    # of it without.
    #
    # Yields progress as Hashes with an `:event` of :planned, :target_started,
    # :action_finished, :target_finished, :log or :dropped. The build stops if the
    # block raises.
    def build(targets: [], remote: false, cache: nil, config: {}, memory_limit: nil)
      raise ArgumentError, "a hosted graph requires a Cache" if @hosted && !cache.is_a?(Cache)

      request = {
        build: {
          root: @root,
          targets: @targets,
          select: targets.map(&:to_s),
          remote: remote.is_a?(Symbol) ? remote.to_s : remote,
          config: config.to_h { |key, value| [key.to_s, value.to_s] },
          memory_limit: memory_limit,
        },
      }
      request[:build][:hosted] = @hosted if @hosted
      request = cache.selection(request) if cache
      state = Native.operation(:struo_build_submit_json, request) do |current|
        current.fetch("events", []).each { |event| yield event_from_native(event) } if block_given?
      end
      case state.fetch("state")
      when "failed"
        failure = state.fetch("failure").transform_keys(&:to_sym)
        raise BuildError.new(failure.delete(:message), **failure, kind: failure[:kind].to_sym)
      when "cancelled" then raise Error.new("the build was cancelled", kind: :cancelled)
      end

      state.fetch("targets").to_h do |target|
        [target.delete("target"), BuiltTarget.new(**target.transform_keys(&:to_sym))]
      end
    end

    private

    def event_from_native(event)
      event = event.transform_keys(&:to_sym)
      event[:event] = event[:event].to_sym
      event[:stream] = event[:stream].to_sym if event[:stream]
      event
    end
  end
end
