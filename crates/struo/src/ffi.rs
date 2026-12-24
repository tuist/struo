//! C foreign-function boundary for the embeddable Struo cache and compute
//! interfaces.
//!
//! The exported functions are safe to call from any host thread. Strings
//! returned from this module are owned by Rust and must be released with
//! `struo_string_free`. Cache request functions share a lazily initialized
//! Tokio runtime. Raw pointer inputs are checked before dereferencing:
//! a null byte pointer is valid only with length zero, which is treated
//! as an empty byte buffer.

use std::ffi::{CStr, CString};
use std::os::raw::{c_char, c_uchar};
use std::sync::{Mutex, OnceLock};

use serde::{Deserialize, Serialize};
use struo_cas::Digest;
use tokio::runtime::Runtime;

use crate::{digest_from_hex, ActionKeyBuilder, Cache};

mod compute;
mod protocol;

use protocol::{
    ActionDigestRequest, ActionKeyInputRequest, ActionKeyRequest, ActionResultPutRequest,
    BlobFileRequest, BlobPutRequest, BlobResponse, CacheRequest, CacheSelection,
    CollectGarbageRequest, CollectGarbageResponse, DigestRequest, FfiResponse, FilePutRequest,
    StatsResponse,
};

static RUNTIME: OnceLock<Runtime> = OnceLock::new();
static RUNTIME_INIT: Mutex<()> = Mutex::new(());
const RESPONSE_SERIALIZATION_ERROR: &str =
    r#"{"status":"error","kind":"internal","message":"response serialization failed"}"#;
/// Enough to load and schedule a graph without taking every core of the host.
const MAX_WORKER_THREADS: usize = 8;
/// As much as an operating system usually gives a program's first thread.
const CALL_STACK_BYTES: usize = 8 << 20;

/// Return the linked Struo version.
#[no_mangle]
pub extern "C" fn struo_version() -> *mut c_char {
    string_to_raw(env!("CARGO_PKG_VERSION"))
}

/// Free strings returned by `struo_*` FFI functions.
#[no_mangle]
pub extern "C" fn struo_string_free(value: *mut c_char) {
    if value.is_null() {
        return;
    }
    unsafe {
        drop(CString::from_raw(value));
    }
}

/// Compute a BLAKE3 digest for a byte buffer.
#[no_mangle]
pub extern "C" fn struo_digest_bytes(data: *const c_uchar, len: usize) -> *mut c_char {
    if len == 0 {
        return response_ok(Digest::of_bytes(&[]).to_hex());
    }
    if data.is_null() {
        return string_to_raw(invalid_argument("data cannot be null when len is non-zero"));
    }
    let bytes = unsafe { std::slice::from_raw_parts(data, len) };
    response_ok(Digest::of_bytes(bytes).to_hex())
}

/// Build a versioned action key from labeled bytes and digests.
#[no_mangle]
pub extern "C" fn struo_action_key_json(request_json: *const c_char) -> *mut c_char {
    run_json_here::<ActionKeyRequest, _>(request_json, |request| {
        let mut builder = ActionKeyBuilder::new(request.namespace);
        for input in request.inputs {
            match input {
                ActionKeyInputRequest::Bytes { label, bytes } => {
                    builder.push_bytes(label, bytes);
                }
                ActionKeyInputRequest::Digest { label, digest } => {
                    builder.push_digest(label, digest_from_hex(&digest)?);
                }
            }
        }
        Ok(builder.finish().to_hex())
    })
}

/// Store a blob in the selected cache.
#[no_mangle]
pub extern "C" fn struo_cache_put_blob_json(request_json: *const c_char) -> *mut c_char {
    run_json::<BlobPutRequest, _>(request_json, |request| {
        let cache = cache_from_selection(request.cache)?;
        block_on(async {
            cache
                .put_blob(&request.bytes)
                .await
                .map(|digest| digest.to_hex())
        })
    })
}

