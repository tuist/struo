_RUBY_TOOL = tool("ruby", executables = ["ruby"])
_RSPEC_TOOL = tool("rspec", executables = ["rspec"])

def _ruby_attr(ctx, name, default):
    return _configured_attr(ctx, name, default)

def _ruby_executable(ctx):
    requested = _ruby_attr(ctx, "ruby", "ruby")
    resolved = _resolve_host_executable(requested)
    if not resolved:
        fail(ctx["label"]["id"] + ": Ruby interpreter `" + requested + "` was not found")
    return resolved

def _ruby_rspec_executable(ctx):
    requested = _ruby_attr(ctx, "runner", "rspec")
    resolved = _resolve_host_executable(requested)
    if not resolved:
        fail(ctx["label"]["id"] + ": Ruby Specification runner `" + requested + "` was not found")
    return resolved

def _ruby_env(ctx, test_dir):
    env = {"HOME": execution_path(test_dir + "/home")}
    for name in _ruby_attr(ctx, "env_inherit", []):
        value = host_env(name)
        if value:
            env[name] = value
    for name, value in _ruby_attr(ctx, "env", {}).items():
        env[name] = value
    return env

def _ruby_rspec_inventory_formatter(target = None):
    report = "    @output.write(JSON.generate(@ids))"
    if target != None:
        ruby_target = "'" + target.replace("\\", "\\\\").replace("'", "\\'") + "'"
        report = '''    @output.chmod(0o600)
    target = %s
    header = '{"schema":"struo.test_inventory.v1","target":' + JSON.generate(target) + ',"units":['
    bytes = header.bytesize + 2
    @output.write(header)
    @ids.sort!.each_with_index do |id, index|
      entry = JSON.generate(target + "::" + id)
      bytes += entry.bytesize + (index.zero? ? 0 : 1)
      raise "RSpec inventory exceeds 1 MiB; disable direct_inventory" if bytes > 1024 * 1024
      @output.write(",") unless index.zero?
      @output.write(entry)
    end
    @output.write("]}")''' % ruby_target
    return '''require "json"
require "rspec/core/formatters"

class StruoRSpecInventoryFormatter
  RSpec::Core::Formatters.register self, :stop, :dump_summary

  def initialize(output)
    @output = output
  end

  def stop(notification)
    @ids = notification.examples.map(&:id)
  end

  def dump_summary(summary)
    return unless summary.errors_outside_of_examples_count == 0
%s
  end
end
''' % report

