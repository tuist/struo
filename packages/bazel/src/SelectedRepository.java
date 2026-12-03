package dev.struo.bazel;

import com.google.devtools.build.lib.analysis.BlazeDirectories;
import com.google.devtools.build.lib.bazel.bzlmod.GsonTypeAdapterUtil;
import com.google.devtools.build.lib.bazel.bzlmod.BazelDepGraphValue;
import com.google.devtools.build.lib.bazel.bzlmod.ExternalDepsException;
import com.google.devtools.build.lib.bazel.bzlmod.ModuleKey;
import com.google.devtools.build.lib.bazel.bzlmod.RepoSpec;
import com.google.devtools.build.lib.bazel.bzlmod.RepoRuleId;
import com.google.devtools.build.lib.bazel.repository.RepoDefinition;
import com.google.devtools.build.lib.bazel.repository.RepoDefinitionFunction;
import com.google.devtools.build.lib.bazel.repository.RepoDefinitionValue;
import com.google.devtools.build.lib.bazel.repository.RepoRule;
import com.google.common.collect.ImmutableList;
import com.google.common.hash.Hashing;
import com.google.devtools.build.lib.cmdline.Label;
import com.google.devtools.build.lib.cmdline.LabelSyntaxException;
import com.google.devtools.build.lib.cmdline.RepositoryMapping;
import com.google.devtools.build.lib.cmdline.RepositoryName;
import com.google.devtools.build.lib.cmdline.PackageIdentifier;
import com.google.devtools.build.lib.packages.LabelConverter;
import com.google.devtools.build.lib.skyframe.BzlLoadFunction;
import com.google.devtools.build.lib.skyframe.PrecomputedValue;
import com.google.devtools.build.lib.vfs.PathFragment;
import com.google.devtools.build.skyframe.SkyFunction;
import com.google.devtools.build.skyframe.SkyFunctionException;
import com.google.devtools.build.skyframe.SkyValue;
import com.google.gson.JsonObject;
import java.io.IOException;
import java.lang.reflect.InvocationTargetException;
import java.nio.file.Files;
import java.nio.file.LinkOption;
import java.nio.file.Path;
import java.util.Map;
import net.starlark.java.eval.StarlarkThread;
import net.starlark.java.syntax.Location;

record SelectedRepository(RepositoryName name, RepoSpec spec, String originalName, ModuleKey declarationOwner) {
  static SelectedRepository read(JsonObject document,
      Map<RepositoryName, SelectedGraph.Repository> repositories, BazelDepGraphValue graph,
      Path workspace) throws Exception {
    if (!document.has("repository_evaluation")) return null;
    var record = document.getAsJsonObject("repository_evaluation");
    var name = RepositoryName.create(SelectedGraph.string(record, "canonical_name"));
    var repository = repositories.get(name);
    if (repository == null || !repository.state().equals("pending")) {
      throw new IOException("repository evaluation requires a declared pending producer");
    }
    if (record.has("spec_json") == record.has("spec")) {
      throw new IOException("repository evaluation requires exactly one specification encoding");
    }
    var spec = record.has("spec_json")
        ? GsonTypeAdapterUtil.LOCKFILE_GSON.fromJson(SelectedGraph.string(record, "spec_json"), RepoSpec.class)
        : GsonTypeAdapterUtil.LOCKFILE_GSON.fromJson(record.get("spec"), RepoSpec.class);
    if (spec == null || spec.repoRuleId() == null || spec.attributes() == null) {
      throw new IOException("repository evaluation requires a complete native repository specification");
    }
    if (record.has("patch_digests")) {
      var digests = record.getAsJsonObject("patch_digests");
      var patches = (Iterable<?>) spec.attributes().attributes().getOrDefault("patches", ImmutableList.of());
      var observed = new java.util.HashSet<String>();
      for (var patch : patches) {
        if (!(patch instanceof Label label) || !label.getRepository().isMain()) {
          throw new IOException("selected module patch must be a main repository label");
        }
        var relative = label.toPathFragment().getPathString();
        var path = workspace.resolve(relative);
        if (!Files.isRegularFile(path, LinkOption.NOFOLLOW_LINKS)
            || !path.toRealPath().startsWith(workspace.toRealPath())
            || !com.google.common.io.Files.asByteSource(path.toFile()).hash(Hashing.sha256()).toString()
                .equals(SelectedGraph.string(digests, relative))) {
          throw new IOException("Bazel module patch changed after selection: " + label);
        }
        observed.add(relative);
      }
      if (!observed.equals(digests.keySet())) throw new IOException("unexpected selected module patch digest");
    }
    String originalName = record.has("original_name") ? SelectedGraph.string(record, "original_name") : null;
    ModuleKey owner = null;
    if (record.has("declaration_owner")) {
      String key = SelectedGraph.string(record, "declaration_owner");
      owner = ModuleKey.fromString(key.endsWith("@") ? key + "_" : key);
      if (!graph.getDepGraph().containsKey(owner)) throw new IOException("unknown repository declaration owner");
      if (originalName == null || !originalName.equals(spec.attributes().attributes().get("name"))) {
        throw new IOException("repository declaration requires its original call name");
      }
      RepositoryName.validateUserProvidedRepoName(originalName);
      var repositoryName = graph.getCanonicalRepoNameLookup().inverse().get(owner);
      var moduleLabel = Label.parseCanonical("@@" + repositoryName.getName() + "//:MODULE.bazel");
      boolean declared = false;
      for (var entry : graph.getExtensionUniqueNames().entrySet()) {
        if (!entry.getKey().bzlFileLabel().equals(moduleLabel)
            || !name.getName().equals(entry.getValue() + "+" + originalName)) continue;
        String identity = entry.getKey().extensionName();
        int separator = identity.lastIndexOf(' ');
        if (separator < 1 || !identity.substring(separator + 1).equals(spec.repoRuleId().ruleName())) continue;
        var label = Label.parseWithRepoContext(identity.substring(0, separator),
            Label.RepoContext.of(repositoryName, graph.getFullRepoMapping(owner)));
        declared = label.equals(spec.repoRuleId().bzlFileLabel());
        if (declared) break;
      }
      if (!declared || spec.repoRuleId().ruleName().startsWith("_")) {
        throw new IOException("repository declaration does not match an innate extension");
      }
    }
    return new SelectedRepository(name, spec, originalName, owner);
  }

