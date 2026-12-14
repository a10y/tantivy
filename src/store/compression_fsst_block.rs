use std::io::{self, Read};
use std::sync::Arc;

use common::OwnedBytes;
use fsst::{Compressor, Decompressor, Symbol, ESCAPE_CODE};

use super::reader::{block_read_index, Block};

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "invalid FSST block")
}

// The original whole-block format starts with the nonzero decoded size (u32 LE).
// Zero marks independent streams: symbol count, lengths, packed symbols, codes,
// then the usual document index with offsets relative to the start of the codes.
pub(super) fn compress(input: &[u8], output: &mut Vec<u8>) -> io::Result<()> {
    let size = u32::try_from(input.len())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "FSST block too large"))?;
    let count = u32::from_le_bytes(*input.last_chunk().ok_or_else(invalid)?);
    if count == 0 || count as usize >= input.len() / 4 {
        return Err(invalid());
    }
    let docs = (0..count)
        .map(|i| Ok(&input[block_read_index(input, i)?]))
        .collect::<io::Result<Vec<_>>>()?;
    let compressor = Compressor::train(&docs);
    let lengths = compressor.symbol_lengths();
    output.clear();
    output.extend_from_slice(&0u32.to_le_bytes());
    output.push(lengths.len() as u8);
    output.extend_from_slice(lengths);
    for (symbol, &len) in compressor.symbol_table().iter().zip(lengths) {
        output.extend_from_slice(&symbol.to_u64().to_le_bytes()[..len as usize]);
    }
    let start = output.len();
    let mut offsets = Vec::with_capacity(docs.len());
    let index_size = (docs.len() + 1) * 4;
    for doc in docs {
        offsets.push((output.len() - start) as u32);
        output.extend_from_slice(&compressor.compress(doc));
        if lengths.is_empty() || output.len() + index_size >= input.len() + 5 {
            output.clear();
            output.extend_from_slice(&size.to_le_bytes());
            output.push(0);
            output.extend_from_slice(input);
            return Ok(());
        }
    }
    for offset in offsets {
        output.extend_from_slice(&offset.to_le_bytes());
    }
    output.extend_from_slice(&count.to_le_bytes());
    Ok(())
}

pub(super) struct FsstBlock {
    symbols: [Symbol; 255],
    lengths: [u8; 255],
    data: OwnedBytes,
}

impl FsstBlock {
    pub(super) fn document_bytes(&self, doc_pos: u32) -> crate::Result<OwnedBytes> {
        let range = block_read_index(&self.data, doc_pos)?;
        Ok(self.decode(&self.data[range])?)
    }

    fn decode(&self, codes: &[u8]) -> io::Result<OwnedBytes> {
        // An unpaired trailing escape would panic in fsst-rs.
        let escapes = codes
            .iter()
            .rev()
            .take_while(|&&b| b == ESCAPE_CODE)
            .count();
        if escapes % 2 != 0 {
            return Err(invalid());
        }
        let decoder = Decompressor::new(&self.symbols, &self.lengths);
        Ok(OwnedBytes::new(decoder.decompress(codes)))
    }
}

pub(super) fn open(bytes: OwnedBytes) -> io::Result<Block> {
    let mut input = bytes.as_slice();
    let mut header = [0; 5];
    input.read_exact(&mut header)?;
    let size = u32::from_le_bytes(header[..4].try_into().unwrap()) as usize;
    let count = header[4] as usize;
    if count == 0 {
        if input.len() != size {
            return Err(invalid());
        }
        return Ok(Block::Plain(bytes.slice(5..bytes.len())));
    }
    let mut lengths = [0; 255];
    let mut symbols = [Symbol::ZERO; 255];
    input.read_exact(&mut lengths[..count])?;
    for (symbol, &len) in symbols.iter_mut().zip(&lengths[..count]) {
        if !(1..=8).contains(&len) || input.len() < len as usize {
            return Err(invalid());
        }
        // Only the first `len` bytes are emitted. Load a full word instead of
        // copying each short symbol separately, except near the end of old blocks.
        *symbol = if let Some(word) = input.first_chunk() {
            Symbol::from_slice(word)
        } else {
            let mut word = [0; 8];
            word[..input.len()].copy_from_slice(input);
            Symbol::from_slice(&word)
        };
        input = &input[len as usize..];
    }
    let block = FsstBlock {
        symbols,
        lengths,
        data: bytes.slice(bytes.len() - input.len()..bytes.len()),
    };
    if size == 0 {
        return Ok(Block::Fsst(Arc::new(block)));
    }
    let decoded = block.decode(input)?;
    if decoded.len() != size {
        return Err(invalid());
    }
    Ok(Block::Plain(decoded))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selective_decode() {
        let first = b"abc\0abc\xff".repeat(1024);
        let second = b"other document".repeat(256);
        let mut input = first.clone();
        input.extend_from_slice(&second);
        input.extend_from_slice(&0u32.to_le_bytes());
        input.extend_from_slice(&(first.len() as u32).to_le_bytes());
        input.extend_from_slice(&2u32.to_le_bytes());
        let mut encoded = Vec::new();
        compress(&input, &mut encoded).unwrap();
        let block = open(OwnedBytes::new(encoded.clone())).unwrap();
        assert!(matches!(block, Block::Fsst(_)));
        assert_eq!(block.document_bytes(1).unwrap().as_slice(), second);
        assert_eq!(block.document_bytes(0).unwrap().as_slice(), first);
        assert!(block.document_bytes(2).is_err());

        // Break only the second stream. The first must still be readable.
        let end = encoded.len() - 12;
        encoded[end - 2..end].copy_from_slice(&[0, ESCAPE_CODE]);
        let block = open(OwnedBytes::new(encoded.clone())).unwrap();
        assert_eq!(block.document_bytes(0).unwrap().as_slice(), first);
        assert!(block.document_bytes(1).is_err());
        encoded[5] = 9;
        assert!(open(OwnedBytes::new(encoded)).is_err());
    }

    #[test]
    fn legacy_and_raw_blocks() {
        // Old encoding: one symbol for 'a', followed by a literal offset and count.
        let old = vec![
            9, 0, 0, 0, 1, 1, b'a', 0, 255, 0, 255, 0, 255, 0, 255, 0, 255, 1, 255, 0, 255, 0, 255,
            0,
        ];
        let block = open(OwnedBytes::new(old)).unwrap();
        assert_eq!(block.document_bytes(0).unwrap().as_slice(), b"a");
        let mut encoded = Vec::new();
        compress(&[b'a', 0, 0, 0, 0, 1, 0, 0, 0], &mut encoded).unwrap();
        assert_eq!(encoded[4], 0);
        let raw = open(OwnedBytes::new(encoded)).unwrap();
        assert_eq!(raw.document_bytes(0).unwrap().as_slice(), b"a");
    }
}
