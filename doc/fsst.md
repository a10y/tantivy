# FSST stored documents

Enable `fsst-compression` and set `IndexSettings::docstore_compression` to
`tantivy::store::Compressor::Fsst` (`"fsst"` in JSON). Enable the same feature
on readers. The default is unchanged. Each block trains and stores its own
symbol table, falling back to raw bytes if the table and compressed payload
would not save space. Reading one document still decodes its whole block on
a cache miss. This does not change postings or fast fields.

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

## Example results (Arm Neoverse-N3, release, fsst-rs 0.7.0, lz4_flex 0.14.2)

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
