use std::io;

use common::OwnedBytes;
use serde::{Deserialize, Serialize};

use super::reader::Block;
use super::Compressor;

/// Decompressor is deserialized from the doc store footer, when opening an index.
#[derive(Clone, Debug, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Decompressor {
    /// No compression
    None,
    /// Use the lz4 decompressor (block format)
    #[cfg(feature = "lz4-compression")]
    Lz4,
    /// Use the FSST decompressor.
    #[cfg(feature = "fsst-compression")]
    Fsst,
    /// Use the zstd decompressor
    #[cfg(feature = "zstd-compression")]
    Zstd,
}

impl From<Compressor> for Decompressor {
    fn from(compressor: Compressor) -> Self {
        match compressor {
            Compressor::None => Decompressor::None,
            #[cfg(feature = "lz4-compression")]
            Compressor::Lz4 => Decompressor::Lz4,
            #[cfg(feature = "fsst-compression")]
            Compressor::Fsst => Decompressor::Fsst,
            #[cfg(feature = "zstd-compression")]
            Compressor::Zstd(_) => Decompressor::Zstd,
        }
    }
}

impl Decompressor {
    pub(crate) fn from_id(id: u8) -> Decompressor {
        match id {
            0 => Decompressor::None,
            #[cfg(feature = "lz4-compression")]
            1 => Decompressor::Lz4,
            #[cfg(feature = "zstd-compression")]
            4 => Decompressor::Zstd,
            #[cfg(feature = "fsst-compression")]
            5 => Decompressor::Fsst,
            _ => panic!("unknown compressor id {id:?}"),
        }
    }

    pub(crate) fn get_id(&self) -> u8 {
        match self {
            Self::None => 0,
            #[cfg(feature = "lz4-compression")]
            Self::Lz4 => 1,
            #[cfg(feature = "zstd-compression")]
            Self::Zstd => 4,
            #[cfg(feature = "fsst-compression")]
            Self::Fsst => 5,
        }
    }

    pub(super) fn open_block(&self, bytes: OwnedBytes) -> io::Result<Block> {
        match self {
            Self::None => Ok(Block::Plain(bytes)),
            #[cfg(feature = "fsst-compression")]
            Self::Fsst => super::compression_fsst_block::open(bytes),
            #[cfg(feature = "lz4-compression")]
            Self::Lz4 => {
                let mut output = Vec::new();
                super::compression_lz4_block::decompress(&bytes, &mut output)?;
                Ok(Block::Plain(OwnedBytes::new(output)))
            }
            #[cfg(feature = "zstd-compression")]
            Self::Zstd => {
                let mut output = Vec::new();
                super::compression_zstd_block::decompress(&bytes, &mut output)?;
                Ok(Block::Plain(OwnedBytes::new(output)))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compressor_decompressor_id_test() {
        assert_eq!(Decompressor::from(Compressor::None), Decompressor::None);
        #[cfg(feature = "lz4-compression")]
        assert_eq!(Decompressor::from(Compressor::Lz4), Decompressor::Lz4);
        #[cfg(feature = "zstd-compression")]
        assert_eq!(
            Decompressor::from(Compressor::Zstd(Default::default())),
            Decompressor::Zstd
        );
    }

    #[test]
    fn test_decompress_block_none_is_zero_copy() {
        let block = OwnedBytes::new(b"hello".to_vec());
        let ptr = block.as_slice().as_ptr();
        match Decompressor::None.open_block(block).unwrap() {
            Block::Plain(bytes) => assert_eq!(bytes.as_slice().as_ptr(), ptr),
            #[cfg(feature = "fsst-compression")]
            Block::Fsst(_) => panic!("expected uncompressed bytes"),
        }
    }
}
