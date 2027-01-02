# HTTP cache protocol

Any web server that can store a file under an address and return it can be a Struo cache. People select it with the [HTTP cache provider](/guide/infrastructure/http-cache). `struo cache serve` is a ready-made server that speaks everything on this page.

A service only has to support [the addresses](#addresses) and [three methods](#methods). The rest makes it faster or supports more kinds of build.

Requests carry the credential that the [provider's `auth`](/guide/infrastructure/http-cache) names. With a bearer token, that is the header `Authorization: Bearer <token>`. Answer `401` when it is missing or wrong.

To use a server that follows Bazel's HTTP cache layout, see the [Bazel HTTP layout](/reference/infrastructure/cache/reapi#bazel-http-layout) instead.

## Addresses

Each entry is one path segment after the configured URL and key prefix:

```text
<url>/<key_prefix>v1.cas.<struo-digest-hex>   the content, uncompressed
<url>/<key_prefix>v1.ac.<action-digest-hex>   the result of one action, as JSON
<url>/<key_prefix>v1.ac-bundle.<hex>          several results, to save requests
```

If your server checks names, accept all three. The [remote cache contract](/reference/infrastructure/cache#content-and-action-results) describes the JSON record, which can be up to 16 MiB. A build reads one bundle when it starts and writes it when it ends. A bundle is at most 8 MiB, and a missing one only costs more requests.

## Methods

| Method | Answer |
| --- | --- |
| `GET` | `200` with the exact stored bytes and a `Content-Length`, or `404` when there is no entry |
| `HEAD` | `200` with the stored length in `Content-Length`, or `404` |
| `PUT` | Any `2xx` once the whole body is stored. Never make part of a body readable. |

When a `PUT` gets a `409`, Struo sends a `HEAD`. An entry of the same length counts as stored, because content never changes under its name. Otherwise Struo creates each folder of the key prefix with the WebDAV method `MKCOL` and sends the `PUT` once more.

## Status codes

| Status | Meaning |
| --- | --- |
| `404` | A miss |
| `401`, `403` | A refusal |
| `408`, `429`, `5xx`, or no connection | An outage |
| Any other | A protocol error |

## Create a record only once

[Retained answers](/reference/infrastructure/cache#retained-answers) need the server to store a record only when there is none. Native Cargo and Go builds use them, so support this if your customers build either.

1. Send `X-Struo-Create: 1` with every `GET` response for a result, including `404`.
2. Struo then sends the record as the body of a `POST` with `If-None-Match: *` to the result's address.
3. Create the record in one atomic step and answer `204`. If one exists, leave it alone and answer `412`.

Struo reads the stored answer back in both cases. It never retries with a `PUT`.

## Compressed downloads

Struo sends `Accept-Encoding: zstd` when it downloads content. You can ignore that and return the plain bytes. To compress, answer with:

- `Content-Encoding: zstd`, and a zstd window of at most 8 MiB
- `X-Struo-Uncompressed-Length`, the length after decoding. Without it, Struo asks for the length with a `HEAD`.
- `Vary: Accept-Encoding`, also on plain responses if you sometimes compress

`Content-Length`, when you send it, is then the compressed length. Chunked responses work too. Struo still checks the decoded size and digest.

`HEAD`, uploads and downloads of results always use plain bytes. Compression changes only the download, not what is stored or how it is named.

## Check many entries at once

A server can answer up to 64 availability checks in one request. Send `X-Struo-Head-Many: 1` on normal responses to offer it. Struo may then send a `HEAD` to the first entry's address with all names in one header:

```http
X-Struo-Head-Keys: v1.cas.<digest>,v1.cas.<digest>
```

Names are relative to the configured URL and prefix. Check all of them before you look anything up. Answer `200` with `Content-Length: 0`, `Cache-Control: no-store` and the uncompressed sizes in the same order:

```http
X-Struo-Head-Sizes: 1204,-
```

`-` means missing, and `0` is an empty entry that exists. Repeat a size when a name is repeated. A malformed size or a wrong number of sizes is a protocol error, not a miss.

If the sizes header stops arriving, Struo goes back to one `HEAD` per entry. It never sends a batch to a server that didn't offer it.

## What `struo cache serve` does

The [setup guide](/guide/infrastructure/http-cache#run-struo-as-the-server) covers credentials, encryption, disk limits and restarts. These details matter when you compare another server with it:

- It serves from the root of the URL with bearer authentication, and supports everything above.
- It stores bytes without checking digests. Struo checks them on the computer that restores them.
- It keeps HTTP/1.1 connections open, and closes one after ten seconds without traffic or after a request it rejects. Each connection reserves 128 KiB of the memory limit.
- It compresses downloads of 64 KiB and more with zstd level 3. This reserves 32 MiB of the memory limit, and the server sends plain bytes when that isn't free.
