//! Bazel's HTTP remote cache protocol on the same client as the HTTP cache.
//!
//! Bazel servers such as bazel-remote accept only `cas/<sha256>`, whose body
//! must hash to its name, and `ac/<sha256>`, whose body must be a REAPI
//! `ActionResult`. Each Struo value is therefore stored in CAS under its own
//! SHA-256, and its Struo key maps to it through an `ActionResult` whose single
//! output file names that digest, the same mapping the REAPI client uses.

use std::io::Read as _;

use bazel_remote_apis::build::bazel::remote::execution::v2 as reapi;
use prost::Message as _;
use sha2::{Digest as _, Sha256};

use super::{
    content_length, protocol_error, status_error, upload_memory, Bytes, Error, ErrorKind,
    HttpCacheRemote, Method, Path, ReaderStream, RemoteBody, RemoteStore, Result, StatusCode,
    StreamReader, TryStreamExt as _, ACCEPT_ENCODING, CONTENT_LENGTH, PROVIDER, UPLOAD_CHUNK_BYTES,
};

const MAPPING_PREFIX: &str = "struo.http.v1";
const MAPPING_OUTPUT: &str = "value";
/// A mapping holds one digest; anything larger is not one of Struo's.
const MAPPING_LIMIT: usize = 64 * 1024;

/// An HTTP cache that speaks Bazel's `ac/` and `cas/` layout.
#[derive(Debug, Clone)]
pub struct BazelHttpRemote {
    http: HttpCacheRemote,
}

impl BazelHttpRemote {
    /// Speak Bazel's layout under `http`'s URL and key prefix.
    pub fn new(http: HttpCacheRemote) -> Self {
        Self { http }
    }

    fn request(&self, method: Method, path: &str) -> Result<reqwest::RequestBuilder> {
        Ok(self
            .http
            .authorized(method, self.http.path_url(path)?)?
            .header(ACCEPT_ENCODING, "identity"))
    }

    /// The SHA-256 and size of the value stored under `key`.
    async fn value_digest(&self, key: &str) -> Result<Option<(String, u64)>> {
        let path = format!("ac/{}", mapping_hash(key));
        let response = self
            .http
            .send("get", self.request(Method::GET, &path)?)
            .await?;
        match response.status() {
            StatusCode::NOT_FOUND => return Ok(None),
            status if !status.is_success() => return Err(status_error("get", status)),
            _ => {}
        }
        if content_length(&response, "get")? > MAPPING_LIMIT as u64 {
            return Err(protocol_error("action cache entry is too large"));
        }
        let body = response.bytes().await.map_err(|error| {
            Error::remote(
                PROVIDER,
                "get",
                ErrorKind::Unavailable,
                error.without_url().to_string(),
            )
        })?;
        let result = reapi::ActionResult::decode(body)
            .map_err(|_| protocol_error("action cache entry is not an ActionResult"))?;
        let digest = result
            .output_files
            .iter()
            .find(|file| file.path == MAPPING_OUTPUT)
            .and_then(|file| file.digest.as_ref())
            .ok_or_else(|| protocol_error("action cache entry names no value"))?;
        let size = u64::try_from(digest.size_bytes)
            .map_err(|_| protocol_error("action cache entry has a negative size"))?;
        if digest.hash.len() != 64 || !digest.hash.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(protocol_error("action cache entry has an invalid digest"));
        }
        Ok(Some((digest.hash.to_ascii_lowercase(), size)))
    }

    /// Point `key` at the value just stored under `hash`.
    async fn publish_mapping(&self, key: &str, hash: String, size: u64) -> Result<()> {
        let result = reapi::ActionResult {
            output_files: vec![reapi::OutputFile {
                path: MAPPING_OUTPUT.into(),
                digest: Some(reapi::Digest {
                    hash,
                    size_bytes: i64::try_from(size)
                        .map_err(|_| protocol_error("value exceeds the REAPI size limit"))?,
                }),
                ..Default::default()
            }],
            ..Default::default()
        };
        let bytes = Bytes::from(result.encode_to_vec());
        let request = self
            .request(Method::PUT, &format!("ac/{}", mapping_hash(key)))?
            .header(CONTENT_LENGTH, bytes.len())
            .body(bytes);
        HttpCacheRemote::finish_put(&self.http.send("put", request).await?)
    }
}

