//! [`RemoteStore`] over S3-compatible, Google Cloud Storage, and Azure Blob
//! Storage buckets, plus local directories, through the `object_store` crate.

use std::collections::BTreeMap;
use std::fmt;
use std::io::Write as _;
use std::path::Path;
use std::sync::Arc;

use async_compression::codecs::zstd::params::DParameter;
use async_compression::tokio::bufread::ZstdDecoder;

use bytes::Bytes;
use futures::TryStreamExt;
use object_store::aws::AmazonS3Builder;
use object_store::azure::MicrosoftAzureBuilder;
use object_store::gcp::GoogleCloudStorageBuilder;
use object_store::local::LocalFileSystem;
use object_store::path::Path as ObjectPath;
use object_store::{
    GetOptions, GetRange, ObjectStore, ObjectStoreExt, ObjectStoreScheme, PutMode, PutOptions,
    PutPayload, WriteMultipart,
};
use reqwest::Url;
use tokio::io::{AsyncReadExt, BufReader};
use tokio_util::io::{ReaderStream, StreamReader};

use super::aws_credentials::{self, AwsChainCredentials};
use super::{RemoteBody, RemoteStore};
use crate::blob::{raw_size_from_header, zstd_blob_header, ZSTD_BLOB_HEADER_LEN};
use crate::{credentials, Error, ErrorKind, Result};

mod client;

/// A credential chain that found nothing, as opposed to one that was refused.
#[derive(Debug, thiserror::Error)]
#[error("no credentials were found")]
pub(super) struct NoCredential;

/// How a cache treats an object store error.
pub(super) fn error_kind(error: &object_store::Error) -> ErrorKind {
    match error {
        object_store::Error::Unauthenticated { source, .. } if source.is::<NoCredential>() => {
            ErrorKind::Unauthenticated
        }
        object_store::Error::Unauthenticated { .. }
        | object_store::Error::PermissionDenied { .. } => ErrorKind::Refused,
        object_store::Error::InvalidPath { .. }
        | object_store::Error::NotSupported { .. }
        | object_store::Error::NotImplemented { .. }
        | object_store::Error::UnknownConfigurationKey { .. } => ErrorKind::Misconfigured,
        object_store::Error::NotFound { .. } => ErrorKind::NotFound,
        _ if client::no_credential(error) => ErrorKind::Unauthenticated,
        _ if client::refused(error) => ErrorKind::Refused,
        _ => ErrorKind::Unavailable,
    }
}

#[cfg(test)]
mod credential_tests;

/// Namespace for the key layout and record format this client writes.
///
/// `v2` stores each blob as a zstd frame behind the wrapped-blob header, which
/// records the decoded length, so a restore moves compressed bytes and a
/// lookup reads the length from the header instead of the object size.
const LAYOUT_VERSION: &str = "v2";
const BLOB_ZSTD_LEVEL: i32 = 3;
/// Decoder window limit, matching the HTTP cache's.
const BLOB_WINDOW_LOG_MAX: u32 = 23;
/// What one zstd encoder at `BLOB_ZSTD_LEVEL` holds, with headroom.
const ENCODER_MEMORY: u64 = 8 * 1024 * 1024;
const MIN_PART_BYTES: u64 = 8 * 1024 * 1024;
/// S3 accepts at most 10,000 parts; leave headroom.
const MAX_PARTS: u64 = 9_000;
const PARTS_IN_FLIGHT: usize = 2;
const READ_CHUNK: usize = 256 * 1024;

/// A bucket, container, or directory addressed by URL.
#[derive(Debug)]
pub struct ObjectStoreRemote {
    pub(super) store: Arc<dyn ObjectStore>,
    prefix: ObjectPath,
    provider: &'static str,
}