  SkyValue compute(BlazeDirectories directories, SelectedGraph selected, SkyFunction.Environment env)
      throws SkyFunctionException, InterruptedException {
    try {
      if (declarationOwner != null) {
        var semantics = PrecomputedValue.STARLARK_SEMANTICS.get(env);
        if (semantics == null) return null;
        BzlLoadFunction.checkValidLoadLabel(spec.repoRuleId().bzlFileLabel(), semantics);
        var load = RepoDefinitionFunction.class.getDeclaredMethod("loadRepoRule", RepoRuleId.class,
            SkyFunction.Environment.class);
        load.setAccessible(true);
        var rule = (RepoRule) load.invoke(new RepoDefinitionFunction(directories), spec.repoRuleId(), env);
        if (rule == null) return null;
        var repositoryName = selected.graph().getCanonicalRepoNameLookup().inverse().get(declarationOwner);
        var converter = new LabelConverter(
            PackageIdentifier.create(repositoryName, PathFragment.EMPTY_FRAGMENT),
            selected.graph().getFullRepoMapping(declarationOwner));
        var checked = rule.instantiate(spec.attributes().attributes(),
            ImmutableList.of(StarlarkThread.callStackEntry("<toplevel>", Location.BUILTIN)),
            converter, env.getListener(), "to the " + declarationOwner.toDisplayString());
        return new RepoDefinitionValue.Found(new RepoDefinition(rule, checked.attributes(), name.getName(), originalName));
      }
      var create = RepoDefinitionFunction.class.getDeclaredMethod("createRepoDefinitionFromSpec",
          RepoSpec.class, RepositoryName.class, String.class, RepositoryMapping.class,
          SkyFunction.Environment.class);
      create.setAccessible(true);
      return (SkyValue) create.invoke(new RepoDefinitionFunction(directories), spec, name,
          originalName, selected.graph().getFullRepoMapping(ModuleKey.ROOT), env);
    } catch (InvocationTargetException error) {
      var cause = error.getCause();
      if (cause instanceof SkyFunctionException failure) throw failure;
      if (cause instanceof InterruptedException interrupted) throw interrupted;
      if (cause instanceof RuntimeException failure) throw failure;
      if (cause instanceof Error failure) throw failure;
      throw new IllegalStateException("native repository definition failed", cause);
    } catch (ExternalDepsException | LabelSyntaxException failure) {
      throw new SkyFunctionException(failure, SkyFunctionException.Transience.PERSISTENT) {};
    } catch (ReflectiveOperationException error) {
      throw new IllegalStateException("incompatible pinned repository definition API", error);
    }
  }
}
