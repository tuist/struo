def isolated_test_coverage_plan(ctx):
    args = ctx["args"]
    inventory = json_decode(host_file_read(workspace_root() + "/" + args["inventory"]))
    if inventory.get("schema") != "struo.test_inventory.v1" or inventory.get("target") != args["target"]:
        fail("incompatible isolated coverage inventory")
    units = inventory.get("units") or []
    if len(units) != len(_unique(units)):
        fail("duplicate isolated coverage inventory units")
    selected = args.get("filters") or units
    if any([unit not in units for unit in selected]):
        fail("requested coverage unit is not in current inventory")
    observations = []
    for unit in selected:
        directory = args["directory"] + "/observations/" + content_sha256(unit)
        result = directory + "/test_results.json"
        log = directory + "/runner.log"
        native = directory + "/native.json"
        argv = args["argv"] + ["--struo-test-unit", unit, "--struo-results", result, "--struo-native-results", native] + args["runner_args"]
        run_action(
            argv = argv,
            inputs = args["inputs"],
            outputs = [directory, result, log, native],
            clean_paths = [directory],
            create_dirs = [directory, args["directory"] + "/home"],
            env = args["env"],
            stdout = log,
            stderr = log,
            success_exit_codes = args["success_exit_codes"],
            resources = args.get("resources") or {},
            cacheable = False,
            toolchain_identity = args["identity"],
            identifier = args["target"] + ":coverage:" + content_sha256(unit),
            display_name = "Measure test coverage · " + unit,
        )
        observations.append(result)
    measured_inventory = args["directory"] + "/measured_inventory.json"
    measured = {"schema": "struo.test_inventory.v1", "target": args["target"], "units": selected}
    if args.get("functions"):
        measured["functions"] = json_decode(host_file_read(workspace_root() + "/" + args["functions"]))
    write_path(measured_inventory, _json_encode(measured))
    merge_test_coverage(args["target"], measured_inventory, observations, args["output"], partial = bool(args.get("filters")))

# A macOS library injected with DYLD_INSERT_LIBRARIES into the test process.
# It appends the pid of each process that loads it to STRUO_COVERAGE_LOADED
# and records every fork, spawn and exec in STRUO_COVERAGE_CHILD, so
# `single_native_process` can tell a lone test process without strace. Like
# strace it only observes: it drops itself from the variable on load, so the
# test's children run without it.
def _native_coverage_process_hook():
    return '''#include <dlfcn.h>
#include <fcntl.h>
#include <limits.h>
#include <spawn.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

static void record(const char *name) {
    const char *path = getenv(name);
    if (!path) return;
    int fd = open(path, O_WRONLY | O_CREAT | O_APPEND, 0600);
    if (fd < 0) return;
    pid_t pid = getpid();
    (void)write(fd, &pid, sizeof(pid));
    (void)close(fd);
}
static void forget(void) {
    const char *inserted = getenv("DYLD_INSERT_LIBRARIES");
    Dl_info info;
    char self[PATH_MAX], candidate[PATH_MAX], entry[PATH_MAX];
    if (!inserted || !dladdr((const void *)&forget, &info) || !info.dli_fname || !realpath(info.dli_fname, self)) return;
    char *kept = calloc(strlen(inserted) + 1, 1);
    if (!kept) return;
    for (const char *start = inserted; start;) {
        const char *end = strchr(start, ':');
        size_t size = end ? (size_t)(end - start) : strlen(start);
        if (size && size < sizeof(entry)) {
            memcpy(entry, start, size);
            entry[size] = 0;
            if (!realpath(entry, candidate) || strcmp(candidate, self)) {
                if (*kept) strcat(kept, ":");
                strcat(kept, entry);
            }
        }
        start = end ? end + 1 : NULL;
    }
    if (*kept) setenv("DYLD_INSERT_LIBRARIES", kept, 1); else unsetenv("DYLD_INSERT_LIBRARIES");
    free(kept);
}
__attribute__((constructor)) static void loaded(void) {
    record("STRUO_COVERAGE_LOADED");
    forget();
}
static pid_t tracked_fork(void) {
    record("STRUO_COVERAGE_CHILD");
    return fork();
}
static pid_t tracked_vfork(void) {
    record("STRUO_COVERAGE_CHILD");
    __attribute__((musttail)) return vfork();
}
static int tracked_system(const char *command) {
    record("STRUO_COVERAGE_CHILD");
    return system(command);
}
static FILE *tracked_popen(const char *command, const char *mode) {
    record("STRUO_COVERAGE_CHILD");
    return popen(command, mode);
}
static int tracked_spawn(pid_t *pid, const char *file, const posix_spawn_file_actions_t *actions,
                         const posix_spawnattr_t *attributes, char *const argv[], char *const env[]) {
    record("STRUO_COVERAGE_CHILD");
    return posix_spawn(pid, file, actions, attributes, argv, env);
}
static int tracked_spawnp(pid_t *pid, const char *file, const posix_spawn_file_actions_t *actions,
                          const posix_spawnattr_t *attributes, char *const argv[], char *const env[]) {
    record("STRUO_COVERAGE_CHILD");
    return posix_spawnp(pid, file, actions, attributes, argv, env);
}
static int tracked_execve(const char *file, char *const argv[], char *const env[]) {
    record("STRUO_COVERAGE_CHILD");
    return execve(file, argv, env);
}
#define INTERPOSE(replacement, original) \\
    __attribute__((used)) static struct { const void *replace; const void *original; } \\
    interpose_##original __attribute__((section("__DATA,__interpose"))) = { \\
        (const void *)&replacement, (const void *)&original }
INTERPOSE(tracked_fork, fork);
INTERPOSE(tracked_vfork, vfork);
INTERPOSE(tracked_system, system);
INTERPOSE(tracked_popen, popen);
INTERPOSE(tracked_spawn, posix_spawn);
INTERPOSE(tracked_spawnp, posix_spawnp);
INTERPOSE(tracked_execve, execve);
'''

def _native_coverage_process_support():
    return '''import glob
import json
import os
import pathlib
import platform
import re
import shutil
import struct
import subprocess


def single_native_process(directory):
    loaded = pathlib.Path(directory, 'loaded')
    if loaded.exists():
        return loaded.stat().st_size == struct.calcsize('i') and not pathlib.Path(directory, 'children').exists()
    path = pathlib.Path(directory, 'processes')
    if path.stat().st_size > 16 * 1024 * 1024:
        return False
    trace = path.read_text()
    if len(re.findall(r'\\bexecve(?:at)?\\(', trace)) != 1 or '+++ exited with 0 +++' not in trace:
        return False
    for line in trace.splitlines():
        if re.search(r'\\b(?:fork|vfork)\\(', line) or (re.search(r'\\bclone[3]?\\(', line) and 'CLONE_THREAD' not in line):
            return False
    return True
'''
