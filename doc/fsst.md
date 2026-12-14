# FSST stored documents

Enable `fsst-compression` and set `IndexSettings::docstore_compression` to
`tantivy::store::Compressor::Fsst` (`"fsst"` in JSON). Enable the same feature
on readers. The default is unchanged. Each block trains one shared symbol
table but encodes documents independently. A plain index at the end of the
block gives the compressed range of each document. The reader loads the block
on a cache miss and caches the parsed table and encoded bytes. Each read,
even a cache hit, expands only the requested document, including all of its
stored fields. If compression would grow the block, the writer stores it raw.
Postings and fast fields are unchanged.

Readers also accept the earlier whole-block FSST encoding. Upgrade readers
before writers: older readers cannot decode the new format. Reindex to get
selective reads everywhere, since merges can copy existing blocks verbatim.

## Reproduce from the repository root

```sh
cargo run --release --features fsst-compression --example fsst_vs_lz4
cargo run --release --features fsst-compression --example fsst_vs_lz4 -- benches/wiki.json 1
```

The first run repeats the 1,000 Wikipedia articles 32 times to exceed the
100-block cache. The second uses each article once. Title and body are indexed
and stored; URL is stored only. Both indexes use one segment and the default
16 KiB block target. The example reopens each index and checks every document.
It measures `Searcher::doc` including deserialization, not query execution or
cold disk I/O. Each workload has one warm-up pass, then nine passes alternating
codec order. Random reads use the same seeded permutation for both codecs.

## Per-document FSST

Arm Neoverse-N3, release, fsst-rs 0.7.0, lz4_flex 0.14.2. The 32,000-document
run used the same benchmark and settings as the baseline below.

| Metric | LZ4 | Per-document FSST |
|---|---:|---:|
| Store bytes | 22,213,799 | 22,650,764 |
| Whole index bytes | 34,641,103 | 35,078,069 |
| Build time | 0.699 s | 1.720 s |
| Random, cache off | 6.620 µs/doc | 2.170 µs/doc |
| Random, 5.0% cache hits | 6.681 µs/doc | 2.237 µs/doc |
| Sequential, 93.7% cache hits | 1.167 µs/doc | 1.234 µs/doc |

Random reads with the default cache were 2.99× as fast for a 1.26% larger
index. With only 1,000 documents and 100% cache hits, LZ4 instead took
0.724 µs/doc versus 1.073 for FSST: LZ4 serves hits from decoded bytes while
FSST still decodes the requested document. With the cache disabled on that
same small corpus the times were 6.087 and 1.608 µs/doc respectively.

## Baseline: whole-block FSST (01dd7373)

Arm Neoverse-N3, release, fsst-rs 0.7.0, lz4_flex 0.14.2.

32,000 documents. Sizes are logical file bytes; read times are medians of
pass averages. Build time is a single measurement from adding documents through
commit and waiting for merges.

| Metric | LZ4 | FSST |
|---|---:|---:|
| Store bytes | 22,213,799 | 22,166,958 |
| Whole index bytes | 34,641,103 | 34,594,263 |
| Build time | 0.707 s | 1.939 s |
| Random, cache off | 6.482 µs/doc | 7.124 µs/doc |
| Random, 5.0% cache hits | 6.652 µs/doc | 7.276 µs/doc |
| Sequential, 93.7% cache hits | 1.149 µs/doc | 1.188 µs/doc |

With 1,000 documents and 100% cache hits, random reads took 0.733 µs/doc
for LZ4 and 0.744 µs/doc for FSST. With the cache off they took 6.206 and
6.668 µs/doc respectively. The small size saving on this fixture did not
offset the extra read and build time. Repeated articles affect the relative
size of the inverted index; use your own JSONL and repeat count for a workload
comparison that fits in the example's single segment.
