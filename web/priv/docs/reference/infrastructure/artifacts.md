# Artifact Service Contract

The requests a service must answer to receive artifacts from Struo, and the format
of the packages it receives.

Several names in this protocol start with `once`, which is what Struo used to be
called. Others start with `struo`. Use each one exactly as written here, because
Struo rejects a response with another name.

This page is for people who operate a publication service. To package and publish
your own builds, see [Artifacts](/guide/infrastructure/artifacts). Adding a
service also needs an adapter in Struo; see
[integration status](/reference/infrastructure/providers#integration-status).

## Artifact Format

Each artifact has named payloads with a SHA-256 digest, size, and media type.
Interfaces bind a payload to a versioned consumption contract with `payload`
and `spec` fields:

- **Download:** no interface. Consumers retain the bytes.
- **Static site:** `dev.struo.static-http.v1` declares the archive `root` and
  `index`. Consumers never serve files outside the root.
- **CLI, server, or application:** a producer-owned contract declares the
  entrypoint, platform, ports, or installation requirements a consumer needs.

Interfaces are declarations. Unknown interfaces survive export and stay
downloadable, but never grant permission to run a command. Target paths, Git
revisions, tracks, credentials, and infrastructure URLs are not part of an
artifact's content identity.

Exported packages contain `index.json` and `blobs/sha256/<digest>` files. The
root describes a `once.artifact_set.v1` document whose members refer to
`once.artifact.v1` manifests, with the media type
`application/vnd.once.artifact.v1+json`, which refer to payloads. Consumers verify every
descriptor's digest and size before trusting content.

## Publication Requests

A remote artifact provider exposes an authenticated HTTP endpoint. The protocol
never interprets application metadata:

- `GET <endpoint>` returns `{"schema":"once.publication_service.v1","destination":"<stable destination>"}`.
- `GET <endpoint>/publications/<key>` returns a receipt, 404 for an unknown
  intent, or 410 for an expired intent that cannot be reactivated.
- `POST <endpoint>/publications/<key>/content/<digest>` streams exact bytes as
  `application/octet-stream`. The receiver verifies SHA-256 before acknowledging
  with 204. A committed intent is immutable and rejects further uploads with 409.
- `POST <endpoint>/publications/<key>` commits this JSON intent only after the
  complete reachable closure, meaning the root and everything it refers to, is
  durably retained:

```json
{
  "schema": "once.publication_intent.v1",
  "root": {"digest": "sha256:<64 lowercase hex digits>", "size_bytes": 123, "media_type": "application/vnd.struo.artifact-set.v1+json"},
  "target": "application",
  "track": null,
  "revision": null
}
```

`key` is `sha256:` plus the SHA-256 of this complete intent serialized as
compact UTF-8 JSON with recursively sorted object keys. Both optional values
are present as strings or `null`; descriptor sizes are nonnegative integers.

## Receipts

A successful commit or lookup returns exactly `schema`, `key`, `root`,
`destination`, and `url`, with schema `once.publication_receipt.v1`. The URL is
absolute HTTPS, except same-origin HTTP for local development, and contains no
embedded credentials.

Remote publication is idempotent: repeating the same publication returns the
existing receipt without uploading content again. Different targets, tracks, or
revisions produce separate publications even when their content is equal.

## Client Behavior

Struo uploads each distinct exported digest, never files the server selects.
Responses are limited to one mebibyte, and redirects are not followed. Other
statuses and malformed or mismatching receipts are errors. An upload conflict
succeeds only if a separate lookup confirms the same publication. The client
does not retry ambiguous writes automatically.

## Consumer Responsibilities

Struo does not host static sites, install command-line tools, or start servers. A
compatible consumer validates the contract, unpacks safely, isolates untrusted
content, binds secrets, and owns routing, access, retention, and cleanup.
Retention and expiry are the receiver's policy; tell users how long a publication
stays available.