impl ObjectStoreRemote {
    /// Open the store `url` names, such as `s3://bucket/prefix`,
    /// `gs://bucket/prefix`, `az://container/prefix`, or
    /// `file:///absolute/directory`.
    ///
    /// Cloud credentials and settings come from the environment variables
    /// each service's SDKs read, such as `AWS_ACCESS_KEY_ID`; `options`
    /// override them with `object_store` configuration keys, such as
    /// `endpoint` or `region`. S3 credentials resolve through the AWS SDK's
    /// default chain, so `options.profile` or `AWS_PROFILE` can name a
    /// profile, including an SSO session, in `~/.aws`. No request is sent
    /// until first use.
    pub fn from_url(url: &str, options: &BTreeMap<String, String>) -> Result<Self> {
        if let Some(key) = options.keys().find(|key| is_credential(key)) {
            return Err(misconfigured(format!(
                "option `{key}` is a credential; set it in the environment instead, such as \
                 AWS_SECRET_ACCESS_KEY or AZURE_STORAGE_ACCOUNT_KEY, so it never lands in a \
                 configuration file"
            )));
        }
        let parsed =
            Url::parse(url).map_err(|_| misconfigured("invalid object store URL".to_string()))?;
        let azure_container = matches!(parsed.scheme(), "az" | "abfs" | "abfss");
        if parsed.password().is_some() || (!parsed.username().is_empty() && !azure_container) {
            return Err(misconfigured(
                "URL credentials are not supported; configure credentials outside the URL"
                    .to_string(),
            ));
        }
        if parsed.query().is_some() || parsed.fragment().is_some() {
            return Err(misconfigured(
                "object store URL must not contain a query or fragment".to_string(),
            ));
        }
        let (scheme, path) = ObjectStoreScheme::parse(&parsed)
            .map_err(|_| misconfigured("invalid or unsupported object store URL".to_string()))?;
        let (provider, store): (&'static str, Arc<dyn ObjectStore>) = match scheme {
            ObjectStoreScheme::AmazonS3 => ("s3", Arc::new(s3_store(url, options)?)),
            ObjectStoreScheme::GoogleCloudStorage => (
                "gcs",
                Arc::new(
                    configure(
                        from_environment(
                            "GOOGLE_",
                            GoogleCloudStorageBuilder::from_env,
                            |b, k, v| Ok(b.with_config(k.parse()?, v)),
                        )
                        .with_url(url)
                        .with_http_connector(client::CredentialConnector)
                        .with_retry(retry_config()),
                        options,
                        |b, k, v| Ok(b.with_config(k.parse()?, v)),
                    )?
                    .build()
                    .map_err(|error| build_error(&error))?,
                ),
            ),
            ObjectStoreScheme::MicrosoftAzure => (
                "azure",
                Arc::new(
                    configure(
                        from_environment("AZURE_", MicrosoftAzureBuilder::from_env, |b, k, v| {
                            Ok(b.with_config(k.parse()?, v))
                        })
                        .with_url(url)
                        .with_http_connector(client::CredentialConnector)
                        .with_retry(retry_config()),
                        options,
                        |b, k, v| Ok(b.with_config(k.parse()?, v)),
                    )?
                    .build()
                    .map_err(|error| build_error(&error))?,
                ),
            ),
            ObjectStoreScheme::Local => {
                if let Some(key) = options.keys().next() {
                    return Err(misconfigured(format!(
                        "`file://` stores take no options, found `{key}`"
                    )));
                }
                ("file", Arc::new(LocalFileSystem::new()))
            }
            _ => {
                return Err(misconfigured(
                    "unsupported object store URL; use s3://, gs://, az://, or \
                     file://, and set `endpoint` in options for S3-compatible services"
                        .to_string(),
                ))
            }
        };
        Ok(Self::new(store, path, provider))
    }

    pub(crate) fn new(
        store: Arc<dyn ObjectStore>,
        prefix: ObjectPath,
        provider: &'static str,
    ) -> Self {
        Self {
            store,
            prefix,
            provider,
        }
    }

