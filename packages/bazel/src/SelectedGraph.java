package dev.struo.bazel;

import com.google.common.collect.ImmutableList;
import com.google.common.collect.ImmutableMap;
import com.google.devtools.build.lib.bazel.bzlmod.AbridgedModule;
import com.google.devtools.build.lib.bazel.bzlmod.BazelDepGraphValue;
import com.google.devtools.build.lib.bazel.bzlmod.BazelLockFileValue;
import com.google.devtools.build.lib.bazel.bzlmod.GsonTypeAdapterUtil;
import com.google.devtools.build.lib.bazel.bzlmod.Module;
import com.google.devtools.build.lib.bazel.bzlmod.ModuleKey;
import com.google.devtools.build.lib.bazel.bzlmod.Version;
import com.google.devtools.build.lib.cmdline.RepositoryName;
import com.google.devtools.build.lib.cmdline.Label;
import com.google.devtools.build.lib.skyframe.RepositoryMappingValue;
import com.google.devtools.build.skyframe.SkyFunctionException;
import com.google.gson.JsonArray;
import com.google.gson.JsonObject;
import com.google.gson.JsonParser;
import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.LinkedHashMap;
import java.util.LinkedHashSet;

record SelectedGraph(BazelDepGraphValue graph, ImmutableMap<RepositoryName, Repository> repositories,
    ImmutableMap<RepositoryName, RepositoryMappingValue> extensionMappings,
    ImmutableMap<String, String> extensionProducers,
    SelectedRepository repositoryEvaluation, BazelLockFileValue extensionLockfile) {
  record Repository(String state, String root, String producer) {}

  static SelectedGraph read(Path input, Path workspace) throws Exception {
    JsonObject document;
    try (var stream = Files.newInputStream(input)) {
      byte[] bytes = stream.readNBytes(8 * 1024 * 1024 + 1);
      if (bytes.length > 8 * 1024 * 1024) throw new IOException("selected graph exceeds 8 MiB");
      document = JsonParser.parseString(new String(bytes, java.nio.charset.StandardCharsets.UTF_8)).getAsJsonObject();
    }
    if (!document.get("format").toString().equals("1")) throw new IOException("unsupported selected graph format");
    var records = new LinkedHashMap<String, JsonObject>();
    var keys = new LinkedHashMap<String, ModuleKey>();
    var canonical = ImmutableMap.<RepositoryName, ModuleKey>builder();
    for (var value : document.getAsJsonArray("modules")) {
      var module = value.getAsJsonObject();
      String id = string(module, "key");
      if (!id.equals("<root>") && (id.indexOf('@') < 1 || id.indexOf('@') != id.lastIndexOf('@'))) {
        throw new IOException("invalid selected module key " + id);
      }
      ModuleKey key = ModuleKey.fromString(id.endsWith("@") ? id + "_" : id);
      if (!id.equals("<root>") && !key.name().equals(string(module, "name"))) {
        throw new IOException("selected module key disagrees with its name and version: " + id);
      }
      if (!key.equals(ModuleKey.ROOT) && !key.version().equals(Version.EMPTY)
          && !key.version().equals(Version.parse(string(module, "version")))) {
        throw new IOException("selected module key disagrees with its declared version: " + id);
      }
      if (records.put(id, module) != null) throw new IOException("duplicate selected module " + id);
      keys.put(id, key);
      var repo = RepositoryName.create(string(module, "canonical_name"));
      if (repo.isMain() != key.equals(ModuleKey.ROOT)) throw new IOException("canonical main cannot be redirected");
      canonical.put(repo, key);
    }
    var pending = new ArrayList<String>();
    pending.add("<root>");
    var bfs = new LinkedHashSet<String>();
    for (int i = 0; i < pending.size(); i++) {
      String id = pending.get(i);
      if (!bfs.add(id)) continue;
      var record = records.get(id);
      if (record == null) throw new IOException("unknown selected module " + id);
      for (var alias : dependencies(record)) pending.add(string(record.getAsJsonObject("deps"), alias));
    }
    if (!new ArrayList<>(bfs).equals(new ArrayList<>(records.keySet()))) {
      throw new IOException("selected modules must have complete breadth-first order");
    }
    var lookup = canonical.buildOrThrow();
    var extensions = SelectedExtensions.read(document.getAsJsonArray("extensions"), keys, lookup);
    var modules = ImmutableMap.<ModuleKey, Module>builder();
    for (var entry : records.entrySet()) {
      var record = entry.getValue();
      var deps = ImmutableMap.<String, ModuleKey>builder();
      for (var alias : dependencies(record)) {
        RepositoryName.validateUserProvidedRepoName(alias);
        deps.put(alias, keys.get(string(record.getAsJsonObject("deps"), alias)));
      }
      modules.put(keys.get(entry.getKey()), Module.builder()
          .setKey(keys.get(entry.getKey())).setName(string(record, "name"))
          .setVersion(Version.parse(string(record, "version"))).setRepoName(string(record, "repo_name"))
          .setDeps(deps.buildOrThrow()).setExtensionUsages(ImmutableList.copyOf(extensions.usages().column(keys.get(entry.getKey())).values()))
          .setToolchainsToRegister(strings(record, "toolchains"))
          .setExecutionPlatformsToRegister(strings(record, "execution_platforms"))
          .setFlagAliases(stringMap(record, "flag_aliases")).build());
    }
    var selectedModules = modules.buildOrThrow();
    var repositories = ImmutableMap.<RepositoryName, Repository>builder();
    Path actualWorkspace = workspace.toRealPath();
    var admittedRoots = new ReadyRoots();
    for (var entry : document.getAsJsonObject("repositories").entrySet()) {
      RepositoryName name = RepositoryName.create(entry.getKey());
      if (name.isMain() || (!lookup.containsKey(name) && !extensions.generated().containsKey(name))) {
        throw new IOException("undeclared repository " + name);
      }
      var record = entry.getValue().getAsJsonObject();
      String state = string(record, "state");
      String producer = string(record, "producer");
      if (producer.isEmpty()) throw new IOException("repository producer must not be empty");
      String root = "";
      if (state.equals("ready")) {
        root = admittedRoots.admit(actualWorkspace, string(record, "root"));
      } else if (!state.equals("pending")) {
        throw new IOException("invalid repository state " + state);
      }
      repositories.put(name, new Repository(state, root, producer));
    }
    var roots = repositories.buildOrThrow();
    for (var repo : lookup.keySet()) {
      if (!repo.isMain() && !roots.containsKey(repo)) throw new IOException("selected repository has no producer: " + repo);
    }
    for (var repo : extensions.generated().keySet()) {
      if (!roots.containsKey(repo)) throw new IOException("generated repository has no producer: " + repo);
    }
    for (var repo : extensions.overrides().values()) {
      if (!repo.isMain() && !roots.containsKey(repo)) throw new IOException("extension override is undeclared: " + repo);
    }
    var abridged = selectedModules.values().stream().map(AbridgedModule::from).collect(ImmutableList.toImmutableList());
    var graph = BazelDepGraphValue.create(selectedModules, lookup, abridged,
        extensions.usages(), extensions.names(), extensions.overrides());
    for (var key : selectedModules.keySet()) graph.getFullRepoMapping(key);
    for (var usage : extensions.usages().cellSet()) {
      var owner = graph.getCanonicalRepoNameLookup().inverse().get(usage.getColumnKey());
      var label = Label.parseWithRepoContext(usage.getValue().getExtensionBzlFile(),
          Label.RepoContext.of(owner, graph.getFullRepoMapping(usage.getColumnKey())));
      if (!label.equals(usage.getRowKey().bzlFileLabel())) {
        throw new IOException("extension declaration label does not match its selected identity");
      }
    }
    var lock = GsonTypeAdapterUtil.LOCKFILE_GSON.toJsonTree(BazelLockFileValue.EMPTY_LOCKFILE).getAsJsonObject();
    if (document.has("extension_lockfile") && document.has("extension_lockfile_json")) {
      throw new IOException("extension lockfile must have exactly one encoding");
    }
    if (document.has("extension_lockfile_json")) {
      var supplied = JsonParser.parseString(string(document, "extension_lockfile_json")).getAsJsonObject();
      for (var entry : supplied.entrySet()) lock.add(entry.getKey(), entry.getValue());
    }
    if (document.has("extension_lockfile")) {
      for (var entry : document.getAsJsonObject("extension_lockfile").entrySet()) lock.add(entry.getKey(), entry.getValue());
    }
    var extensionLockfile = GsonTypeAdapterUtil.LOCKFILE_GSON.fromJson(lock, BazelLockFileValue.class);
    if (extensionLockfile.getLockFileVersion() != BazelLockFileValue.LOCK_FILE_VERSION
        || extensionLockfile.getModuleExtensions() == null || extensionLockfile.getFacts() == null
        || extensionLockfile.getFactsVersions() == null) throw new IOException("invalid supplied extension lockfile");
    var producers = ImmutableMap.<String, String>builder();
    if (document.has("extension_producers")) {
      for (var entry : document.getAsJsonObject("extension_producers").entrySet()) {
        if (graph.getExtensionUniqueNames().entrySet().stream().noneMatch(
            extension -> !extension.getKey().isInnate() && extension.getValue().equals(entry.getKey()))) {
          throw new IOException("extension producer must name a declared regular extension");
        }
        var producer = string(document.getAsJsonObject("extension_producers"), entry.getKey());
        if (producer.isEmpty()) throw new IOException("extension producer must not be empty");
        producers.put(entry.getKey(), producer);
      }
    }
    return new SelectedGraph(graph, roots, extensions.mappings(graph), producers.buildOrThrow(),
        SelectedRepository.read(document, roots, graph, workspace), extensionLockfile);
  }

  void demandExtension(RepositoryName name) throws SkyFunctionException {
    for (var entry : extensionProducers.entrySet()) {
      if (!name.getName().startsWith(entry.getKey() + "+")) continue;
      SelectedMain.outcome.pending(name.getName(), entry.getValue());
      throw new SkyFunctionException(new SelectedOutcome.PendingRepositoryException(
          "STRUO_EXTENSION_PENDING: " + name + " producer=" + entry.getValue()),
          SkyFunctionException.Transience.PERSISTENT) {};
    }
  }

  private static ImmutableList<String> dependencies(JsonObject record) throws IOException {
    var deps = record.getAsJsonObject("deps");
    var order = record.has("dependency_order") ? strings(record, "dependency_order")
        : ImmutableList.copyOf(deps.keySet());
    if (order.size() != deps.size() || !new LinkedHashSet<>(order).equals(deps.keySet())) {
      throw new IOException("selected module dependency order must contain every alias exactly once");
    }
    return order;
  }

  static String string(JsonObject object, String name) {
    if (!object.get(name).isJsonPrimitive() || !object.get(name).getAsJsonPrimitive().isString()) {
      throw new IllegalArgumentException("selected graph field must be a string: " + name);
    }
    return object.get(name).getAsString();
  }

  static ImmutableList<String> strings(JsonObject object, String name) {
    JsonArray values = object.has(name) ? object.getAsJsonArray(name) : new JsonArray();
    var result = ImmutableList.<String>builder();
    for (var value : values) result.add(value.getAsString());
    return result.build();
  }

  static ImmutableMap<String, String> stringMap(JsonObject object, String name) {
    var result = ImmutableMap.<String, String>builder();
    if (object.has(name)) {
      var values = object.getAsJsonObject(name);
      for (var key : values.keySet()) result.put(key, string(values, key));
    }
    return result.buildOrThrow();
  }
}
