use std::io::{self, Read};

use fsst::{Compressor, Decompressor, Symbol, ESCAPE_CODE};

// Decoded size (u32 LE), symbol count (u8), one length per symbol, packed
// symbol bytes in code order, then FSST codes. Count zero denotes raw bytes.
pub(super) fn compress(input: &[u8], output: &mut Vec<u8>) -> io::Result<()> {
    let size = u32::try_from(input.len())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "FSST block too large"))?;
    output.clear();
    output.extend_from_slice(&size.to_le_bytes());
    let compressor = Compressor::train(&vec![input]);
    let codes = compressor.compress(input);
    let lengths = compressor.symbol_lengths();
    let table_size = lengths.len() + lengths.iter().map(|&len| len as usize).sum::<usize>();
    if lengths.is_empty() || table_size + codes.len() >= input.len() {
        output.push(0);
        output.extend_from_slice(input);
        return Ok(());
    }
    output.push(lengths.len() as u8);
    output.extend_from_slice(lengths);
    for (symbol, &len) in compressor.symbol_table().iter().zip(lengths) {
        output.extend_from_slice(&symbol.to_u64().to_le_bytes()[..len as usize]);
    }
    output.extend_from_slice(&codes);
    Ok(())
}

pub(super) fn decompress(mut input: &[u8], output: &mut Vec<u8>) -> io::Result<()> {
    let invalid = || io::Error::new(io::ErrorKind::InvalidData, "invalid FSST block");
    let mut header = [0; 5];
    input.read_exact(&mut header)?;
    let size = u32::from_le_bytes(header[..4].try_into().unwrap()) as usize;
    let count = header[4] as usize;
    if count == 0 {
        if input.len() != size {
            return Err(invalid());
        }
        output.clear();
        output.extend_from_slice(input);
        return Ok(());
    }
    let mut lengths = [0; 255];
    let mut symbols = [Symbol::ZERO; 255];
    input.read_exact(&mut lengths[..count])?;
    for (symbol, &len) in symbols.iter_mut().zip(&lengths[..count]) {
        if !(1..=8).contains(&len) {
            return Err(invalid());
        }
        let mut bytes = [0; 8];
        input.read_exact(&mut bytes[..len as usize])?;
        *symbol = Symbol::from_slice(&bytes);
    }
    // An unpaired trailing escape would panic in fsst-rs. Two escapes encode a literal 255.
    let trailing_escapes = input
        .iter()
        .rev()
        .take_while(|&&b| b == ESCAPE_CODE)
        .count();
    if trailing_escapes % 2 != 0 {
        return Err(invalid());
    }
    *output = Decompressor::new(&symbols, &lengths).decompress(input);
    if output.len() != size {
        return Err(invalid());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let mut encoded = Vec::new();
        let mut decoded = Vec::new();
        for input in [vec![], (0..=255).collect(), b"abc\0abc\xff".repeat(2048)] {
            compress(&input, &mut encoded).unwrap();
            assert_eq!(encoded[4] == 0, input.len() <= 256);
            decompress(&encoded, &mut decoded).unwrap();
            assert_eq!(decoded, input);
        }
        encoded.push(ESCAPE_CODE);
        assert!(decompress(&encoded, &mut decoded).is_err());
        encoded.pop();
        encoded[5] = 9;
        assert!(decompress(&encoded, &mut decoded).is_err());
    }
}
