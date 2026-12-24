use std::collections::BTreeMap;

use struo_cas::{ActionResult, CacheProvider, Digest};

use crate::{Action, Error, Result};

const OUTPUT: &str = "response";

pub(crate) fn key(action: &Action) -> Result<Digest> {
    let Action::FetchResponse {
        url,
        git_revision,
        git_object_prefix,
        trust_identity,
        refresh_identity,
        max_bytes,
        allow_not_found,
        capture_errors,
        follow_redirects,
        integrity,
        record_sha256,
        request_headers,
        response_headers,
        ..
    } = action
    else {
        return Err(invalid());
    };
    let mut digest = crate::InputDigestBuilder::new(b"struo.retained-observation.v2");
    digest.push_bytes(
        &serde_json::to_vec(&(
            url,
            trust_identity,
            refresh_identity,
            max_bytes,
            allow_not_found,
            integrity,
        ))
        .expect("observation identity is serializable"),
    );
    if !request_headers.is_empty() || !response_headers.is_empty() {
        digest.push_bytes(b"http-headers-v1");
        digest.push_bytes(
            &serde_json::to_vec(&(request_headers, response_headers))
                .expect("header identity is serializable"),
        );
    }
    if let Some(revision) = git_revision {
        digest.push_bytes(b"git-revision-v1");
        digest.push_bytes(revision.as_bytes());
    }
    if *git_object_prefix {
        digest.push_bytes(b"git-object-prefix-v1");
    }
    if *capture_errors || *follow_redirects {
        digest.push_bytes(b"http-response-policy-v1");
        digest.push_bytes(&[u8::from(*capture_errors), u8::from(*follow_redirects)]);
    }
    if *record_sha256 {
        digest.push_bytes(b"record-sha256-v1");
    }
    Ok(digest.finish())
}

fn invalid() -> Error {
    Error::FetchResponse {
        reason: "invalid retained observation record".into(),
    }
}

/// A retained answer whose content the cache no longer holds.
pub(crate) fn missing_content(action: &Action) -> Error {
    if matches!(
        action,
        Action::FetchResponse {
            cache_only: true,
            ..
        }
    ) {
        return Error::FetchResponseCacheOnlyMiss {
            action: action.digest(),
        };
    }
    Error::FetchResponse {
        reason: "retained observation is missing output content; recover the original cache blobs or change refresh_identity to acquire a new observation".into(),
    }
}

fn remap(result: &ActionResult, from: &str, to: &str) -> Result<ActionResult> {
    if result.exit_code != 0
        || result.stdout.is_some()
        || result.stderr.is_some()
        || result.outputs.len() != 1
    {
        return Err(invalid());
    }
    let digest = *result.outputs.get(from).ok_or_else(invalid)?;
    Ok(ActionResult {
        outputs: BTreeMap::from([(to.into(), digest)]),
        ..result.clone()
    })
}

fn destination(action: &Action) -> Result<&str> {
    match action {
        Action::FetchResponse { destination, .. } => Ok(destination.as_str()),
        _ => Err(invalid()),
    }
}

/// Look up logical response authority and bind its sole tree to this output path.
pub async fn lookup_retained_observation(
    action: &Action,
    cache: &CacheProvider,
) -> Result<Option<ActionResult>> {
    cache
        .retained_action_result(&key(action)?)
        .await
        .map_err(|error| {
            if error.is_not_found() {
                missing_content(action)
            } else {
                error.into()
            }
        })?
        .map(|result| remap(&result, OUTPUT, destination(action)?))
        .transpose()
}

/// Establish one logical response independently of its caller's output path.
pub async fn establish_retained_observation(
    action: &Action,
    cache: &CacheProvider,
    result: &ActionResult,
) -> Result<ActionResult> {
    let retained = remap(result, destination(action)?, OUTPUT)?;
    let winner = cache
        .establish_action_result(&key(action)?, &retained)
        .await?;
    remap(&winner, OUTPUT, destination(action)?)
}
