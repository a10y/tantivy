//! cargo run --release --features fsst-compression --example fsst_vs_lz4
//! Optionally pass a JSONL file with title, body and url fields and a repeat count.

use std::fs;
use std::hint::black_box;
use std::time::Instant;

use rand::rngs::StdRng;
use rand::seq::SliceRandom;
use rand::SeedableRng;
use serde::Deserialize;
use tantivy::schema::{Schema, STORED, TEXT};
use tantivy::store::Compressor;
use tantivy::{doc, DocAddress, Index, IndexSettings, Searcher, TantivyDocument};

#[derive(Deserialize)]
struct Article {
    title: String,
    body: String,
    url: String,
}

fn read_pass(searcher: &Searcher, ids: &[u32]) -> tantivy::Result<f64> {
    let start = Instant::now();
    for &id in ids {
        black_box(searcher.doc::<TantivyDocument>(DocAddress::new(0, id))?);
    }
    Ok(start.elapsed().as_secs_f64() * 1e9 / ids.len() as f64)
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let path = args.next().unwrap_or_else(|| "benches/wiki.json".into());
    let repeats: usize = args.next().map(|s| s.parse()).transpose()?.unwrap_or(32);
    let mut schema = Schema::builder();
    let title = schema.add_text_field("title", TEXT | STORED);
    let body = schema.add_text_field("body", TEXT | STORED);
    let url = schema.add_text_field("url", STORED);
    let schema = schema.build();
    let mut docs = Vec::new();
    for line in fs::read_to_string(path)?.lines() {
        let article: Article = serde_json::from_str(line)?;
        docs.push(doc!(title => article.title, body => article.body, url => article.url));
    }
    let n = u32::try_from(docs.len() * repeats)?;
    assert!(n > 0);
    let sequential: Vec<_> = (0..n).collect();
    let mut random = sequential.clone();
    random.shuffle(&mut StdRng::seed_from_u64(42));
    let codecs = [Compressor::Lz4, Compressor::Fsst];
    let mut indexes = Vec::new();
    for codec in codecs {
        let dir = tempfile::tempdir()?;
        let settings = IndexSettings {
            docstore_compression: codec,
            ..Default::default()
        };
        let index = Index::builder()
            .schema(schema.clone())
            .settings(settings)
            .create_in_dir(dir.path())?;
        let mut writer = index.writer_with_num_threads(1, 256_000_000)?;
        let start = Instant::now();
        for doc in docs.iter().cycle().take(n as usize) {
            writer.add_document(doc.clone())?;
        }
        writer.commit()?;
        writer.wait_merging_threads()?;
        let elapsed = start.elapsed();
        let index = Index::open_in_dir(dir.path())?;
        assert_eq!(index.settings().docstore_compression, codec);
        let searcher = index.reader()?.searcher();
        assert_eq!(searcher.segment_readers().len(), 1);
        assert_eq!(searcher.num_docs(), u64::from(n));
        for &id in &sequential {
            let actual = searcher.doc::<TantivyDocument>(DocAddress::new(0, id))?;
            assert_eq!(actual, docs[id as usize % docs.len()]);
        }
        let mut total = 0;
        let mut store = 0;
        for entry in fs::read_dir(dir.path())? {
            let entry = entry?;
            let size = entry.metadata()?.len();
            total += size;
            if entry.path().extension().is_some_and(|ext| ext == "store") {
                store += size;
            }
        }
        println!(
            "{codec:?}: {n} docs, block={} store={store} index={total} build={elapsed:?}",
            index.settings().docstore_blocksize
        );
        indexes.push((index, dir));
    }
    for (name, ids, cache) in [
        ("random, cache off", &random, 0),
        ("random, default cache", &random, 100),
        ("sequential, default cache", &sequential, 100),
    ] {
        let mut searchers = Vec::new();
        for (index, _) in &indexes {
            let reader = index
                .reader_builder()
                .doc_store_cache_num_blocks(cache)
                .try_into()?;
            let searcher = reader.searcher();
            read_pass(&searcher, ids)?;
            searchers.push(searcher);
        }
        let warm_hits: Vec<_> = searchers
            .iter()
            .map(|s| s.doc_store_cache_stats().cache_hits)
            .collect();
        let mut times = [Vec::new(), Vec::new()];
        for round in 0..9 {
            for i in [round % 2, 1 - round % 2] {
                times[i].push(read_pass(&searchers[i], ids)?);
            }
        }
        for (i, mut samples) in times.into_iter().enumerate() {
            let codec = codecs[i];
            let hits = searchers[i].doc_store_cache_stats().cache_hits - warm_hits[i];
            let hit_rate = 100.0 * hits as f64 / (samples.len() * ids.len()) as f64;
            samples.sort_by(f64::total_cmp);
            println!(
                "{codec:?} {name}: {:.1} ns/doc (min {:.1}, max {:.1}), {hit_rate:.1}% hits",
                samples[4], samples[0], samples[8]
            );
        }
    }
    Ok(())
}