#[async_trait::async_trait]
impl RemoteStore for BazelHttpRemote {
    fn provider(&self) -> &'static str {
        PROVIDER
    }

    async fn head(&self, key: &str) -> Result<Option<u64>> {
        let Some((hash, size)) = self.value_digest(key).await? else {
            return Ok(None);
        };
        let response = self
            .http
            .send("head", self.request(Method::HEAD, &format!("cas/{hash}"))?)
            .await?;
        match response.status() {
            StatusCode::NOT_FOUND => Ok(None),
            status if status.is_success() => Ok(Some(size)),
            status => Err(status_error("head", status)),
        }
    }

    async fn get(&self, key: &str) -> Result<Option<RemoteBody>> {
        let Some((hash, size)) = self.value_digest(key).await? else {
            return Ok(None);
        };
        let response = self
            .http
            .send("get", self.request(Method::GET, &format!("cas/{hash}"))?)
            .await?;
        match response.status() {
            StatusCode::NOT_FOUND => return Ok(None),
            status if !status.is_success() => return Err(status_error("get", status)),
            _ => {}
        }
        if content_length(&response, "get")? != size {
            return Err(protocol_error(
                "content length differs from the action cache entry",
            ));
        }
        let stream = response
            .bytes_stream()
            .map_err(|error| std::io::Error::other(error.without_url()));
        Ok(Some(RemoteBody {
            size,
            reader: Box::pin(StreamReader::new(stream)),
        }))
    }

    async fn put_bytes(&self, key: &str, bytes: Bytes) -> Result<()> {
        let hash = hex(&Sha256::digest(&bytes));
        let size = bytes.len() as u64;
        let request = self
            .request(Method::PUT, &format!("cas/{hash}"))?
            .header(CONTENT_LENGTH, size)
            .body(bytes);
        HttpCacheRemote::finish_put(&self.http.send("put", request).await?)?;
        self.publish_mapping(key, hash, size).await
    }

    async fn put_file(&self, key: &str, path: &Path, size: u64) -> Result<()> {
        let hashed = path.to_path_buf();
        let hash = tokio::task::spawn_blocking(move || file_sha256(&hashed, size))
            .await
            .map_err(|source| {
                Error::remote(PROVIDER, "put", ErrorKind::Other, source.to_string())
            })??;
        let file = tokio::fs::File::open(path)
            .await
            .map_err(|source| Error::Io {
                path: path.to_path_buf(),
                source,
            })?;
        let body = reqwest::Body::wrap_stream(ReaderStream::with_capacity(
            tokio::io::AsyncReadExt::take(file, size),
            UPLOAD_CHUNK_BYTES,
        ));
        let request = self
            .request(Method::PUT, &format!("cas/{hash}"))?
            .header(CONTENT_LENGTH, size)
            .body(body);
        HttpCacheRemote::finish_put(&self.http.send("put", request).await?)?;
        self.publish_mapping(key, hash, size).await
    }

    fn upload_memory(&self, size: u64) -> u64 {
        upload_memory(size)
    }
}

fn mapping_hash(key: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(MAPPING_PREFIX.as_bytes());
    hasher.update([0]);
    hasher.update(key.as_bytes());
    hex(&hasher.finalize())
}

