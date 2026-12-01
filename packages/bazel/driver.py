import argparse
import json
import os
from pathlib import Path
import shutil
import signal
import subprocess
import sys
import tempfile
import threading
import zipfile

MAX_PUBLICATION_BYTES = 256 * 1024 * 1024
MAX_PATH_BYTES = 16 * 1024 * 1024
MAX_ENTRIES = 100_000
ALLOWED_FLAGS = {
    "--output", "--keep_going", "--nokeep_going", "--host_platform", "--platforms",
    "--incompatible_autoload_externally", "--include_artifacts", "--include_commandline",
    "--include_param_files", "--include_file_write_contents", "--include_aspects",
    "--noinclude_aspects", "--output_groups", "--universe_scope", "--starlark:expr",
    "--cpu", "--compilation_mode", "--repo_env", "--action_env",
}


def read_json(path):
    with Path(path).open("rb") as stream:
        data = stream.read(8 * 1024 * 1024 + 1)
    if len(data) > 8 * 1024 * 1024:
        raise ValueError("Bazel bridge JSON exceeds 8 MiB")
    return json.loads(data)


def native_command(request, output_base, scratch):
    install = Path(request["install_base"]).resolve(strict=True)
    workspace = Path(request["workspace"]).resolve(strict=True)
    selected = Path(request["selected_graph"]).resolve(strict=True)
    operation = request["operation"]
    if operation == "repository":
        graph = read_json(selected)
        expression = "--repo=@@" + graph["repository_evaluation"]["canonical_name"]
        verb = "fetch"
    elif operation in ("query", "aquery", "cquery"):
        expression = request["expression"]
        verb = operation
    elif operation == "extension":
        expression = request["expression"]
        verb = "selected-extension"
    else:
        raise ValueError("unsupported Bazel bridge operation")
    flags = request.get("flags", [])
    for flag in flags:
        if not isinstance(flag, str) or flag.split("=", 1)[0] not in ALLOWED_FLAGS:
            raise ValueError("unsupported Bazel bridge flag: " + str(flag))
    client_env = request.get("client_env", {})
    if not isinstance(client_env, dict) or any(
            not isinstance(name, str) or not name or "=" in name or "\0" in name
            or not isinstance(value, str) or "\0" in value
            for name, value in client_env.items()):
        raise ValueError("invalid declared Bazel client environment")
    flags = ["--client_env=" + name + "=" + value
             for name, value in sorted(client_env.items())] + flags
    if request.get("repository_cache"):
        relative = Path(request["repository_cache"])
        if relative.is_absolute() or ".." in relative.parts:
            raise ValueError("Bazel repository cache must be staged inside the workspace")
        cache = (workspace / relative).resolve(strict=True)
        if not cache.is_relative_to(workspace) or not cache.is_dir():
            raise ValueError("Bazel repository cache escapes the staged workspace")
        flags = [*flags, "--repository_cache=" + str(cache)]
    key = (install / "install_base_key").read_text().strip()
    command = [str(install / "embedded_tools/jdk/bin/java"), "-Xmx384m"]
    if operation in ("query", "aquery", "cquery"):
        # Each analysis JVM exits after one query; avoid spending its short lifetime on C2 compilation.
        command.append("-XX:TieredStopAtLevel=1")
    command += [f"--add-opens=java.base/{name}=ALL-UNNAMED"
                for name in ("java.lang", "java.lang.invoke")]
    command += [f"--add-exports=java.base/{name}=ALL-UNNAMED"
                for name in ("jdk.internal.misc", "jdk.internal.vm", "sun.nio.ch")]
    # Bazel's network profiler can crash when the sandbox denies socket creation.
    command += ["-cp", str(Path(request["bridge"]).resolve(strict=True)) + os.pathsep + str(install / "A-server.jar"),
                "dev.struo.bazel.SelectedMain", "--batch", f"--install_base={install}",
                f"--install_md5={key}", f"--output_base={output_base}",
                f"--output_user_root={scratch / 'user'}", f"--failure_detail_out={scratch / 'failure.rawproto'}",
                f"--workspace_directory={workspace}", f"--struo_selected_graph={selected}",
                verb, expression, "--repo_contents_cache=", "--noshow_progress",
                "--noexperimental_collect_system_network_usage",
                "--loading_phase_threads=2", *flags]
    return command, workspace


