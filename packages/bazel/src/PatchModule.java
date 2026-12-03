package dev.struo.bazel;

import com.google.devtools.build.lib.bazel.repository.decompressor.PatchUtil;
import com.google.devtools.build.lib.vfs.DigestHashFunction;
import com.google.devtools.build.lib.vfs.FileSystemUtils;
import com.google.devtools.build.lib.vfs.inmemoryfs.InMemoryFileSystem;
import java.nio.file.Files;
import java.nio.file.Path;

/** Applies only the MODULE.bazel hunks, as Bazel does before registry module selection. */
public final class PatchModule {
  public static void main(String[] args) throws Exception {
    var fs = new InMemoryFileSystem(DigestHashFunction.SHA256);
    var root = fs.getPath("/module");
    root.createDirectoryAndParents();
    var module = root.getChild("MODULE.bazel");
    FileSystemUtils.writeContent(module, Files.readAllBytes(Path.of(args[0])));
    int strip = Integer.parseInt(args[1]);
    var patch = fs.getPath("/patch");
    for (int i = 2; i < args.length; i++) {
      FileSystemUtils.writeContent(patch, Files.readAllBytes(Path.of(args[i])));
      PatchUtil.applyToSingleFile(patch, strip, root, module);
    }
    System.out.write(FileSystemUtils.readContent(module));
  }
}
