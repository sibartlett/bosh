//! A file's fingerprint: its size plus a checksum of its first and last
//! 64 KiB, the OpenSubtitles hash (catalog.md#files), read through the
//! source.

use std::ops::Range;

use futures_util::StreamExt;
use sources_api::{Source, SourceError, SourcePath};

/// How much of each end is read.
const CHUNK: u64 = 64 * 1024;

/// The OpenSubtitles hash of the file at `path`, of `size` bytes: the size
/// plus every 64-bit little-endian word of its first and last 64 KiB,
/// wrapping, as 8 bytes big-endian (the hash's usual hex, as bytes).
pub async fn fingerprint(source: &dyn Source, path: &SourcePath, size: u64) -> Result<Vec<u8>, SourceError> {
    let head = read(source, path, 0..CHUNK.min(size)).await?;
    let tail = read(source, path, size.saturating_sub(CHUNK)..size).await?;
    Ok(hash(size, &head, &tail).to_be_bytes().to_vec())
}

fn hash(size: u64, head: &[u8], tail: &[u8]) -> u64 {
    let mut hash = size;
    for chunk in [head, tail] {
        for word in chunk.chunks(8) {
            let mut bytes = [0_u8; 8];
            bytes[..word.len()].copy_from_slice(word);
            hash = hash.wrapping_add(u64::from_le_bytes(bytes));
        }
    }
    hash
}

/// `range` of the file, at most [`CHUNK`] bytes whatever the source sends.
async fn read(source: &dyn Source, path: &SourcePath, range: Range<u64>) -> Result<Vec<u8>, SourceError> {
    let mut stream = source.read(path, Some(range)).await?;
    let mut bytes = Vec::new();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk?;
        let room = usize::try_from(CHUNK).unwrap_or(usize::MAX).saturating_sub(bytes.len());
        bytes.extend_from_slice(&chunk[..chunk.len().min(room)]);
        if room <= chunk.len() {
            break;
        }
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_hash_is_the_size_plus_both_ends() {
        // A file of 16 bytes: both ends are the whole of it.
        let data: Vec<u8> = (1..=16).collect();
        let words = u64::from_le_bytes(data[..8].try_into().unwrap())
            .wrapping_add(u64::from_le_bytes(data[8..].try_into().unwrap()));
        assert_eq!(hash(16, &data, &data), 16_u64.wrapping_add(words).wrapping_add(words));
        // A last word cut short counts as if padded with zeros.
        assert_eq!(hash(3, &[1, 0, 0], &[1, 0, 0]), 5);
    }
}