    pub(super) fn location(&self, key: &str) -> ObjectPath {
        key.split('/')
            .fold(self.prefix.clone().join(LAYOUT_VERSION), |path, part| {
                path.join(part)
            })
    }

    fn error(&self, operation: &'static str, error: &object_store::Error) -> Error {
        let kind = error_kind(error);
        let message = match kind {
            ErrorKind::Unauthenticated => "no credentials were found; sign in or configure credentials for the object store",
            ErrorKind::Refused => "credentials or permissions refused; check the selected identity and access policy",
            ErrorKind::Misconfigured => "invalid object store configuration; check the provider settings",
            ErrorKind::NotFound => "object not found",
            _ => "object store or credential provider unavailable; check connectivity and renew the credential session if applicable",
        };
        Error::remote(self.provider, operation, kind, message)
    }

    fn part_bytes(size: u64) -> u64 {
        MIN_PART_BYTES.max(size.div_ceil(MAX_PARTS))
    }

    fn corrupt(&self, operation: &'static str) -> Error {
        Error::remote(
            self.provider,
            operation,
            ErrorKind::Corrupt,
            "blob object does not start with its length header",
        )
    }

    async fn encode_blob(&self, bytes: Bytes) -> Result<Bytes> {
        tokio::task::spawn_blocking(move || {
            let mut encoded = zstd_blob_header(bytes.len() as u64);
            zstd::stream::copy_encode(&bytes[..], &mut encoded, BLOB_ZSTD_LEVEL)?;
            Ok::<_, std::io::Error>(Bytes::from(encoded))
        })
        .await
        .ok()
        .and_then(std::result::Result::ok)
        .ok_or_else(|| {
            Error::remote(
                self.provider,
                "put",
                ErrorKind::Io,
                "compressing the blob failed",
            )
        })
    }
}

/// Content keys hold blobs; every other key holds a record stored as is.
fn is_blob(key: &str) -> bool {
    key.starts_with("cas/")
}

/// A failure of the object's byte stream rather than of its content.
#[derive(Debug)]
struct StreamFailed;

impl fmt::Display for StreamFailed {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("object data stream failed; check connectivity and credentials")
    }
}

impl std::error::Error for StreamFailed {}

