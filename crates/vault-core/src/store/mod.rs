//! Vector storage for document chunks.
//!
//! [`LanceStore`] keeps vectors on disk with LanceDB and is what the vault
//! uses by default. [`MemoryStore`] keeps them in memory for tests. Another
//! backend (for example PostgreSQL with pgvector for a shared server) only
//! needs to implement [`VectorStore`].

mod lance;
mod memory;

pub use lance::LanceStore;
pub use memory::MemoryStore;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use crate::error::Result;

/// A chunk of a document together with its embedding.
#[derive(Debug, Clone, PartialEq)]
pub struct ChunkRecord {
    pub id: String,
    pub document_id: String,
    /// Position of the chunk inside its document, starting at 0.
    pub ordinal: u32,
    pub text: String,
    pub embedding: Vec<f32>,
}

/// A chunk found by a similarity search.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SearchHit {
    pub chunk_id: String,
    pub document_id: String,
    pub ordinal: u32,
    pub text: String,
    /// Cosine similarity in `[-1, 1]`; higher is closer.
    pub score: f32,
}

/// Stores chunk embeddings per collection and finds the closest ones.
#[async_trait]
pub trait VectorStore: Send + Sync {
    /// Add chunks to a collection. All chunks of a collection share one dimension.
    async fn upsert(&self, collection_id: &str, chunks: Vec<ChunkRecord>) -> Result<()>;

    /// The `limit` chunks closest to `embedding`, best first.
    async fn search(
        &self,
        collection_id: &str,
        embedding: &[f32],
        limit: usize,
    ) -> Result<Vec<SearchHit>>;

    /// Remove every chunk of a document.
    async fn delete_document(&self, collection_id: &str, document_id: &str) -> Result<()>;

    /// Remove a whole collection.
    async fn delete_collection(&self, collection_id: &str) -> Result<()>;
}

/// Cosine similarity of two vectors; 0 when either is empty or zero.
pub(crate) fn cosine_similarity(a: &[f32], b: &[f32]) -> f32 {
    if a.len() != b.len() || a.is_empty() {
        return 0.0;
    }
    let (mut dot, mut na, mut nb) = (0.0_f32, 0.0_f32, 0.0_f32);
    for (x, y) in a.iter().zip(b) {
        dot += x * y;
        na += x * x;
        nb += y * y;
    }
    if na == 0.0 || nb == 0.0 {
        0.0
    } else {
        dot / (na.sqrt() * nb.sqrt())
    }
}

#[cfg(test)]
mod tests {
    use super::cosine_similarity;

    #[test]
    fn cosine_of_identical_vectors_is_one() {
        assert!((cosine_similarity(&[1.0, 2.0], &[1.0, 2.0]) - 1.0).abs() < 1e-6);
    }

    #[test]
    fn cosine_handles_mismatched_and_zero_vectors() {
        assert_eq!(cosine_similarity(&[1.0], &[1.0, 2.0]), 0.0);
        assert_eq!(cosine_similarity(&[0.0, 0.0], &[1.0, 2.0]), 0.0);
    }
}
