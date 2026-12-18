//! In-memory vector store for tests.

use std::collections::HashMap;

use async_trait::async_trait;
use tokio::sync::RwLock;

use super::{ChunkRecord, SearchHit, VectorStore, cosine_similarity};
use crate::error::{Result, VaultError};

/// Keeps every chunk in memory and searches by brute force.
#[derive(Debug, Default)]
pub struct MemoryStore {
    collections: RwLock<HashMap<String, Vec<ChunkRecord>>>,
}

impl MemoryStore {
    pub fn new() -> Self {
        Self::default()
    }

    /// Number of chunks stored for a collection.
    pub async fn len(&self, collection_id: &str) -> usize {
        self.collections
            .read()
            .await
            .get(collection_id)
            .map_or(0, Vec::len)
    }

    /// Whether a collection has no chunks.
    pub async fn is_empty(&self, collection_id: &str) -> bool {
        self.len(collection_id).await == 0
    }
}

#[async_trait]
impl VectorStore for MemoryStore {
    async fn upsert(&self, collection_id: &str, chunks: Vec<ChunkRecord>) -> Result<()> {
        let mut collections = self.collections.write().await;
        let stored = collections.entry(collection_id.to_owned()).or_default();
        if let (Some(existing), Some(new)) = (stored.first(), chunks.first())
            && existing.embedding.len() != new.embedding.len()
        {
            return Err(VaultError::VectorStore(format!(
                "collection {collection_id} stores {}-dimensional vectors, received {}",
                existing.embedding.len(),
                new.embedding.len()
            )));
        }
        for chunk in chunks {
            stored.retain(|c| c.id != chunk.id);
            stored.push(chunk);
        }
        Ok(())
    }

    async fn search(
        &self,
        collection_id: &str,
        embedding: &[f32],
        limit: usize,
    ) -> Result<Vec<SearchHit>> {
        let collections = self.collections.read().await;
        let Some(chunks) = collections.get(collection_id) else {
            return Ok(Vec::new());
        };
        let mut hits: Vec<SearchHit> = chunks
            .iter()
            .map(|c| SearchHit {
                chunk_id: c.id.clone(),
                document_id: c.document_id.clone(),
                ordinal: c.ordinal,
                text: c.text.clone(),
                score: cosine_similarity(&c.embedding, embedding),
            })
            .collect();
        hits.sort_by(|a, b| b.score.total_cmp(&a.score));
        hits.truncate(limit);
        Ok(hits)
    }

    async fn delete_document(&self, collection_id: &str, document_id: &str) -> Result<()> {
        if let Some(chunks) = self.collections.write().await.get_mut(collection_id) {
            chunks.retain(|c| c.document_id != document_id);
        }
        Ok(())
    }

    async fn delete_collection(&self, collection_id: &str) -> Result<()> {
        self.collections.write().await.remove(collection_id);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chunk(id: &str, doc: &str, embedding: Vec<f32>) -> ChunkRecord {
        ChunkRecord {
            id: id.into(),
            document_id: doc.into(),
            ordinal: 0,
            text: id.into(),
            embedding,
        }
    }

    #[tokio::test]
    async fn returns_closest_chunks_first() {
        let store = MemoryStore::new();
        store
            .upsert(
                "c",
                vec![
                    chunk("a", "d1", vec![1.0, 0.0]),
                    chunk("b", "d2", vec![0.0, 1.0]),
                ],
            )
            .await
            .unwrap();
        let hits = store.search("c", &[0.9, 0.1], 1).await.unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].chunk_id, "a");
    }

    #[tokio::test]
    async fn deletes_documents_and_rejects_other_dimensions() {
        let store = MemoryStore::new();
        store
            .upsert("c", vec![chunk("a", "d1", vec![1.0, 0.0])])
            .await
            .unwrap();
        assert!(
            store
                .upsert("c", vec![chunk("b", "d1", vec![1.0])])
                .await
                .is_err()
        );
        store.delete_document("c", "d1").await.unwrap();
        assert!(store.is_empty("c").await);
    }
}