#[async_trait::async_trait]
impl RemoteStore for ObjectStoreRemote {
    fn provider(&self) -> &'static str {
        self.provider
    }

    async fn head(&self, key: &str) -> Result<Option<u64>> {
        if is_blob(key) {
            let options = GetOptions {
                range: Some(GetRange::Bounded(0..ZSTD_BLOB_HEADER_LEN as u64)),
                ..GetOptions::default()
            };
            return match self.store.get_opts(&self.location(key), options).await {
                Ok(result) => {
                    let header = result
                        .bytes()
                        .await
                        .map_err(|error| self.error("head", &error))?;
                    raw_size_from_header(&header)
                        .map(Some)
                        .ok_or_else(|| self.corrupt("head"))
                }
                Err(object_store::Error::NotFound { .. }) => Ok(None),
                Err(error) => Err(self.error("head", &error)),
            };
        }
        match self.store.head(&self.location(key)).await {
            Ok(meta) => Ok(Some(meta.size)),
            Err(object_store::Error::NotFound { .. }) => Ok(None),
            Err(error) => Err(self.error("head", &error)),
        }
    }

    async fn get_zstd(&self, key: &str) -> Result<Option<(RemoteBody, bool)>> {
        let result = match self.store.get(&self.location(key)).await {
            Ok(result) => result,
            Err(object_store::Error::NotFound { .. }) => return Ok(None),
            Err(error) => return Err(self.error("get", &error)),
        };
        let size = result.meta.size;
        let stream = result
            .into_stream()
            .map_err(|_| std::io::Error::other(StreamFailed));
        let mut reader = StreamReader::new(stream);
        if !is_blob(key) {
            return Ok(Some((
                RemoteBody {
                    size,
                    reader: Box::pin(reader),
                },
                false,
            )));
        }
        let mut header = [0_u8; ZSTD_BLOB_HEADER_LEN];
        if let Err(error) = reader.read_exact(&mut header).await {
            return Err(if error.kind() == std::io::ErrorKind::UnexpectedEof {
                self.corrupt("get")
            } else {
                Error::remote(
                    self.provider,
                    "get",
                    ErrorKind::Unavailable,
                    StreamFailed.to_string(),
                )
            });
        }
        let size = raw_size_from_header(&header).ok_or_else(|| self.corrupt("get"))?;
        Ok(Some((
            RemoteBody {
                size,
                reader: Box::pin(reader),
            },
            true,
        )))
    }

    async fn get(&self, key: &str) -> Result<Option<RemoteBody>> {
        let Some((body, compressed)) = self.get_zstd(key).await? else {
            return Ok(None);
        };
        if !compressed {
            return Ok(Some(body));
        }
        let decoder = ZstdDecoder::with_params(
            BufReader::new(body.reader),
            &[DParameter::window_log_max(BLOB_WINDOW_LOG_MAX)],
        );
        // Ingest reads `InvalidData` as corrupt content and anything else as
        // a transport failure, so only the stream's own failures stay as they are.
        let chunks = ReaderStream::new(decoder).map_err(|error| {
            if matches!(error.get_ref(), Some(source) if source.is::<StreamFailed>()) {
                error
            } else {
                std::io::Error::new(std::io::ErrorKind::InvalidData, error)
            }
        });
        Ok(Some(RemoteBody {
            size: body.size,
            reader: Box::pin(StreamReader::new(chunks)),
        }))
    }

    async fn put_bytes(&self, key: &str, bytes: Bytes) -> Result<()> {
        let bytes = if is_blob(key) {
            self.encode_blob(bytes).await?
        } else {
            bytes
        };
        self.store
            .put(&self.location(key), PutPayload::from(bytes))
            .await
            .map(|_| ())
            .map_err(|error| self.error("put", &error))
    }

    fn supports_conditional_create(&self) -> bool {
        true
    }

    async fn create_bytes(&self, key: &str, bytes: Bytes) -> Result<bool> {
        match self
            .store
            .put_opts(
                &self.location(key),
                PutPayload::from(bytes),
                PutOptions {
                    mode: PutMode::Create,
                    ..Default::default()
                },
            )
            .await
        {
            Ok(_) => Ok(true),
            Err(object_store::Error::AlreadyExists { .. }) => Ok(false),
            Err(error) => Err(self.error("conditional create", &error)),
        }
    }

    async fn put_file(&self, key: &str, path: &Path, size: u64) -> Result<()> {
        let io_error = |source| Error::Io {
            path: path.to_path_buf(),
            source,
        };
        let mut file = tokio::fs::File::open(path).await.map_err(io_error)?;
        let part = Self::part_bytes(size);
        if size <= part {
            let mut bytes = Vec::with_capacity(usize::try_from(size).unwrap_or_default());
            (&mut file)
                .take(size.saturating_add(1))
                .read_to_end(&mut bytes)
                .await
                .map_err(io_error)?;
            if bytes.len() as u64 != size {
                return Err(io_error(std::io::Error::other(
                    "file changed size during upload",
                )));
            }
            return self.put_bytes(key, Bytes::from(bytes)).await;
        }
        let location = self.location(key);
        let upload = self
            .store
            .put_multipart(&location)
            .await
            .map_err(|error| self.error("put", &error))?;
        let mut writer = WriteMultipart::new_with_chunk_size(
            upload,
            usize::try_from(part).unwrap_or(usize::MAX),
        );
        let mut buffer = vec![0; READ_CHUNK];
        let mut sent = 0_u64;
        let mut encoder = if is_blob(key) {
            writer.write(&zstd_blob_header(size));
            Some(zstd::stream::write::Encoder::new(Vec::new(), BLOB_ZSTD_LEVEL).map_err(io_error)?)
        } else {
            None
        };
        let outcome = async {
            loop {
                let count = file.read(&mut buffer).await.map_err(io_error)?;
                if count == 0 {
                    break;
                }
                sent = sent.saturating_add(count as u64);
                if sent > size {
                    return Err(io_error(std::io::Error::other(
                        "file changed size during upload",
                    )));
                }
                writer
                    .wait_for_capacity(PARTS_IN_FLIGHT)
                    .await
                    .map_err(|error| self.error("put", &error))?;
                match encoder.as_mut() {
                    Some(encoder) => {
                        encoder.write_all(&buffer[..count]).map_err(io_error)?;
                        writer.write(encoder.get_ref());
                        encoder.get_mut().clear();
                    }
                    None => writer.write(&buffer[..count]),
                }
            }
            if sent != size {
                return Err(io_error(std::io::Error::other(
                    "file changed size during upload",
                )));
            }
            if let Some(encoder) = encoder.take() {
                writer.write(&encoder.finish().map_err(io_error)?);
            }
            Ok(())
        }
        .await;
        match outcome {
            Ok(()) => writer
                .finish()
                .await
                .map(|_| ())
                .map_err(|error| self.error("put", &error)),
            Err(error) => {
                if let Err(abort) = writer.abort().await {
                    tracing::warn!(provider = self.provider, error = %self.error("abort", &abort), "could not abort multipart upload");
                }
                Err(error)
            }
        }
    }

    fn upload_memory(&self, size: u64) -> u64 {
        let part = Self::part_bytes(size);
        if size <= part {
            // The file and its compressed copy.
            size.saturating_mul(2)
                .saturating_add(ZSTD_BLOB_HEADER_LEN as u64)
                .saturating_add(ENCODER_MEMORY)
        } else {
            // Parts in flight, the part being filled, the read buffer, and
            // the encoder.
            part.saturating_mul(PARTS_IN_FLIGHT as u64 + 1)
                .saturating_add(READ_CHUNK as u64)
                .saturating_add(ENCODER_MEMORY)
        }
    }

    /// Object stores serve many concurrent requests, and most requests a
    /// cached build makes are small record reads and existence checks bound
    /// by round trips. Blob bodies stay bounded by the transfer memory budget.
    fn max_concurrent_transfers(&self) -> usize {
        64
    }
}

