# frozen_string_literal: true

require "struo/native"

module Struo
  # A failure Struo reports. React to `kind`, such as :unavailable or :not_found,
  # instead of the message, which is written for people.
  class Error < StandardError
    attr_reader :kind

    def initialize(message = nil, kind: :other)
      super(message)
      @kind = kind
    end
  end
end

require "struo/compute"
require "struo/graph"

module Struo
  ActionResult = Struct.new(:exit_code, :stdout, :stderr, :outputs, keyword_init: true) do
    def initialize(exit_code:, stdout: nil, stderr: nil, outputs: {})
      outputs ||= {}
      super(exit_code: exit_code, stdout: stdout, stderr: stderr, outputs: outputs.dup.freeze)
    end

    def to_h
      {
        exit_code: exit_code,
        stdout: stdout,
        stderr: stderr,
        outputs: outputs || {},
      }
    end

    # @api private
    def self.from_native(result)
      new(
        exit_code: result.fetch("exit_code"),
        stdout: result["stdout"],
        stderr: result["stderr"],
        outputs: result.fetch("outputs", {}),
      )
    end
  end

  GarbageReport = Struct.new(:bytes_before, :bytes_after, :removed, keyword_init: true)

  CacheStats = Struct.new(:blob_count, :blob_bytes, :action_count, :action_bytes, keyword_init: true)

  class Cache
    # `infrastructure` is a Hash that overrides the providers the workspace and
    # the environment choose. `:providers` maps names to the arguments
    # `infrastructure(...)` takes in struo.star, `:cache` and `:execution` choose
    # among them, and `:credentials` maps environment variables that providers
    # read to values used for this cache only.
    def initialize(local_cache_root: nil, workspace_root: nil, infrastructure: nil)
      if local_cache_root && workspace_root
        raise ArgumentError, "local_cache_root and workspace_root cannot be used together"
      end

      @selection = {}
      @selection[:local_cache_root] = local_cache_root.to_s if local_cache_root
      @selection[:workspace_root] = workspace_root.to_s if workspace_root
      @selection[:infrastructure] = infrastructure if infrastructure
      @selection.freeze
    end

    # Leaves out the infrastructure, which can hold credentials.
    def inspect
      roots = @selection.except(:infrastructure).map { |name, path| " #{name}=#{path.inspect}" }
      "#<#{self.class}#{roots.join}>"
    end

    def version
      read_native_string(Native.struo_version)
    end

    def digest(bytes)
      buffer = bytes.to_s.b
      pointer = memory_pointer(buffer)
      Native.decode(Native.struo_digest_bytes(pointer, buffer.bytesize))
    end

    def put_blob(bytes)
      buffer = bytes.to_s.b
      decode_request(:struo_cache_put_blob_json, selection(bytes: buffer.bytes))
    end

    def put_file(path)
      decode_request(:struo_cache_put_file_json, selection(path: path.to_s))
    end

    # Stores a file or a whole directory and returns the digest an action
    # input takes.
    def put_tree(path)
      decode_request(:struo_cache_put_tree_json, selection(path: path.to_s))
    end

    # Restores a stored file or directory, such as an action output, at `path`.
    def get_tree(digest, path)
      decode_request(:struo_cache_get_tree_json, selection(digest: digest, path: path.to_s))
    end

    def get_blob(digest)
      response = decode_request(:struo_cache_get_blob_json, selection(digest: digest))
      response.fetch("bytes").pack("C*")
    end

    def get_blob_to_file(digest, path)
      decode_request(
        :struo_cache_get_blob_to_file_json,
        selection(digest: digest, path: path.to_s),
      )
    end

    def has_blob?(digest)
      decode_request(:struo_cache_has_blob_json, selection(digest: digest))
    end

    def put_action_result(result, action_digest:)
      decode_request(
        :struo_cache_put_action_result_json,
        selection(
          action_digest: action_digest,
          result: normalize_action_result(result),
        ),
      )
    end

    def get_action_result(action_digest)
      response = decode_request(
        :struo_cache_get_action_result_json,
        selection(action_digest: action_digest),
      )
      response && ActionResult.from_native(response)
    end

    def forget_action(action_digest)
      decode_request(
        :struo_cache_forget_action_json,
        selection(action_digest: action_digest),
      )
    end

    def stats
      response = decode_request(:struo_cache_stats_json, @selection)
      CacheStats.new(
        blob_count: response.fetch("blob_count"),
        blob_bytes: response.fetch("blob_bytes"),
        action_count: response.fetch("action_count"),
        action_bytes: response.fetch("action_bytes"),
      )
    end

    # Removes the least recently used local entries until the cache holds at
    # most `max_bytes`. Entries used within the last hour are kept.
    def collect_garbage(max_bytes:)
      report = decode_request(:struo_cache_collect_garbage_json, selection(max_bytes: max_bytes))
      GarbageReport.new(**report.transform_keys(&:to_sym))
    end

    # @api private
    def selection(request)
      @selection.merge(request)
    end

    private

    def decode_request(function, request)
      Native.call(function, request)
    end

    def memory_pointer(buffer)
      pointer = FFI::MemoryPointer.new(:uint8, [buffer.bytesize, 1].max)
      pointer.put_bytes(0, buffer) unless buffer.empty?
      pointer
    end

    def read_native_string(pointer)
      raise Error, "native Struo function returned null" if pointer.null?

      pointer.read_string
    ensure
      Native.struo_string_free(pointer) if pointer && !pointer.null?
    end

    def normalize_action_result(result)
      result = result.to_h if result.respond_to?(:to_h)
      {
        exit_code: result.fetch(:exit_code) { result.fetch("exit_code") },
        stdout: result[:stdout] || result["stdout"],
        stderr: result[:stderr] || result["stderr"],
        outputs: result[:outputs] || result["outputs"] || {},
      }
    end
  end

  class ActionKey
    def initialize(namespace)
      raise ArgumentError, "namespace must be a String" unless namespace.is_a?(String)

      @namespace = namespace
      @inputs = []
    end

    def add_bytes(label, bytes)
      validate_label(label)
      @inputs << { kind: "bytes", label: label, bytes: bytes.to_s.b.bytes }
      self
    end

    def add_digest(label, digest)
      validate_label(label)
      @inputs << { kind: "digest", label: label, digest: digest }
      self
    end

    def digest
      Native.call(:struo_action_key_json, { namespace: @namespace, inputs: @inputs })
    end

    private

    def validate_label(label)
      raise ArgumentError, "input label must be a String" unless label.is_a?(String)
    end
  end

  def self.digest(bytes)
    Cache.new.digest(bytes)
  end
end