/// Store a file in the selected cache without encoding its bytes in the request.
#[no_mangle]
pub extern "C" fn struo_cache_put_file_json(request_json: *const c_char) -> *mut c_char {
    run_json::<FilePutRequest, _>(request_json, |request| {
        let cache = cache_from_selection(request.cache)?;
        block_on(async {
            cache
                .put_file(request.path)
                .await
                .map(|digest| digest.to_hex())
        })
    })
}

/// Read a blob from the selected cache.
#[no_mangle]
pub extern "C" fn struo_cache_get_blob_json(request_json: *const c_char) -> *mut c_char {
    run_json::<DigestRequest, _>(request_json, |request| {
        let digest = digest_from_hex(&request.digest)?;
        let cache = cache_from_selection(request.cache)?;
        block_on(async {
            cache
                .get_blob(digest)
                .await
                .map(|bytes| BlobResponse { bytes })
        })
    })
}

/// Materialize a blob at a file path without encoding its bytes in the response.
#[no_mangle]
pub extern "C" fn struo_cache_get_blob_to_file_json(request_json: *const c_char) -> *mut c_char {
    run_json::<BlobFileRequest, _>(request_json, |request| {
        let digest = digest_from_hex(&request.digest)?;
        let cache = cache_from_selection(request.cache)?;
        block_on(async { cache.get_blob_to_file(digest, request.path).await })
    })
}

/// Return whether a blob exists in the selected cache.
#[no_mangle]
pub extern "C" fn struo_cache_has_blob_json(request_json: *const c_char) -> *mut c_char {
    run_json::<DigestRequest, _>(request_json, |request| {
        let digest = digest_from_hex(&request.digest)?;
        let cache = cache_from_selection(request.cache)?;
        block_on(async { cache.has_blob(digest).await })
    })
}

/// Store an action result in the selected cache.
#[no_mangle]
pub extern "C" fn struo_cache_put_action_result_json(request_json: *const c_char) -> *mut c_char {
    run_json::<ActionResultPutRequest, _>(request_json, |request| {
        let action = digest_from_hex(&request.action_digest)?;
        let cache = cache_from_selection(request.cache)?;
        block_on(async {
            cache
                .put_action_result(action, &request.result)
                .await
                .map(|()| true)
        })
    })
}

/// Read an action result from the selected cache.
#[no_mangle]
pub extern "C" fn struo_cache_get_action_result_json(request_json: *const c_char) -> *mut c_char {
    run_json::<ActionDigestRequest, _>(request_json, |request| {
        let action = digest_from_hex(&request.action_digest)?;
        let cache = cache_from_selection(request.cache)?;
        block_on(async { cache.get_action_result(action).await })
    })
}

/// Remove an action result from the selected cache.
#[no_mangle]
pub extern "C" fn struo_cache_forget_action_json(request_json: *const c_char) -> *mut c_char {
    run_json::<ActionDigestRequest, _>(request_json, |request| {
        let action = digest_from_hex(&request.action_digest)?;
        let cache = cache_from_selection(request.cache)?;
        block_on(async { cache.forget_action(action).await })
    })
}

/// Return local cache statistics.
#[no_mangle]
pub extern "C" fn struo_cache_stats_json(request_json: *const c_char) -> *mut c_char {
    run_json::<CacheRequest, _>(request_json, |request| {
        let cache = cache_from_selection(request.cache)?;
        block_on(async {
            cache.stats().await.map(|stats| StatsResponse {
                blob_count: stats.blob_count,
                blob_bytes: stats.blob_bytes,
                action_count: stats.action_count,
                action_bytes: stats.action_bytes,
            })
        })
    })
}

