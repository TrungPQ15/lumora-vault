//! On-disk vector store backed by LanceDB.

use std::path::Path;
use std::sync::Arc;

use async_trait::async_trait;
use futures::TryStreamExt;
use lancedb::arrow::arrow_array::types::Float32Type;
use lancedb::arrow::arrow_array::{
    Array, FixedSizeListArray, Float32Array, RecordBatch, StringArray, UInt32Array,
};
use lancedb::arrow::arrow_schema::{DataType, Field, Schema};
use lancedb::query::{ExecutableQuery, QueryBase};
use lancedb::{Connection, DistanceType, Table};
use tokio::sync::Mutex;

use super::{ChunkRecord, SearchHit, VectorStore};
use crate::error::{Result, VaultError};

/// Stores each collection as one LanceDB table under the vault's data folder.
pub struct LanceStore {
    connection: Connection,
    /// Serialises table creation so two ingests cannot create the same table.
    create_lock: Mutex<()>,
}

impl std::fmt::Debug for LanceStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LanceStore").finish_non_exhaustive()
    }
}

impl LanceStore {
    /// Open (or create) the vector database in `path`.
    pub async fn open(path: &Path) -> Result<Self> {
        std::fs::create_dir_all(path)?;
        let uri = path.to_str().ok_or_else(|| {
            VaultError::InvalidInput("the data folder path is not valid UTF-8".into())
        })?;
        let connection = lancedb::connect(uri).execute().await?;
        Ok(Self {
            connection,
            create_lock: Mutex::new(()),
        })
    }

    async fn table(&self, collection_id: &str) -> Result<Option<Table>> {
        match self
            .connection
            .open_table(table_name(collection_id)?)
            .execute()
            .await
        {
            Ok(table) => Ok(Some(table)),
            Err(lancedb::Error::TableNotFound { .. }) => Ok(None),
            Err(error) => Err(error.into()),
        }
    }
}

/// Table name for a collection; ids are restricted so they are safe in names and filters.
fn table_name(collection_id: &str) -> Result<String> {
    Ok(format!("chunks_{}", safe_id(collection_id)?))
}

fn safe_id(id: &str) -> Result<&str> {
    if !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        Ok(id)
    } else {
        Err(VaultError::InvalidInput(format!(
            "invalid identifier: {id}"
        )))
    }
}

fn schema(dimensions: i32) -> Arc<Schema> {
    Arc::new(Schema::new(vec![
        Field::new("id", DataType::Utf8, false),
        Field::new("document_id", DataType::Utf8, false),
        Field::new("ordinal", DataType::UInt32, false),
        Field::new("text", DataType::Utf8, false),
        Field::new(
            "vector",
            DataType::FixedSizeList(
                Arc::new(Field::new("item", DataType::Float32, true)),
                dimensions,
            ),
            false,
        ),
    ]))
}

fn to_batch(chunks: &[ChunkRecord]) -> Result<RecordBatch> {
    let dimensions = chunks.first().map_or(0, |c| c.embedding.len());
    if chunks.iter().any(|c| c.embedding.len() != dimensions) || dimensions == 0 {
        return Err(VaultError::VectorStore(
            "all chunks in one write must have embeddings of the same, non-zero size".into(),
        ));
    }
    let dimensions = i32::try_from(dimensions)
        .map_err(|_| VaultError::VectorStore("embedding is too large".into()))?;
    let vectors = FixedSizeListArray::from_iter_primitive::<Float32Type, _, _>(
        chunks
            .iter()
            .map(|c| Some(c.embedding.iter().copied().map(Some).collect::<Vec<_>>())),
        dimensions,
    );
    RecordBatch::try_new(
        schema(dimensions),
        vec![
            Arc::new(StringArray::from_iter_values(
                chunks.iter().map(|c| c.id.as_str()),
            )),
            Arc::new(StringArray::from_iter_values(
                chunks.iter().map(|c| c.document_id.as_str()),
            )),
            Arc::new(UInt32Array::from_iter_values(
                chunks.iter().map(|c| c.ordinal),
            )),
            Arc::new(StringArray::from_iter_values(
                chunks.iter().map(|c| c.text.as_str()),
            )),
            Arc::new(vectors),
        ],
    )
    .map_err(|e| VaultError::VectorStore(e.to_string()))
}

