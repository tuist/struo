#ifndef STRUO_H
#define STRUO_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

// All functions are thread-safe and reentrant. The first cache call lazily
// initializes a shared runtime; concurrent first calls are safe and require
// no caller-side ordering.
//
// Returned char pointers are owned by Struo and must be released with
// struo_string_free.
//
// Functions whose name ends in _json return {"status":"ok","value":...} or
// {"status":"error","kind":...,"message":...}. React to "kind", such as
// "not_found" or "unavailable"; the message is written for people.
//
// Requests that use a cache take "local_cache_root" to keep local entries in a
// directory, or "workspace_root" to use the cache of a workspace. Beside either,
// or alone, "infrastructure" overrides the providers the workspace and the
// environment choose: {"providers":{"farm":{"kind":"reapi","url":...}},
// "cache":"farm","execution":"farm","credentials":{"FARM_TOKEN":...}}.
// "providers" takes the arguments of infrastructure(...) in struo.star, and
// "credentials" the values of environment variables that providers read, for
// this request only.
//
// struo_digest_bytes accepts a null data pointer only when len is zero. That
// combination is treated as an empty byte buffer.

char *struo_version(void);

void struo_string_free(char *value);

char *struo_digest_bytes(const uint8_t *data, size_t len);

char *struo_action_key_json(const char *request_json);

char *struo_cache_put_blob_json(const char *request_json);

char *struo_cache_put_file_json(const char *request_json);

char *struo_cache_get_blob_json(const char *request_json);

char *struo_cache_get_blob_to_file_json(const char *request_json);

char *struo_cache_has_blob_json(const char *request_json);

char *struo_cache_put_action_result_json(const char *request_json);

char *struo_cache_get_action_result_json(const char *request_json);

char *struo_cache_forget_action_json(const char *request_json);

char *struo_cache_stats_json(const char *request_json);

// Takes {"max_bytes":N}, removes the least recently used local entries until
// the cache fits, and keeps entries used within the last hour.

char *struo_cache_collect_garbage_json(const char *request_json);

// struo_cache_put_tree_json takes {"path":...} and stores a file or
// directory as an action input; struo_cache_get_tree_json takes
// {"digest":...,"path":...} and restores one, such as an action output.

char *struo_cache_put_tree_json(const char *request_json);

char *struo_cache_get_tree_json(const char *request_json);

// Remote execution. struo_compute_submit_json starts an action and returns
// {"status":"ok","value":{"operation":N}}. struo_operation_wait_json takes
// {"operation":N,"timeout_ms":T}, waits up to T milliseconds, and returns a
// value whose "state" is "running", "done" (with action_digest, placement,
// cached, and result), or "cancelled"; a failed action returns an error
// status. Waiting does not block other calls, so poll with a short timeout
// from an event loop. An operation is forgotten once a wait returns its
// outcome or struo_operation_cancel_json stops it; only one wait per
// operation may run at a time.

char *struo_compute_submit_json(const char *request_json);

// Builds. struo_build_submit_json takes {"build":{"root":...,"targets":[...],
// "select":[...],"remote":...,"config":{...},"memory_limit":...}} and starts
// building a graph. Each entry of "targets" has a "kind", a "name", and the
// arguments the kind takes in struo.star; leave "targets" out to build the
// workspace in "root". "select" names what to build, and "remote" is true for
// the provider the infrastructure or the workspace chooses, the name of one,
// or a provider object. The fields that choose a cache go beside "build", to
// use another than the one "root" configures. A wait returns early with "events" when the
// build has something to report. It ends with state "built" and "targets", or
// state "failed" and "failure" (kind, message, code, target, attribute,
// repairs).
// Instead of root, pass "hosted":{"version":1,"files":{"path":"text"}}.
// root can name a directory or its struo.star. For inline source, set
// hosted.starlark instead of files["struo.star"]. Keep loaded modules in files.
// Values may also be {"digest":"BLAKE3 hex"}, {"directory":true}, or
// {"base64":"...","executable":true}. Omit targets when supplying struo.star.
// With no cache fields this uses the default cache. Restore output trees by
// digest after the private build directory is removed. Use trusted files only.

char *struo_build_submit_json(const char *request_json);

char *struo_operation_wait_json(const char *request_json);

char *struo_operation_cancel_json(const char *request_json);

#ifdef __cplusplus
}
#endif

#endif