/// Remove the least recently used local entries down to a size.
#[no_mangle]
pub extern "C" fn struo_cache_collect_garbage_json(request_json: *const c_char) -> *mut c_char {
    run_json::<CollectGarbageRequest, _>(request_json, |request| {
        let cache = cache_from_selection(request.cache)?;
        block_on(async {
            cache
                .collect_garbage(request.max_bytes)
                .await
                .map(|report| CollectGarbageResponse {
                    bytes_before: report.bytes_before,
                    bytes_after: report.bytes_after,
                    removed: report.removed,
                })
        })
    })
}

/// Store a file or directory as an action input and return its digest.
#[no_mangle]
pub extern "C" fn struo_cache_put_tree_json(request_json: *const c_char) -> *mut c_char {
    run_json::<FilePutRequest, _>(request_json, |request| {
        let cache = cache_from_selection(request.cache)?;
        block_on(async {
            cache
                .put_tree(request.path)
                .await
                .map(|digest| digest.to_hex())
        })
    })
}

/// Restore a stored file or directory, such as an action output, at a path.
#[no_mangle]
pub extern "C" fn struo_cache_get_tree_json(request_json: *const c_char) -> *mut c_char {
    run_json::<BlobFileRequest, _>(request_json, |request| {
        let digest = digest_from_hex(&request.digest)?;
        let cache = cache_from_selection(request.cache)?;
        block_on(async { cache.get_tree(digest, request.path).await.map(|()| true) })
    })
}

/// Start running an action remotely and return its operation number.
#[no_mangle]
pub extern "C" fn struo_compute_submit_json(request_json: *const c_char) -> *mut c_char {
    run_json::<compute::SubmitRequest, _>(request_json, compute::submit)
}

/// Start building a graph and return its operation number.
#[no_mangle]
pub extern "C" fn struo_build_submit_json(request_json: *const c_char) -> *mut c_char {
    run_json::<compute::SubmitBuildRequest, _>(request_json, compute::submit_build)
}

/// Wait up to `timeout_ms` for an operation, returning `running`, its
/// outcome, or its error. Zero checks without waiting. A build also returns
/// as soon as it has events to report.
#[no_mangle]
pub extern "C" fn struo_operation_wait_json(request_json: *const c_char) -> *mut c_char {
    run_json_here::<compute::OperationRequest, _>(request_json, |request| compute::wait(&request))
}

/// Stop an operation. Sandboxes it created are still deleted.
#[no_mangle]
pub extern "C" fn struo_operation_cancel_json(request_json: *const c_char) -> *mut c_char {
    run_json_here::<compute::OperationRequest, _>(request_json, |request| compute::cancel(&request))
}

fn cache_from_selection(selection: CacheSelection) -> crate::Result<Cache> {
    match (selection.local_cache_root, selection.workspace_root) {
        (None, None) => Ok(Cache::new()),
        (Some(root), None) => Ok(Cache::local(root)),
        (None, Some(workspace)) => Cache::from_workspace(workspace),
        (Some(_), Some(_)) => Err(crate::Error::InvalidArgument(
            "local_cache_root and workspace_root cannot be used together".into(),
        )),
    }
}

/// Run an operation on a thread of its own. Loading a workspace needs more
/// stack than some hosts give the thread that calls, such as the 128 KiB of an
/// asynchronous call from Node.js.
fn run_json<Request, Value>(
    request_json: *const c_char,
    operation: impl FnOnce(Request) -> crate::Result<Value> + Send,
) -> *mut c_char
where
    Request: for<'de> Deserialize<'de>,
    Value: Serialize,
{
    let request_json = match str_from_raw(request_json, "request_json") {
        Ok(value) => value,
        Err(message) => return string_to_raw(invalid_argument(message)),
    };
    let response = std::thread::scope(|scope| {
        std::thread::Builder::new()
            .name("struo-call".into())
            .stack_size(CALL_STACK_BYTES)
            .spawn_scoped(scope, || respond(&request_json, operation))
            .map_or_else(
                |error| response_error("exhausted", format!("cannot start a thread: {error}")),
                |call| {
                    call.join()
                        .unwrap_or_else(|_| response_error("internal", "Struo failed internally"))
                },
            )
    });
    string_to_raw(response)
}

