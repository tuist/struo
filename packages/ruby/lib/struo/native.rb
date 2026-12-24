# frozen_string_literal: true

require "ffi"
require "json"
require "rbconfig"

module Struo
  module Native
    extend FFI::Library

    def self.library_path
      return ENV.fetch("STRUO_LIBRARY_PATH") if ENV["STRUO_LIBRARY_PATH"]

      candidate = File.expand_path(
        File.join("..", "..", "prebuilds", platform_key, library_name),
        __dir__,
      )
      return candidate if File.file?(candidate)

      raise LoadError,
            "missing native Struo library for #{platform_key}; set STRUO_LIBRARY_PATH or install a gem that includes this platform"
    end

    def self.platform_key
      host = RbConfig::CONFIG.fetch("host_os")
      arch = RbConfig::CONFIG.fetch("host_cpu")
      os = case host
           when /darwin/
             "darwin"
           when /mswin|mingw|cygwin/
             "win32"
           when /linux/
             "linux"
           else
             host
           end
      cpu = case arch
            when /arm64|aarch64/
              "arm64"
            when /x86_64|amd64/
              "x64"
            else
              arch
            end
      "#{os}-#{cpu}"
    end

    def self.library_name
      case platform_key
      when /^darwin-/
        "libstruo.dylib"
      when /^win32-/
        "struo.dll"
      else
        "libstruo.so"
      end
    end

    ffi_lib library_path

    attach_function :struo_version, [], :pointer
    attach_function :struo_string_free, [:pointer], :void
    attach_function :struo_digest_bytes, %i[pointer size_t], :pointer
    attach_function :struo_action_key_json, [:string], :pointer
    attach_function :struo_cache_put_blob_json, [:string], :pointer, blocking: true
    attach_function :struo_cache_put_file_json, [:string], :pointer, blocking: true
    attach_function :struo_cache_get_blob_json, [:string], :pointer, blocking: true
    attach_function :struo_cache_get_blob_to_file_json, [:string], :pointer, blocking: true
    attach_function :struo_cache_has_blob_json, [:string], :pointer, blocking: true
    attach_function :struo_cache_put_action_result_json, [:string], :pointer, blocking: true
    attach_function :struo_cache_get_action_result_json, [:string], :pointer, blocking: true
    attach_function :struo_cache_forget_action_json, [:string], :pointer, blocking: true
    attach_function :struo_cache_stats_json, [:string], :pointer, blocking: true
    attach_function :struo_cache_collect_garbage_json, [:string], :pointer, blocking: true
    attach_function :struo_cache_put_tree_json, [:string], :pointer, blocking: true
    attach_function :struo_cache_get_tree_json, [:string], :pointer, blocking: true
    attach_function :struo_compute_submit_json, [:string], :pointer, blocking: true
    attach_function :struo_build_submit_json, [:string], :pointer, blocking: true
    attach_function :struo_operation_wait_json, [:string], :pointer, blocking: true
    attach_function :struo_operation_cancel_json, [:string], :pointer, blocking: true

    WAIT_MS = 250

    # Submits work, yields each state it goes through, and returns the last.
    # The work is stopped when the calling thread is interrupted or the block
    # raises.
    def self.operation(function, request)
      operation = nil
      finished = false
      # An interrupt between the submission and the assignment would leave the
      # work running with nothing left to cancel it.
      Thread.handle_interrupt(Object => :never) do
        operation = call(function, request).fetch("operation")
        Thread.handle_interrupt(Object => :immediate) do
          loop do
            state = call(:struo_operation_wait_json, { operation: operation, timeout_ms: WAIT_MS })
            finished = state.fetch("state") != "running"
            yield state if block_given?
            break state if finished
          end
        end
      ensure
        cancel(operation) if operation && !finished
      end
    end

    def self.cancel(operation)
      call(:struo_operation_cancel_json, { operation: operation })
    rescue Error
      # The operation already ended, so there is nothing to stop.
    end
    private_class_method :cancel

    # Calls a function that takes and returns JSON, and returns its value.
    def self.call(function, request)
      decode(public_send(function, JSON.generate(request)))
    end

    def self.decode(pointer)
      raise Error, "native Struo function returned null" if pointer.null?

      response = JSON.parse(pointer.read_string)
      return response.fetch("value") if response.fetch("status") == "ok"

      raise Error.new(response.fetch("message"), kind: response.fetch("kind").to_sym)
    rescue JSON::ParserError, KeyError => e
      raise Error, e.message
    ensure
      struo_string_free(pointer) if pointer && !pointer.null?
    end
  end
end
