# frozen_string_literal: true

require "timeout"
require "tmpdir"
require "open3"

$LOAD_PATH.unshift(File.expand_path("lib", __dir__))
require "struo"

def assert_raises_struo_error
  yield
rescue Struo::Error
  return
else
  raise "expected Struo::Error"
end

def assert_command_fails(command, env = {})
  _stdout, stderr, status = Open3.capture3(env, *command)
  raise "expected command to fail" if status.success?
  raise "expected missing library failure" unless stderr.match?(/missing|cannot open|no such file/i)
end

Dir.mktmpdir("struo-ruby-") do |dir|
  ENV["XDG_CACHE_HOME"] = dir

  cache = Struo::Cache.new
  blob_digest = cache.put_blob("hello")

  raise "digest mismatch" unless Struo.digest("hello") == blob_digest
  raise "empty digest mismatch" unless Struo.digest("") == cache.put_blob("")
  raise "utf8 digest mismatch" unless Struo.digest("é") == Struo.digest("é".encode(Encoding::UTF_8))
  raise "blob missing" unless cache.has_blob?(blob_digest)
  raise "blob content mismatch" unless cache.get_blob(blob_digest) == "hello"
  raise "empty blob mismatch" unless cache.get_blob(Struo.digest("")) == ""

  explicit_cache = Struo::Cache.new(local_cache_root: File.join(dir, "explicit-cache"))
  input_path = File.join(dir, "input.bin")
  output_path = File.join(dir, "nested", "output.bin")
  File.binwrite(input_path, "file payload")
  file_digest = explicit_cache.put_file(input_path)
  raise "file byte count mismatch" unless explicit_cache.get_blob_to_file(file_digest, output_path) == 12
  raise "file content mismatch" unless File.binread(output_path) == "file payload"
  raise "explicit cache leaked into default cache" if cache.has_blob?(file_digest)
  begin
    Struo::Cache.new(local_cache_root: dir, workspace_root: dir)
    raise "expected conflicting cache roots to fail"
  rescue ArgumentError
  end

  action_key = Struo::ActionKey.new("compile")
                              .add_bytes("tool", "swiftc")
                              .add_digest("source", Struo.digest("source"))
  raise "action key is unstable" unless action_key.digest == action_key.digest
  other_key = Struo::ActionKey.new("link")
                            .add_bytes("tool", "swiftc")
                            .add_digest("source", Struo.digest("source"))
  raise "action key namespace was ignored" if action_key.digest == other_key.digest
  assert_raises_struo_error { cache.get_blob("not-a-digest") }
  assert_raises_struo_error { cache.has_blob?("not-a-digest") }

  begin
    cache.get_blob(Struo.digest("absent"))
    raise "expected missing content to fail"
  rescue Struo::Error => e
    raise "missing content has the wrong kind: #{e.kind}" unless e.kind == :not_found
  end

  action_digest = Struo.digest("action")
  result = Struo::ActionResult.new(
    exit_code: 0,
    stdout: blob_digest,
    stderr: nil,
    outputs: {},
  )
  raise "outputs should be frozen" unless result.outputs.frozen?

  raise "put action failed" unless cache.put_action_result(result, action_digest: action_digest)
  raise "action mismatch" unless cache.get_action_result(action_digest) == result
  raise "forget failed" unless cache.forget_action(action_digest)
  raise "action still present" unless cache.get_action_result(action_digest).nil?
  assert_raises_struo_error { cache.put_action_result(result, action_digest: "not-a-digest") }
  assert_raises_struo_error { cache.get_action_result("not-a-digest") }
  assert_raises_struo_error { cache.forget_action("not-a-digest") }
  raise "stats failed" unless cache.stats.blob_count.is_a?(Integer)

  %w[one two three].map { |value| Thread.new { cache.put_blob(value) } }.each(&:value)

  compute_cache = Struo::Cache.new(local_cache_root: File.join(dir, "compute-cache"))
  source = File.join(dir, "source")
  Dir.mkdir(source)
  File.write(File.join(source, "input.txt"), "hello\n")
  compute = Struo::Compute.new(
    pool: [{ provider: "here", executor: "local" }],
    state_root: File.join(dir, "compute-state"),
  )
  uppercase = lambda do |**options|
    compute.run(
      compute_cache,
      ["/bin/sh", "-c", "tr a-z A-Z < src/input.txt > result.txt"],
      env: { "PATH" => "/usr/bin:/bin" },
      inputs: { "src" => compute_cache.put_tree(source) },
      outputs: ["result.txt"],
      timeout: 60,
      **options,
    )
  end
  first = uppercase.call
  raise "action failed" unless first.success? && first.placement == "here" && !first.cached?
  restored = File.join(dir, "restored", "result.txt")
  compute_cache.get_tree(first.result.outputs.fetch("result.txt"), restored)
  raise "action output mismatch" unless File.read(restored) == "HELLO\n"
  second = uppercase.call
  raise "unchanged action ran again" unless second.cached? && second.action_digest == first.action_digest
  raise "cache_policy: :off reused a result" if uppercase.call(cache_policy: :off).cached?
  assert_raises_struo_error { uppercase.call(cpus: 1_000_000) }

  ticks = 0
  ticker = Thread.new { loop { sleep 0.02; ticks += 1 } }
  marker = File.join(dir, "marker")
  begin
    Timeout.timeout(1) do
      compute.run(
        compute_cache,
        ["/bin/sh", "-c", "sleep 3; touch #{marker}"],
        env: { "PATH" => "/usr/bin:/bin" },
        cache_policy: :off,
      )
    end
    raise "a slow command was not interrupted"
  rescue Timeout::Error
  end
  ticker.kill
  raise "a running command blocked other threads (#{ticks} ticks)" if ticks < 20
  sleep 3
  raise "an interrupted command kept running" if File.exist?(marker)

  root = File.join(dir, "graph")
  Dir.mkdir(root)
  File.write(File.join(root, "words.txt"), "pear\nfig\n")
  graph = Struo::Graph.new(root)
                     .target(:genrule, "words", srcs: ["words.txt"], outs: ["sorted.txt"], cmd: "sort $< > $@; echo sorted")
                     .target(:genrule, "count", srcs: ["./words"], outs: ["count.txt"], cmd: "grep -c . $< > $@")
  events = []
  built = graph.build(targets: ["count"], cache: compute_cache) { |event| events << event }
  path, digest = built.fetch("count").outputs.first
  raise "graph output mismatch" unless File.read(File.join(root, path)) == "2\n" && compute_cache.has_blob?(digest)
  raise "graph was cached" if built.fetch("count").cached?
  finished = events.filter_map { |event| event[:target] if event[:event] == :target_finished }
  raise "graph events mismatch: #{events}" unless finished == %w[words count]
  log = events.filter_map { |event| event[:text] if event in { event: :log, stream: :stdout } }.join
  raise "graph log mismatch: #{log}" unless log.include?("sorted\n")
  rebuilt = graph.build(cache: compute_cache)
  raise "graph was not cached" unless rebuilt.keys == %w[words count] && rebuilt.values.all?(&:cached?)

  snapshot = Struo::Graph.from_files(
    "struo.star" => <<~STAR,
      genrule(name = "copy", srcs = select({"chosen": ["a.txt"], "default": ["b.txt"]}), outs = ["out"], cmd = "cat $< > $@")
    STAR
    "a.txt" => { digest: compute_cache.put_blob("selected") },
    "b.txt" => "default",
    "empty" => { directory: true },
  )
  begin
    snapshot.build(targets: ["copy"])
    raise "expected a hosted graph to require a cache"
  rescue ArgumentError => e
    raise unless e.message.include?("requires a Cache")
  end
  selected = snapshot.build(targets: ["copy"], config: { token: "chosen" }, cache: compute_cache)
  copy = File.join(dir, "selected")
  compute_cache.get_tree(selected.fetch("copy").outputs.values.first, copy)
  raise "incorrect snapshot input" unless File.read(copy) == "selected"

  bytes = "\x00\xff".b
  typed = Struo::Graph.from_files("input" => bytes)
                      .target(:genrule, "copy", srcs: ["input"], outs: ["out"], cmd: "cat $< > $@")
                      .build(cache: compute_cache)
  binary = File.join(dir, "binary")
  compute_cache.get_tree(typed.fetch("copy").outputs.values.first, binary)
  raise "incorrect snapshot bytes" unless File.binread(binary) == bytes

  begin
    Struo::Graph.new(root).target(:genrul, "typo").build(cache: compute_cache)
    raise "expected a wrong kind to fail"
  rescue Struo::BuildError => e
    raise "build error lacks its target" unless e.kind == :invalid_graph && e.target == "typo" && !e.repairs.empty?
  end
  begin
    Struo::Graph.new(root).target(:genrule, "bad", outs: ["o"], cmd: "exit 3").build(cache: compute_cache)
    raise "expected a failing command to fail"
  rescue Struo::BuildError => e
    raise "a failed command lacks its target" unless e.kind == :build_failed && e.target == "bad"
  end
  marker = File.join(dir, "graph-marker")
  slow = Struo::Graph.new(root).target(:genrule, "slow", outs: ["slow.txt"], cmd: "echo started; sleep 2; touch #{marker}; touch $@")
  begin
    slow.build(cache: compute_cache) { |event| raise "enough" if event[:text]&.include?("started\n") }
    raise "expected the block to stop the build"
  rescue RuntimeError => e
    raise unless e.message == "enough"
  end
  sleep 2.5
  raise "a stopped build kept running" if File.exist?(marker)

  shared = File.join(dir, "shared")
  Dir.mkdir(shared)
  infrastructure = {
    providers: { files: { kind: "object_store", url: "file://#{shared}" }, here: { kind: "local" } },
    cache: "files",
    execution: "here",
    credentials: { "FARM_TOKEN" => "424242" },
  }
  open = lambda do |name, **changes|
    Struo::Cache.new(local_cache_root: File.join(dir, name), infrastructure: infrastructure.merge(changes))
  end
  publishing = open.call("publishing")
  shared_digest = publishing.put_blob("shared at run time")
  raise "infrastructure was not used" unless open.call("reading").get_blob(shared_digest) == "shared at run time"
  placed = Struo::Compute.new(state_root: File.join(dir, "state")).run(publishing, ["/bin/sh", "-c", "exit 0"])
  raise "infrastructure did not place the command" unless placed.placement == "here"
  raise "a cache prints credentials" if publishing.inspect.include?("424242")
  begin
    open.call("wrong", credentials: { "FARM_TOKEN" => nil }).stats
    raise "expected a missing credential to fail"
  rescue Struo::Error => e
    raise unless e.kind == :invalid_argument && e.message.include?("FARM_TOKEN")
  end

  report = compute_cache.collect_garbage(max_bytes: 0)
  raise "recently used entries were collected" unless report.removed.zero? && report.bytes_after.positive?

  assert_command_fails(
    [
      RbConfig.ruby,
      "-I#{File.expand_path("lib", __dir__)}",
      "-e",
      "require 'struo'",
    ],
    "STRUO_LIBRARY_PATH" => "/missing/libstruo.dylib",
  )
end