/// Run an operation that needs little stack on the calling thread.
fn run_json_here<Request, Value>(
    request_json: *const c_char,
    operation: impl FnOnce(Request) -> crate::Result<Value>,
) -> *mut c_char
where
    Request: for<'de> Deserialize<'de>,
    Value: Serialize,
{
    string_to_raw(match str_from_raw(request_json, "request_json") {
        Ok(request_json) => respond(&request_json, operation),
        Err(message) => invalid_argument(message),
    })
}

fn respond<Request, Value>(
    request_json: &str,
    operation: impl FnOnce(Request) -> crate::Result<Value>,
) -> String
where
    Request: for<'de> Deserialize<'de>,
    Value: Serialize,
{
    let request = match serde_json::from_str::<Request>(request_json) {
        Ok(request) => request,
        Err(error) => return invalid_argument(error.to_string()),
    };
    match operation(request) {
        Ok(value) => response(&FfiResponse::Ok { value }),
        Err(error) => response_error(error.kind_name(), error.to_string()),
    }
}

fn block_on<T>(work: impl std::future::Future<Output = crate::Result<T>>) -> crate::Result<T> {
    runtime()?.block_on(work)
}

fn runtime() -> crate::Result<&'static Runtime> {
    Ok(if let Some(runtime) = RUNTIME.get() {
        runtime
    } else {
        let _guard = RUNTIME_INIT
            .lock()
            .map_err(|source| struo_cas::Error::Remote {
                provider: "local",
                operation: "runtime",
                message: source.to_string(),
            })?;
        if let Some(runtime) = RUNTIME.get() {
            runtime
        } else {
            let runtime = tokio::runtime::Builder::new_multi_thread()
                .worker_threads(
                    std::thread::available_parallelism()
                        .map_or(2, |cores| cores.get().clamp(2, MAX_WORKER_THREADS)),
                )
                .enable_all()
                .build()
                .map_err(|source| struo_cas::Error::Remote {
                    provider: "local",
                    operation: "runtime",
                    message: source.to_string(),
                })?;
            let _ = RUNTIME.set(runtime);
            RUNTIME.get().ok_or_else(|| struo_cas::Error::Remote {
                provider: "local",
                operation: "runtime",
                message: "runtime initialization completed without caching a runtime".to_string(),
            })?
        }
    })
}

fn response_ok<T: Serialize>(value: T) -> *mut c_char {
    string_to_raw(response(&FfiResponse::Ok { value }))
}

fn invalid_argument(message: impl Into<String>) -> String {
    response_error("invalid_argument", message)
}

fn response_error(kind: &'static str, message: impl Into<String>) -> String {
    response(&FfiResponse::<()>::Error {
        kind,
        message: message.into(),
    })
}

fn response<T: Serialize>(value: &FfiResponse<T>) -> String {
    serde_json::to_string(&value).unwrap_or_else(|_| RESPONSE_SERIALIZATION_ERROR.to_string())
}

fn string_to_raw(value: impl Into<String>) -> *mut c_char {
    match CString::new(value.into()) {
        Ok(value) => value.into_raw(),
        Err(_) => fallback_response_serialization_error_raw(),
    }
}

fn fallback_response_serialization_error_raw() -> *mut c_char {
    unsafe { CString::from_vec_unchecked(RESPONSE_SERIALIZATION_ERROR.as_bytes().to_vec()) }
        .into_raw()
}

fn str_from_raw(value: *const c_char, name: &str) -> std::result::Result<String, String> {
    if value.is_null() {
        return Err(format!("{name} cannot be null"));
    }
    unsafe {
        CStr::from_ptr(value)
            .to_str()
            .map_err(|_| format!("{name} must use Unicode Transformation Format, 8-bit"))
            .map(std::borrow::ToOwned::to_owned)
    }
}

#[cfg(test)]
mod tests;