fn configure<B>(
    builder: B,
    options: &BTreeMap<String, String>,
    apply: impl Fn(B, &str, &str) -> std::result::Result<B, object_store::Error>,
) -> Result<B> {
    options.iter().try_fold(builder, |builder, (key, value)| {
        let key = key.to_ascii_lowercase();
        apply(builder, &key, value)
            .map_err(|_| misconfigured(format!("unknown object store option `{key}`")))
    })
}

/// A builder with the settings `object_store` reads from environment variables
/// that start with `prefix`. When the cache was opened with any of them, only
/// those count, so one identity never mixes with the process's own.
fn from_environment<B: Clone + Default>(
    prefix: &str,
    from_env: impl FnOnce() -> B,
    apply: impl Fn(B, &str, &str) -> std::result::Result<B, object_store::Error>,
) -> B {
    let supplied = credentials::supplied_with_prefix(prefix);
    if supplied.is_empty() {
        return from_env();
    }
    // Like `object_store`, skip variables that are not settings.
    supplied
        .iter()
        .fold(B::default(), |builder, (name, value)| {
            apply(builder.clone(), &name.to_ascii_lowercase(), value).unwrap_or(builder)
        })
}

/// Options `object_store` reads to find S3 credentials itself. When any is
/// set, it keeps that responsibility instead of the AWS SDK chain.
const S3_CREDENTIAL_SOURCES: [&str; 6] = [
    "skip_signature",
    "web_identity_token_file",
    "role_arn",
    "container_credentials_relative_uri",
    "container_credentials_full_uri",
    "metadata_endpoint",
];