fn column<'a, T: 'static>(batch: &'a RecordBatch, name: &str) -> Result<&'a T> {
    batch
        .column_by_name(name)
        .and_then(|c| c.as_any().downcast_ref::<T>())
        .ok_or_else(|| VaultError::VectorStore(format!("search result has no {name} column")))
}

fn hits_from(batch: &RecordBatch) -> Result<Vec<SearchHit>> {
    let ids: &StringArray = column(batch, "id")?;
    let documents: &StringArray = column(batch, "document_id")?;
    let ordinals: &UInt32Array = column(batch, "ordinal")?;
    let texts: &StringArray = column(batch, "text")?;
    let distances: &Float32Array = column(batch, "_distance")?;
    Ok((0..batch.num_rows())
        .map(|row| SearchHit {
            chunk_id: ids.value(row).to_owned(),
            document_id: documents.value(row).to_owned(),
            ordinal: ordinals.value(row),
            text: texts.value(row).to_owned(),
            // LanceDB's cosine distance is 1 - cosine similarity.
            score: 1.0
                - if distances.is_null(row) {
                    1.0
                } else {
                    distances.value(row)
                },
        })
        .collect())
}

#[async_trait]
impl VectorStore for LanceStore {
    async fn upsert(&self, collection_id: &str, chunks: Vec<ChunkRecord>) -> Result<()> {
        if chunks.is_empty() {
            return Ok(());
        }
        let batch = to_batch(&chunks)?;
        let _guard = self.create_lock.lock().await;
        match self.table(collection_id).await? {
            Some(table) => {
                let ids = chunks
                    .iter()
                    .map(|c| safe_id(&c.id).map(|id| format!("'{id}'")))
                    .collect::<Result<Vec<_>>>()?
                    .join(", ");
                let predicate = format!("id IN ({ids})");
                table.delete(&predicate).await?;
                table.add(batch).execute().await?;
            }
            None => {
                self.connection
                    .create_table(table_name(collection_id)?, batch)
                    .execute()
                    .await?;
            }
        }
        Ok(())
    }

    async fn search(
        &self,
        collection_id: &str,
        embedding: &[f32],
        limit: usize,
    ) -> Result<Vec<SearchHit>> {
        let Some(table) = self.table(collection_id).await? else {
            return Ok(Vec::new());
        };
        let batches: Vec<RecordBatch> = table
            .vector_search(embedding)?
            .distance_type(DistanceType::Cosine)
            .limit(limit)
            .execute()
            .await?
            .try_collect()
            .await?;
        let mut hits = Vec::new();
        for batch in &batches {
            hits.extend(hits_from(batch)?);
        }
        hits.sort_by(|a, b| b.score.total_cmp(&a.score));
        hits.truncate(limit);
        Ok(hits)
    }

    async fn delete_document(&self, collection_id: &str, document_id: &str) -> Result<()> {
        if let Some(table) = self.table(collection_id).await? {
            let predicate = format!("document_id = '{}'", safe_id(document_id)?);
            table.delete(&predicate).await?;
        }
        Ok(())
    }

    async fn delete_collection(&self, collection_id: &str) -> Result<()> {
        let name = table_name(collection_id)?;
        match self.connection.drop_table(&name, &[]).await {
            Ok(()) | Err(lancedb::Error::TableNotFound { .. }) => Ok(()),
            Err(error) => Err(error.into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chunk(id: &str, doc: &str, ordinal: u32, embedding: Vec<f32>) -> ChunkRecord {
        ChunkRecord {
            id: id.into(),
            document_id: doc.into(),
            ordinal,
            text: format!("text of {id}"),
            embedding,
        }
    }

    #[tokio::test]
    async fn stores_searches_and_deletes_on_disk() {
        let dir = tempfile::tempdir().unwrap();
        let store = LanceStore::open(dir.path()).await.unwrap();
        store
            .upsert(
                "col-1",
                vec![
                    chunk("a1", "doc-a", 0, vec![1.0, 0.0, 0.0]),
                    chunk("b1", "doc-b", 0, vec![0.0, 1.0, 0.0]),
                ],
            )
            .await
            .unwrap();
        store
            .upsert("col-1", vec![chunk("a2", "doc-a", 1, vec![0.9, 0.1, 0.0])])
            .await
            .unwrap();

        let hits = store.search("col-1", &[1.0, 0.0, 0.0], 2).await.unwrap();
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0].chunk_id, "a1");
        assert!((hits[0].score - 1.0).abs() < 1e-4);
        assert_eq!(hits[1].document_id, "doc-a");

        store.delete_document("col-1", "doc-a").await.unwrap();
        let hits = store.search("col-1", &[1.0, 0.0, 0.0], 5).await.unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].chunk_id, "b1");

        store.delete_collection("col-1").await.unwrap();
        assert!(
            store
                .search("col-1", &[1.0, 0.0, 0.0], 5)
                .await
                .unwrap()
                .is_empty()
        );
        store.delete_collection("col-1").await.unwrap();
    }

    #[tokio::test]
    async fn rejects_unsafe_identifiers() {
        let dir = tempfile::tempdir().unwrap();
        let store = LanceStore::open(dir.path()).await.unwrap();
        let error = store.delete_document("col", "x' OR '1'='1").await;
        assert!(error.is_ok(), "missing table is not an error");
        store
            .upsert("col", vec![chunk("a", "d", 0, vec![1.0])])
            .await
            .unwrap();
        assert!(store.delete_document("col", "x' OR '1'='1").await.is_err());
    }
}