def capture(command, workspace, destination, env):
    process = None
    readers = []
    failures = []

    def stop():
        if process is None:
            return
        try:
            os.killpg(process.pid, signal.SIGKILL)
        except ProcessLookupError:
            pass

    def drain(stream, path):
        try:
            count = 0
            with stream, path.open("wb") as output:
                while data := stream.read(64 * 1024):
                    count += len(data)
                    if count > 8 * 1024 * 1024:
                        raise ValueError("Bazel bridge output exceeds 8 MiB")
                    output.write(data)
        except Exception as error:
            failures.append(error)
            stop()

    try:
        handlers = {}
        pending = []
        try:
            # Defer Python interrupts until Popen transfers ownership, without masking child signals.
            for signum in (signal.SIGTERM, signal.SIGINT, signal.SIGALRM):
                handler = signal.getsignal(signum)
                if callable(handler):
                    handlers[signum] = handler
                    signal.signal(signum, lambda number, frame: pending.append((number, frame)))
            process = subprocess.Popen(command, cwd=workspace, env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                                       start_new_session=True)
        finally:
            for signum, handler in handlers.items():
                signal.signal(signum, handler)
            for signum, frame in pending:
                handlers[signum](signum, frame)
        readers = [threading.Thread(target=drain, args=(stream, destination / name), daemon=True)
                   for stream, name in ((process.stdout, "stdout.txt"), (process.stderr, "stderr.txt"))]
        for reader in readers:
            reader.start()
        code = process.wait(timeout=120)
    finally:
        stop()
        if process is not None:
            process.wait()
        for reader in readers:
            if reader.ident is not None:
                reader.join(timeout=2)
        if process is not None and not any(reader.is_alive() for reader in readers):
            process.stdout.close()
            process.stderr.close()
    if any(reader.is_alive() for reader in readers):
        stop()
        for reader in readers:
            reader.join(timeout=2)
        raise ValueError("Bazel bridge descendants retained output pipes")
    if failures:
        raise failures[0]
    return code


def bounded_entries(root, extra=0):
    entries = []
    path_bytes = 0
    pending = [root]
    while pending:
        with os.scandir(pending.pop()) as stream:
            for entry in stream:
                current = Path(entry.path)
                if len(entries) >= MAX_ENTRIES + extra:
                    raise ValueError("Bazel repository exceeds entry limit")
                path_bytes += len(os.fsencode(current.relative_to(root)))
                if path_bytes > MAX_PATH_BYTES:
                    raise ValueError("Bazel repository path metadata exceeds 16 MiB")
                entries.append(current)
                if entry.is_dir(follow_symlinks=False):
                    pending.append(current)
    return sorted(entries)


def publish_repository(source, destination):
    copied = 0
    entries = bounded_entries(source)
    destination.mkdir()
    for current in entries:
        output = destination / current.relative_to(source)
        if current.is_symlink():
            actual = current.resolve(strict=False)
            if not actual.is_relative_to(source):
                raise ValueError("Bazel repository symlink escapes declared source trees")
            target = os.readlink(current)
            output.symlink_to(os.path.relpath(actual, current.parent) if os.path.isabs(target) else target)
        elif current.is_dir():
            output.mkdir()
        elif current.is_file():
            if current.stat().st_size > MAX_PUBLICATION_BYTES - copied:
                raise ValueError("Bazel repository exceeds publication byte limit")
            with current.open("rb") as input_file, output.open("wb") as output_file:
                while data := input_file.read(64 * 1024):
                    copied += len(data)
                    if copied > MAX_PUBLICATION_BYTES:
                        raise ValueError("Bazel repository exceeds publication byte limit")
                    output_file.write(data)
            output.chmod(0o755 if current.stat().st_mode & 0o111 else 0o644)
        else:
            raise ValueError("Bazel repository contains a special file")


