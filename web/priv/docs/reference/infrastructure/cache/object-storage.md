# Object storage layout

With the [object storage provider](/guide/infrastructure/object-storage), Struo writes its cache straight to S3, Azure Blob Storage or a service that speaks either API. You don't run any code for it. This page describes the objects, for anyone who inspects, copies or expires them.

Struo writes three kinds of object under the prefix you configure:

```text
<prefix>/v2/cas/<struo-digest-hex>   header, then the content as one zstd stream
<prefix>/v2/ac/<action-digest-hex>   the result of one action, as JSON
<prefix>/v2/ac-bundle/<hex>          several results, to save requests
```

`v2` is the version of the layout. Struo no longer reads `v1`, which stored content uncompressed, so a bucket that an older release filled starts empty.

## Content

A content object starts with a 26-byte header:

| Bytes | Value |
| --- | --- |
| 18 | `struo.cas.zstd.v1` followed by a zero byte |
| 8 | The uncompressed length, as an unsigned little-endian integer |

The rest is a zstd stream that decodes to exactly that many bytes, with a window of at most 8 MiB. Struo reads the header on its own to learn the size, and decodes the rest while it downloads. An object without the header is damaged, which is not the same as missing.

## Results

A result object holds the [JSON record](/reference/infrastructure/cache#content-and-action-results) from the cache contract. Struo uploads the content a record names before the record itself. It checks the size and digest of the content it downloads before saving it locally.

A record can be up to 16 MiB. Struo keeps a larger one on the computer that produced it, so other computers see a miss.

## Bundles

A build reads one bundle when it starts and writes it when it ends. A bundle is at most 8 MiB and only saves requests, so you can delete bundles without losing results.

## Failures

Only a missing object is a miss. Authentication and permission errors are refusals. Struo retries other failures and then treats them as an outage.

Credentials come from the computer that runs Struo and are never stored in an object. The [setup guide](/guide/infrastructure/object-storage) says where Struo looks for them.