fn file_sha256(path: &Path, size: u64) -> Result<String> {
    let io = |source| Error::Io {
        path: path.to_path_buf(),
        source,
    };
    let mut file = std::fs::File::open(path).map_err(io)?.take(size);
    let mut hasher = Sha256::new();
    let mut buffer = vec![0; UPLOAD_CHUNK_BYTES];
    loop {
        let read = file.read(&mut buffer).map_err(io)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(hex(&hasher.finalize()))
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    bytes.iter().fold(String::new(), |mut out, byte| {
        let _ = write!(out, "{byte:02x}");
        out
    })
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};

    use axum::body::Body;
    use axum::extract::{Request, State};
    use axum::response::Response;
    use tempfile::TempDir;

    use super::*;
    use crate::remote::RemoteAccess;
    use crate::{ActionResult, CacheProvider, Digest, HttpCacheAuth};

    type Objects = Arc<Mutex<HashMap<String, Vec<u8>>>>;

    /// Accepts writes only in Bazel's layout, as bazel-remote does: a CAS body
    /// must hash to its name and an action cache body must be an `ActionResult`.
    async fn handle(State(objects): State<Objects>, request: Request) -> Response {
        let path = request.uri().path().to_string();
        let method = request.method().clone();
        let code = |code: u16| {
            Response::builder()
                .status(code)
                .body(Body::empty())
                .unwrap()
        };
        if method == axum::http::Method::PUT {
            let body = axum::body::to_bytes(request.into_body(), usize::MAX)
                .await
                .unwrap();
            let valid = match path.rsplit_once('/') {
                Some((dir, name)) if dir.ends_with("/cas") => hex(&Sha256::digest(&body)) == name,
                Some((dir, _)) if dir.ends_with("/ac") => {
                    reapi::ActionResult::decode(body.clone()).is_ok()
                }
                _ => false,
            };
            if !valid {
                return code(400);
            }
            objects.lock().unwrap().insert(path, body.to_vec());
            return code(200);
        }
        match objects.lock().unwrap().get(&path).cloned() {
            None => code(404),
            Some(bytes) => Response::builder()
                .header("content-length", bytes.len())
                .body(if method == axum::http::Method::HEAD {
                    Body::empty()
                } else {
                    Body::from(bytes)
                })
                .unwrap(),
        }
    }

    #[tokio::test]
    async fn a_second_client_reuses_results_through_bazel_layout() {
        let objects = Arc::new(Mutex::new(HashMap::new()));
        let app = axum::Router::new()
            .fallback(handle)
            .with_state(Arc::clone(&objects));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let store = || -> Arc<dyn RemoteStore> {
            Arc::new(BazelHttpRemote::new(
                HttpCacheRemote::new(
                    &format!("http://{address}/cache"),
                    Some("team/"),
                    HttpCacheAuth::None,
                )
                .unwrap(),
            ))
        };

        let (first_root, second_root) = (TempDir::new().unwrap(), TempDir::new().unwrap());
        let first = CacheProvider::remote(first_root.path(), store(), RemoteAccess::ReadWrite);
        // Larger than one upload chunk, so the streamed file body runs.
        let large: Vec<u8> = (0..3 * 1024 * 1024 + 5)
            .map(|i: u32| u8::try_from(i % 249).unwrap())
            .collect();
        let output = first.put_stream(&large[..]).await.unwrap();
        let action = Digest::of_bytes(b"action");
        let result = ActionResult {
            exit_code: 0,
            stdout: None,
            stderr: None,
            outputs: [("out".to_string(), output)].into_iter().collect(),
        };
        first.put_action_result(&action, &result).await.unwrap();

        let paths: Vec<String> = objects.lock().unwrap().keys().cloned().collect();
        assert!(
            paths
                .iter()
                .all(|path| path.starts_with("/cache/team/ac/")
                    || path.starts_with("/cache/team/cas/")),
            "{paths:?}"
        );

        let second = CacheProvider::remote(second_root.path(), store(), RemoteAccess::ReadWrite);
        let hit = second.lookup_action_result(&action).await.unwrap().unwrap();
        assert!(hit.blobs_available);
        assert_eq!(hit.result, result);
        let restored = second_root.path().join("restored");
        second.copy_blob_to_file(&output, &restored).await.unwrap();
        assert_eq!(std::fs::read(restored).unwrap(), large);
    }

    #[tokio::test]
    async fn reapi_http_urls_use_bazel_layout_with_configured_headers() {
        let objects: Objects = Arc::new(Mutex::new(HashMap::new()));
        let app = axum::Router::new()
            .fallback(|state: State<Objects>, request: Request| async move {
                if request
                    .headers()
                    .get("x-api-key")
                    .is_none_or(|key| key != "k3y")
                {
                    return Response::builder().status(401).body(Body::empty()).unwrap();
                }
                handle(state, request).await
            })
            .with_state(Arc::clone(&objects));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let config = |instance_name: &str| crate::ReapiConfig {
            url: format!("http://{address}/cache"),
            instance_name: instance_name.into(),
            headers: vec![("x-api-key".into(), "k3y".into())],
            bearer: None,
            execution_root: None,
            max_concurrency: 1,
            provider_name: "bazel".into(),
            read_only: false,
        };
        let error =
            CacheProvider::reapi(TempDir::new().unwrap().path(), config("main")).unwrap_err();
        assert!(error.to_string().contains("instance_name"), "{error}");

        let (first_root, second_root) = (TempDir::new().unwrap(), TempDir::new().unwrap());
        let first = CacheProvider::reapi(first_root.path(), config("")).unwrap();
        let output = first.put_blob(b"bazel http output").await.unwrap();
        let action = Digest::of_bytes(b"bazel http action");
        let result = ActionResult {
            exit_code: 0,
            stdout: None,
            stderr: None,
            outputs: [("out".to_string(), output)].into_iter().collect(),
        };
        first.put_action_result(&action, &result).await.unwrap();
        let paths: Vec<String> = objects.lock().unwrap().keys().cloned().collect();
        assert!(!paths.is_empty());
        assert!(
            paths
                .iter()
                .all(|path| path.starts_with("/cache/ac/") || path.starts_with("/cache/cas/")),
            "{paths:?}"
        );

        let second = CacheProvider::reapi(second_root.path(), config("")).unwrap();
        let hit = second.lookup_action_result(&action).await.unwrap().unwrap();
        assert_eq!(hit.result, result);
    }
}