def run(request, destination):
    destination = Path(destination).resolve()
    destination.mkdir()
    with tempfile.TemporaryDirectory(prefix="struo-bazel-") as temporary:
        scratch = Path(temporary).resolve()
        output_base = scratch / "native"
        graph = read_json(request["selected_graph"])
        selected = scratch / "selected.json"
        selected.write_text(json.dumps(graph, sort_keys=True))
        request = dict(request, selected_graph=str(selected))
        name = graph.get("repository_evaluation", {}).get("canonical_name")
        if request["operation"] == "repository" and (
                not isinstance(name, str) or not name or name in (".", "..") or "/" in name or "\\" in name):
            raise ValueError("invalid Bazel repository canonical name")
        command, workspace = native_command(request, output_base, scratch)
        # Java uses the native locale to encode filesystem paths and argv.
        java_env = {"LANG": "en_US.UTF-8" if sys.platform == "darwin" else "C.UTF-8"}
        if sys.platform == "darwin":
            # HotSpot requires HOME when sandboxing blocks the account lookup.
            java_env["HOME"] = str(scratch)
        java_env.update(request.get("client_env", {}))
        code = capture(command, workspace, destination, java_env)
        try:
            outcome = read_json(output_base / "struo-outcome.json")
        except FileNotFoundError as error:
            with (destination / "stderr.txt").open("rb") as stream:
                stream.seek(max(0, os.fstat(stream.fileno()).st_size - 16384))
                diagnostic = stream.read().decode("utf-8", errors="replace")
            raise RuntimeError(f"Bazel native process exited {code} without a completion record:\n{diagnostic}") from error
        if (outcome.get("format") != 1 or type(outcome.get("exit_code")) is not int
                or outcome["exit_code"] != code
                or outcome.get("status") != ("complete" if code == 0 else "error")):
            raise ValueError("Bazel completion does not match the completed native process")
        if outcome.get("configured_outputs_version") == 1:
            outcome["configured_outputs"] = True
        if code == 0 and request["operation"] == "aquery":
            # Native SourceSymlinkManifest spells filesystem bytes as Latin-1.
            outcome["analysis_paths"] = {
                name: os.fsencode(path).decode("latin-1") for name, path in {
                    "execution_root": output_base / "execroot" / "_main",
                    "output_base": output_base,
                    "workspace": workspace,
                }.items()
            }
            outputs = output_base / "struo-configured-outputs.json"
            if outcome.get("projection_error"):
                raise ValueError("Bazel configured output projection failed: " + outcome["projection_error"])
            if outputs.is_file():
                read_json(outputs)
                shutil.copyfile(outputs, destination / "configured-outputs.json")
        if code == 0 and request["operation"] == "repository":
            source = (output_base / "external" / name).resolve(strict=True)
            if not source.is_relative_to(output_base / "external") and not source.is_relative_to(workspace):
                raise ValueError("Bazel repository root escapes declared source trees")
            publish_repository(source, destination / "repository")
            outcome["repository"] = name
            extensions = [entry for entry in graph["extensions"]
                          if not entry.get("calls") and name in
                          [entry["unique_name"] + "+" + internal for internal in entry["repositories"]]]
            if len(extensions) > 1:
                raise ValueError("Bazel repository has ambiguous extension ownership")
            (destination / "extension.json").write_text(json.dumps(extensions[0] if extensions else None))
        (destination / "outcome.json").write_text(json.dumps(outcome, sort_keys=True))


class ArchiveStream:
    def __init__(self, stream):
        self.stream = stream
        self.written = 0

    def write(self, data):
        if self.written + len(data) > 384 * 1024 * 1024:
            raise ValueError("Bazel result archive exceeds 384 MiB")
        written = self.stream.write(data)
        self.written += written
        return written

    def flush(self):
        self.stream.flush()


def emit_archive(root, stream):
    with zipfile.ZipFile(ArchiveStream(stream), "w", compression=zipfile.ZIP_STORED) as archive:
        for path in bounded_entries(root, extra=4):
            name = path.relative_to(root).as_posix()
            link = path.is_symlink()
            directory = not link and path.is_dir()
            info = zipfile.ZipInfo(name + "/" if directory else name)
            info.create_system = 3
            info.external_attr = ((0o120777 if link else 0o40755 if directory else 0o100000 | (path.stat().st_mode & 0o777)) << 16)
            if link:
                archive.writestr(info, os.fsencode(os.readlink(path)))
            elif directory:
                archive.writestr(info, b"")
            else:
                with path.open("rb") as source, archive.open(info, "w", force_zip64=True) as output:
                    shutil.copyfileobj(source, output, length=64 * 1024)


class Cancelled(BaseException):
    def __init__(self, signum):
        self.signum = signum


def main():
    parser = argparse.ArgumentParser(description="Run one isolated selected-graph Bazel operation")
    parser.add_argument("request", type=Path)
    parser.add_argument("destination", choices=["-"], nargs="?", default="-")
    args = parser.parse_args()
    def cancel(signum, frame):
        signal.signal(signum, signal.SIG_IGN)
        raise Cancelled(signum)

    def expired(signum, frame):
        raise TimeoutError("Bazel bridge exceeded its end-to-end deadline")

    signal.signal(signal.SIGTERM, cancel)
    signal.signal(signal.SIGINT, cancel)
    signal.signal(signal.SIGALRM, expired)
    signal.setitimer(signal.ITIMER_REAL, 120)
    try:
        with tempfile.TemporaryDirectory(prefix="struo-bazel-result-") as temporary:
            root = Path(temporary) / "result"
            run(read_json(args.request), root)
            emit_archive(root, sys.stdout.buffer)
            sys.stderr.write((root / "outcome.json").read_text())
    except Cancelled as cancellation:
        signal.signal(cancellation.signum, signal.SIG_DFL)
        os.kill(os.getpid(), cancellation.signum)
    finally:
        signal.setitimer(signal.ITIMER_REAL, 0)


if __name__ == "__main__":
    main()