def ruby_rspec_direct_inventory_plan(ctx):
    args = ctx["args"]
    text = ctx["artifacts"][args["report"]]["text"]
    target = args["target"]
    prefix = target + "::"
    invalid = "invalid RSpec inventory formatter output"
    invalid_framing = invalid + ": expected compact JSON framing"
    # Check the compact formatter's JSON framing before the decoder can allocate a nested tree.
    framing = text.replace("\\\\", "").replace("\\\"", "")
    count = framing.count('"')
    if count < 10 or count % 2 or count > 10 + 2 * (1024 * 1024 // (len(prefix) + 8)):
        fail(invalid_framing)
    parts = framing.split('"')
    if parts[:7] != ["{", "schema", ":", "struo.test_inventory.v1", ",", "target", ":"] or parts[8:10] != [",", "units"]:
        fail(invalid_framing)
    if count == 10:
        if parts[-1] != ":[]}":
            fail(invalid_framing)
    else:
        if parts[10] != ":[" or parts[-1] != "]}":
            fail(invalid_framing)
        for i in range(12, count, 2):
            if parts[i] != ",":
                fail(invalid_framing)
    inventory = json_decode(text)
    if inventory["target"] != target:
        fail(invalid)
    option_prefix = prefix + "-"
    previous = ""
    for unit in inventory["units"]:
        if type(unit) != "string" or not unit.startswith(prefix) or unit.startswith(option_prefix) or "\x00" in unit or "\n" in unit or unit <= previous:
            fail(invalid)
        start = unit.rfind("[")
        if start <= len(prefix) or not unit.endswith("]"):
            fail(invalid)
        scope = unit[start + 1:-1]
        if scope.strip("0123456789:") or ":" not in scope or scope.startswith((":", "0")) or scope.endswith(":") or "::" in scope or ":0" in scope:
            fail(invalid)
        previous = unit
    write_path(args["inventory"], text)

def _ruby_rspec_adapter():
    return _ruby_coverage_adapter_support() + '''require "fileutils"
require "json"
require "open3"
require "optparse"

options = { sources: [], units: [] }
parser = OptionParser.new do |opts|
  StruoCoverage.configure(opts, options)
  opts.on("--struo-results PATH") { |value| options[:results] = value }
  opts.on("--struo-native-results PATH") { |value| options[:native_results] = value }
  opts.on("--struo-runner PATH") { |value| options[:runner] = value }
  opts.on("--struo-inventory-formatter PATH") { |value| options[:inventory_formatter] = value }
  opts.on("--struo-target TARGET") { |value| options[:target] = value }
  opts.on("--struo-source PATH") { |value| options[:sources] << value }
  opts.on("--struo-test-unit UNIT") { |value| options[:units] << value }
end
parser.order!(ARGV)
ARGV.shift if ARGV.first == "--"
runner_args = ARGV

prefix = options.fetch(:target) + "::"
selected = options[:units].map do |unit|
  unless unit.start_with?(prefix)
    warn "test unit does not belong to target: #{unit}"
    exit 2
  end
  unit.delete_prefix(prefix)
end
selection = selected.empty? ? options[:sources] : selected
native_results = options.fetch(:native_results)
inventory_formatter = options[:inventory_formatter] if options[:inventory]
args = runner_args + selection
if inventory_formatter
  args.concat(["--require", File.expand_path(inventory_formatter), "--format", "StruoRSpecInventoryFormatter"])
else
  args.concat(["--format", "RSpec::Core::Formatters::JsonFormatter"])
end
args.concat(["--out", native_results])
args << "--dry-run" if options[:inventory]
FileUtils.rm_f(options[:results]) if options[:inventory]
FileUtils.rm_f(native_results)
stdout, stderr, status = Open3.capture3(StruoCoverage.environment(options), options.fetch(:runner), *args)
$stdout.write(stdout)
$stderr.write(stderr)
exit_code = status.exitstatus || 1
def example_id(example)
  example["id"] || "#{example["file_path"]}:#{example["line_number"]}"
end

exit exit_code if options[:inventory] && exit_code != 0
native = (inventory_formatter || File.exist?(native_results)) ? JSON.parse(File.read(native_results)) : {"examples" => []}
if options[:inventory]
  if inventory_formatter
    valid_id = /\A[^-\x00\n][^\x00\n]*?\[[1-9]\d*(?::[1-9]\d*)+\]\z/
    unless native.is_a?(Array) && native.all? { |id| id.is_a?(String) && id.match?(valid_id) } && native.uniq.length == native.length
      abort "invalid RSpec inventory formatter output"
    end
    ids = native
  else
    abort "RSpec discovery reported errors outside examples" if native.dig("summary", "errors_outside_of_examples_count").to_i > 0
    ids = native.fetch("examples", []).map { |example| example_id(example) }
  end
  units = ids.map { |id| prefix + id }.sort
  File.write(options[:results], JSON.generate({"schema" => "struo.test_inventory.v1", "target" => options[:target], "units" => units}))
  exit 0
end
cases = native.fetch("examples", []).map do |example|
  id = example_id(example)
  native_status = example["status"] || "failed"
  status = native_status == "pending" ? "skipped" : native_status
  file = example["file_path"].to_s.sub(%r{\A\./}, "")
  attempt = {"status" => status}
  attempt["duration_ms"] = (example["run_time"] * 1000).round if status != "skipped" && example["run_time"].is_a?(Numeric)
  message = [example.dig("exception", "class"), example.dig("exception", "message")].compact.join(": ")
  attempt["failure"] = {"message" => message[0, 4000]} if status == "failed" && !message.empty?
  {
    "id" => options[:target] + "::" + id,
    "name" => example["full_description"] || example["description"] || id,
    "suite" => file,
    "file" => file,
    "status" => status,
    "attempts" => [attempt],
    "runner_metadata" => {
      "example_id" => id,
      "line" => example["line_number"],
      "duration_ms" => ((example["run_time"] || 0) * 1000).round,
    },
  }
end
passed = cases.count { |item| item["status"] == "passed" }
failed = cases.count { |item| item["status"] == "failed" }
skipped = cases.count { |item| item["status"] == "skipped" }
normalized = {
  "schema" => "struo.test_results.v1",
  "target" => options[:target],
  "runner" => {"type" => "rspec", "metadata" => {}},
  "status" => exit_code == 0 ? "passed" : "failed",
  "summary" => {"total" => cases.length, "passed" => passed, "failed" => failed, "skipped" => skipped, "flaky" => 0},
  "cases" => cases,
  "artifacts" => {
    "logs" => [File.join(File.dirname(options[:results]), "rspec.log")],
    "native_results" => [native_results],
  },
}
FileUtils.mkdir_p(File.dirname(options[:results])) unless Dir.exist?(File.dirname(options[:results]))
StruoCoverage.attach(normalized, options)
File.write(options[:results], JSON.pretty_generate(normalized))
exit exit_code
'''

def _ruby_minitest_adapter():
    return _ruby_coverage_adapter_support() + '''require "json"
require "open3"
require "optparse"
require "rbconfig"

options = { sources: [], units: [] }
parser = OptionParser.new do |opts|
  StruoCoverage.configure(opts, options)
  opts.on("--struo-results PATH") { |value| options[:results] = value }
  opts.on("--struo-native-results PATH") { |value| options[:native_results] = value }
  opts.on("--struo-target TARGET") { |value| options[:target] = value }
  opts.on("--struo-source PATH") { |value| options[:sources] << value }
  opts.on("--struo-test-unit UNIT") { |value| options[:units] << value }
end
parser.order!(ARGV)
ARGV.shift if ARGV.first == "--"
runner_args = ARGV
prefix = options.fetch(:target) + "::"
selected = options[:units].map do |unit|
  unless unit.start_with?(prefix)
    warn "test unit does not belong to target: #{unit}"
    exit 2
  end
  unit.delete_prefix(prefix)
end
sources = selected.empty? ? options[:sources] : selected
cases = []
native_chunks = []
sources.sort.each do |source|
  started = Process.clock_gettime(Process::CLOCK_MONOTONIC)
  stdout, stderr, status = Open3.capture3(StruoCoverage.environment(options), RbConfig.ruby, source, *runner_args)
  duration_ms = ((Process.clock_gettime(Process::CLOCK_MONOTONIC) - started) * 1000).round
  output = stdout + stderr
  native_chunks << "$ #{RbConfig.ruby} #{source}\n#{output}"
  case_status = status.success? ? "passed" : "failed"
  attempt = {"status" => case_status, "duration_ms" => duration_ms}
  attempt["failure"] = {"message" => output.strip[0, 4000]} if case_status == "failed" && !output.strip.empty?
  cases << {
    "id" => options[:target] + "::" + source,
    "name" => source,
    "suite" => source,
    "file" => source,
    "status" => case_status,
    "attempts" => [attempt],
    "runner_metadata" => {},
  }
end
passed = cases.count { |item| item["status"] == "passed" }
failed = cases.length - passed
File.write(options[:native_results], native_chunks.join("\n"))
normalized = {
  "schema" => "struo.test_results.v1",
  "target" => options[:target],
  "runner" => {"type" => "minitest", "metadata" => {"unit" => "file"}},
  "status" => failed == 0 ? "passed" : "failed",
  "summary" => {"total" => cases.length, "passed" => passed, "failed" => failed, "skipped" => 0, "flaky" => 0},
  "cases" => cases,
  "artifacts" => {
    "logs" => [File.join(File.dirname(options[:results]), "minitest.log")],
    "native_results" => [options[:native_results]],
  },
}
StruoCoverage.attach(normalized, options)
File.write(options[:results], JSON.pretty_generate(normalized))
exit(failed == 0 ? 0 : 1)
'''

def _ruby_test_info(ctx, runner_type, display_name, ruby, adapter, results, log, native_results, env):
    return {
        "schema": "struo.test_info.v1",
        "target": ctx["label"]["id"],
        "runner": {"type": runner_type, "display_name": display_name, "metadata": {}},
        "command": {"argv": [ruby, adapter], "env": env, "cwd": "."},
        "outputs": {"results": results, "logs": [log], "native_results": [native_results], "coverage": []},
        "listing": {"supported": True, "strategy": "normalized_results"},
        "filtering": {"case_filtering": "runner_args"},
        "sharding": {"supported": True, "granularity": _ruby_attr(ctx, "batching", "file")},
        "retries": {"supported": False, "default_attempts": 1},
        "execution": {"cacheable": not _ruby_attr(ctx, "coverage_per_test", False), "timeout_ms": _ruby_attr(ctx, "timeout_ms", None), "run_from_workspace_root": True},
        "labels": _ruby_attr(ctx, "labels", []),
        "metadata": {},
    }

def _ruby_test_impl(ctx, runner_type, display_name, adapter_source, adapter_name, file_units, runner = None):
    ruby = _ruby_executable(ctx)
    sources = glob(ctx["srcs"])
    inputs = _unique(sources + _file_globs(_ruby_attr(ctx, "config", [])) + _file_globs(_ruby_attr(ctx, "data", [])))
    test_dir = _test_output_dir(ctx)
    env = _ruby_env(ctx, test_dir)
    results = test_dir + "/test_results.json"
    log = test_dir + "/" + runner_type + ".log"
    native_results = test_dir + "/" + runner_type + ("-results.txt" if file_units else "-results.json")
    adapter = test_dir + "/" + adapter_name
    info = _ruby_test_info(ctx, runner_type, display_name, ruby, adapter, results, log, native_results, env)
    provider = {"label_id": ctx["label"]["id"], "target_kind": runner_type + "_test", "affected_inputs": inputs, "test_discovery_inputs": inputs, "test_info": info}
    version = host_command([ruby, "--version"]).strip()
    runner_version = host_command([runner, "--version"]).strip() if runner else "minitest"
    provider["portable_test_configuration"] = _portable_test_configuration(ctx, ["ruby", "runner"], [version, runner_version], env)
    measured = _ruby_attr(ctx, "coverage_per_test", False)
    coverage_sources = _file_globs(_ruby_attr(ctx, "coverage_sources", []))
    if measured:
        if not coverage_sources:
            fail("coverage_per_test requires nonempty coverage_sources")
        provider["affected_inputs"] = _unique(inputs + coverage_sources)
        provider["coverage_selection"] = {
            "inputs": inputs, "tool": "ruby-coverage",
            "tool_version": host_command([ruby, "-e", "print RUBY_VERSION"]).strip(),
            "platform": host_command([ruby, "-e", "print RUBY_PLATFORM"]).strip(),
            "configuration": {"instrumentation": coverage_sources, "runtime": provider["portable_test_configuration"]},
        }
    discovery = ctx["verb"] == "test-discovery"
    inventory = test_dir + "/inventory.json"
    provider["test_inventory"] = inventory
    if ctx["verb"] != "test" and not discovery:
        return provider
    if file_units and (discovery or measured):
        write_path(inventory, _json_encode({"schema": "struo.test_inventory.v1", "target": ctx["label"]["id"], "units": [ctx["label"]["id"] + "::" + source for source in sources]}))
        if discovery:
            return provider
    direct = (discovery or measured) and runner and _ruby_attr(ctx, "direct_inventory", False)
    if direct and host_os() == "windows":
        fail("direct_inventory requires a Unix host; set direct_inventory = false to use the Ruby adapter")
    if not direct or (measured and not discovery):
        write_path(adapter, adapter_source())
    argv = [ruby, adapter, "--struo-results", inventory if discovery or measured else results, "--struo-native-results", native_results]
    if runner:
        argv.extend(["--struo-runner", runner])
    argv.extend(["--struo-target", ctx["label"]["id"]])
    for source in sources:
        argv.extend(["--struo-source", source])
    filters = (ctx.get("test") or {}).get("filters") or []
    for unit in ([] if discovery or measured else filters):
        argv.extend(["--struo-test-unit", unit])
    action_inputs = _unique(inputs + [adapter])
    if discovery or measured:
        argv.append("--struo-inventory")
        if runner and (direct or _ruby_attr(ctx, "compact_inventory", False)):
            formatter = test_dir + "/struo_rspec_inventory_formatter.rb"
            write_path(formatter, _ruby_rspec_inventory_formatter(ctx["label"]["id"] if direct else None))
            argv.extend(["--struo-inventory-formatter", formatter])
            action_inputs.append(formatter)
    argv.append("--")
    argv.extend(_ruby_attr(ctx, "args", []))
    runner_identity = ""
    if runner:
        runner_identity = "\x00runner\x00" + runner + "\x00" + runner_version
    if direct:
        runner_args = _ruby_attr(ctx, "args", [])
        if runner_args and runner_args[0] == "--":
            runner_args = runner_args[1:]
        run_action(
            display_name = "Discover RSpec examples · " + ctx["label"]["name"],
            presentation = _action_metadata(context = [_action_context("ruby.runner", runner_type)]),
            source_files = _action_source_files(inputs),
            argv = [runner] + runner_args + sources + ["--require", execution_path(formatter), "--format", "StruoRSpecInventoryFormatter", "--out", private_path(native_results), "--dry-run"],
            inputs = _unique(inputs + [formatter]), outputs = [log, native_results],
            clean_paths = [inventory, log, native_results], create_dirs = [test_dir, test_dir + "/home"],
            env = env, stdout = log, stderr = log, cacheable = False,
            private_artifact_outputs = True,
            toolchain_identity = "struo.rspec.direct_inventory.v1" + runner_identity,
            identifier = ctx["label"]["id"] + ":rspec-discovery",
        )
        expand_actions(
            implementation = "ruby_rspec_direct_inventory_plan", inputs = [native_results], outputs = [inventory],
            args = {"target": ctx["label"]["id"], "report": native_results, "inventory": inventory},
            read_artifacts = {native_results: 1024 * 1024},
        )
    elif not measured or not file_units:
        run_action(
            display_name = "Run " + runner_type + " tests · " + ctx["label"]["name"],
            presentation = _action_metadata(context = [_action_context("ruby.runner", runner_type)]),
            source_files = _action_source_files(action_inputs),
            argv = argv,
            inputs = action_inputs,
            outputs = [inventory, log, native_results] if discovery or measured else [test_dir, results, log, native_results],
            clean_paths = [inventory, log, native_results] if discovery or measured else [results, log, native_results],
            create_dirs = [test_dir, test_dir + "/home"],
            env = env,
            stdout = log,
            stderr = log,
            cacheable = not discovery and not measured,
            toolchain_identity = "struo." + runner_type + ".v2\x00" + ruby + "\x00" + version + runner_identity,
            identifier = ctx["label"]["id"] + ":" + runner_type,
        )
    if measured and not discovery:
        hook = test_dir + "/struo_ruby_coverage.rb"
        write_path(hook, _ruby_coverage_hook())
        isolated = [ruby, adapter, "--struo-target", ctx["label"]["id"], "--struo-coverage-hook", hook]
        if runner:
            isolated.extend(["--struo-runner", runner])
        for source in sources:
            isolated.extend(["--struo-source", source])
        for source in coverage_sources:
            isolated.extend(["--struo-coverage-source", source])
        expand_actions(
            implementation = "isolated_test_coverage_plan", inputs = [inventory], outputs = [results],
            args = {"target": ctx["label"]["id"], "inventory": inventory, "directory": test_dir,
                    "argv": isolated, "inputs": _unique(inputs + coverage_sources + [adapter, hook]),
                    "env": env, "runner_args": ["--"] + _ruby_attr(ctx, "args", []),
                    "filters": filters, "output": results, "success_exit_codes": [0, 1, 2],
                    "identity": "struo.ruby.coverage.v1\x00" + content_sha256(_json_encode(provider["coverage_selection"]))},
        )
    return provider

def _ruby_rspec_impl(ctx):
    return _ruby_test_impl(ctx, "rspec", "Ruby Specification", _ruby_rspec_adapter, "struo_rspec_adapter.rb", False, _ruby_rspec_executable(ctx))

def _ruby_minitest_impl(ctx):
    return _ruby_test_impl(ctx, "minitest", "Minitest", _ruby_minitest_adapter, "struo_minitest_adapter.rb", True)

_RUBY_TEST_ATTRS = [
    attr("ruby", "string", default = "\"ruby\"", docs = "Ruby interpreter executable name, absolute path, or workspace-relative path.", configurable = False),
    attr("config", "list<string>", default = "[\"Gemfile\", \"Gemfile.lock\"]", docs = "Configuration and dependency inputs.", configurable = False),
    attr("data", "list<string>", default = "[]", docs = "Runtime data inputs read by tests.", configurable = False),
    attr("args", "list<string>", default = "[]", docs = "Additional runner arguments.", configurable = False),
    attr("coverage_per_test", "bool", default = "false", docs = "Measure each declared execution unit independently using Ruby Coverage for approximate selection. RSpec units are examples; Minitest units are complete file invocations.", configurable = False),
    attr("coverage_sources", "list<string>", default = "[]", docs = "Product Ruby source globs to instrument, required for coverage_per_test.", configurable = False),
    attr("env", "map<string,string>", default = "{}", docs = "Environment variables for test execution.", configurable = True),
    attr("env_inherit", "list<string>", default = "[]", docs = "Host environment variables inherited by name.", configurable = False),
    attr("batching", "string", default = "\"file\"", docs = "Automatic batch granularity: `file`, `case`, or `target`.", configurable = False),
    attr("labels", "list<string>", default = "[]", docs = "Labels exposed through test discovery."),
    attr("timeout_ms", "int", docs = "Optional test timeout in milliseconds.", configurable = False),
]

rspec_test = target_kind(
    docs = "Runs Ruby Specification examples through Struo with exact example filtering, normalized results, and automatic batching.",
    attrs = _RUBY_TEST_ATTRS + [
        attr("runner", "string", default = "\"rspec\"", docs = "Ruby Specification runner executable name, absolute path, or workspace-relative path.", configurable = False),
        attr("compact_inventory", "bool", default = "false", docs = "Use a compact discovery formatter with RSpec 3 runners that support custom formatters.", configurable = False),
        attr("direct_inventory", "bool", default = "false", docs = "On Unix, run local, unsandboxed RSpec 3 discovery directly with a compact private report limited to 1 MiB. The runner must configure its own environment, honor the absolute --out path, and finish writing before exit. Leave this off if discovery requires setup in the configured Ruby launcher.", configurable = False),
    ],
    deps = [dep("deps", [], "Targets whose inputs should affect this test suite.")],
    providers = ["struo_test_info"],
    verbs = [verb("test", ["default", "test_results", "logs"]), verb("test-discovery", ["test_inventory"])],
    tools = [_RUBY_TOOL, _RSPEC_TOOL],
    examples = [example("rspec-test-minimal", name = "Minimal Ruby Specification suite", use_when = "You want Ruby examples with normalized results and automatic batching.")],
    impl = _ruby_rspec_impl,
)

minitest_test = target_kind(
    docs = "Runs Minitest files through Struo with stable file discovery, exact file filtering, normalized results, and automatic batching.",
    attrs = _RUBY_TEST_ATTRS,
    deps = [dep("deps", [], "Targets whose inputs should affect this test suite.")],
    providers = ["struo_test_info"],
    verbs = [verb("test", ["default", "test_results", "logs"]), verb("test-discovery", ["test_inventory"])],
    tools = [_RUBY_TOOL],
    examples = [example("minitest-test-minimal", name = "Minimal Minitest suite", use_when = "You want Ruby Minitest files scheduled independently by Struo.")],
    impl = _ruby_minitest_impl,
)