fn s3_store(url: &str, options: &BTreeMap<String, String>) -> Result<object_store::aws::AmazonS3> {
    let mut options: BTreeMap<String, String> = options
        .iter()
        .map(|(key, value)| (key.to_ascii_lowercase(), value.clone()))
        .collect();
    let supplied = credentials::supplied_with_prefix("AWS_");
    let profile = options
        .remove("profile")
        .or_else(|| options.remove("aws_profile"))
        .or_else(|| supplied.get("AWS_PROFILE").cloned())
        .filter(|profile| !profile.trim().is_empty());
    let mut builder = from_environment("AWS_", AmazonS3Builder::from_env, |b, k, v| {
        Ok(b.with_config(k.parse()?, v))
    })
    .with_url(url)
    .with_retry(retry_config());
    let own_source = options.keys().any(|key| {
        let key = key.strip_prefix("aws_").unwrap_or(key);
        S3_CREDENTIAL_SOURCES.contains(&key)
    }) || supplied.contains_key("AWS_ACCESS_KEY_ID");
    if own_source {
        if profile.is_some() {
            return Err(misconfigured(
                "`profile` cannot be combined with options that select another credential \
                 source, such as `skip_signature` or `role_arn`"
                    .to_string(),
            ));
        }
    } else {
        let option_region = [
            "region",
            "aws_region",
            "default_region",
            "aws_default_region",
        ]
        .iter()
        .find_map(|key| options.get(*key).filter(|value| !value.is_empty()))
        .cloned();
        let environment_region = ["AWS_REGION", "AWS_DEFAULT_REGION"]
            .iter()
            .find_map(|name| {
                let value = if supplied.is_empty() {
                    std::env::var(name).ok()
                } else {
                    supplied.get(*name).cloned()
                };
                value.filter(|value| !value.is_empty())
            });
        let profile_region = environment_region
            .is_none()
            .then(|| aws_credentials::profile_region(profile.as_deref()))
            .flatten();
        if option_region.is_none() {
            if let Some(region) = &profile_region {
                builder = builder.with_region(region);
            }
        }
        // The region the SDK's own chain would find without asking EC2
        // instance metadata, then the store's. Left unset, the chain probes
        // instance metadata, which off EC2 costs about a second of timeouts
        // before the first request.
        let chain_region = environment_region.or(profile_region).or(option_region);
        builder =
            builder.with_credentials(Arc::new(AwsChainCredentials::new(profile, chain_region)));
    }
    configure(
        builder,
        &options,
        |b, k, v| Ok(b.with_config(k.parse()?, v)),
    )?
    .build()
    .map_err(|error| build_error(&error))
}

fn is_credential(key: &str) -> bool {
    let key = key.to_ascii_lowercase();
    // Paths and URIs locate credentials without containing them.
    if ["_file", "_path", "_uri"]
        .iter()
        .any(|suffix| key.ends_with(suffix))
    {
        return false;
    }
    [
        "secret",
        "access_key",
        "account_key",
        "master_key",
        "sas",
        "token",
        "service_account_key",
        "password",
    ]
    .iter()
    .any(|marker| key.contains(marker))
}

/// A cache that cannot answer should fall back to local work quickly rather
/// than hold every action through `object_store`'s three-minute default.
fn retry_config() -> object_store::RetryConfig {
    object_store::RetryConfig {
        backoff: object_store::BackoffConfig::default(),
        max_retries: 3,
        retry_timeout: std::time::Duration::from_secs(30),
    }
}

fn build_error(error: &object_store::Error) -> Error {
    misconfigured(error.to_string())
}

fn misconfigured(message: String) -> Error {
    Error::InvalidConfig {
        provider: "object_store",
        message,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_live_under_the_prefix_and_layout_version() {
        let remote = ObjectStoreRemote::new(
            Arc::new(object_store::memory::InMemory::new()),
            ObjectPath::from("team/cache"),
            "memory",
        );
        assert_eq!(
            remote.location("cas/abcd").as_ref(),
            "team/cache/v2/cas/abcd"
        );
    }

    #[test]
    fn urls_select_their_service() {
        for (url, option, provider) in [
            ("s3://bucket/prefix", ("region", "eu-west-1"), "s3"),
            ("s3://bucket/prefix", ("profile", "dev"), "s3"),
            ("gs://bucket/prefix", ("bucket", "bucket"), "gcs"),
            (
                "az://container/prefix",
                ("account_name", "devstore"),
                "azure",
            ),
        ] {
            let options = BTreeMap::from([(option.0.to_string(), option.1.to_string())]);
            let remote = ObjectStoreRemote::from_url(url, &options)
                .unwrap_or_else(|error| panic!("{url}: {error}"));
            assert_eq!(remote.provider(), provider);
            assert_eq!(remote.prefix.as_ref(), "prefix");
        }
    }

    #[test]
    fn unknown_options_and_schemes_are_misconfigured() {
        let bad = BTreeMap::from([("regoin".to_string(), "eu-west-1".to_string())]);
        let error = ObjectStoreRemote::from_url("s3://bucket", &bad).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Misconfigured);
        assert!(error.to_string().contains("regoin"), "{error}");

        for key in [
            "secret_access_key",
            "AWS_SECRET_ACCESS_KEY",
            "account_key",
            "sas_token",
        ] {
            let options = BTreeMap::from([(key.to_string(), "x".to_string())]);
            let error = ObjectStoreRemote::from_url("s3://bucket", &options).unwrap_err();
            assert!(error.to_string().contains("environment"), "{key}: {error}");
        }

        for key in ["web_identity_token_file", "aws_web_identity_token_file"] {
            assert!(!is_credential(key), "{key}");
        }
        let options = BTreeMap::from([
            ("profile".to_string(), "dev".to_string()),
            ("skip_signature".to_string(), "true".to_string()),
        ]);
        let error = ObjectStoreRemote::from_url("s3://bucket", &options).unwrap_err();
        assert!(error.to_string().contains("profile"), "{error}");

        let error = ObjectStoreRemote::from_url("ftp://host/x", &BTreeMap::new()).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Misconfigured);
    }

    #[test]
    fn large_uploads_stay_within_the_part_limit() {
        let size: u64 = 200 * 1024 * 1024 * 1024;
        assert!(size.div_ceil(ObjectStoreRemote::part_bytes(size)) <= MAX_PARTS);
        assert_eq!(ObjectStoreRemote::part_bytes(1), MIN_PART_BYTES);
    }

    #[test]
    fn invalid_urls_do_not_echo_secrets() {
        for url in [
            "s3://user:private-password@invalid host/",
            "s3://user:private-password@bucket/",
            "gs://private-password@bucket/",
            "az://container:private-password@account.blob.core.windows.net/",
            "s3://bucket/?token=private-password",
            "gs://bucket/#private-password",
            "ftp://host/private-password",
            "gs://bucket/private-password/%FF",
        ] {
            let error = ObjectStoreRemote::from_url(url, &BTreeMap::new()).unwrap_err();
            assert_eq!(error.kind(), ErrorKind::Misconfigured);
            assert!(!format!("{error:?} {error}").contains("private-password"));
        }
        let remote = ObjectStoreRemote::from_url(
            "abfss://container@account.dfs.core.windows.net/prefix",
            &BTreeMap::new(),
        )
        .unwrap();
        assert_eq!(remote.provider(), "azure");
        assert_eq!(remote.prefix.as_ref(), "prefix");
    }
}
