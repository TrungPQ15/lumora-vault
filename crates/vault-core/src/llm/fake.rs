//! A deterministic model for tests and offline demos.

use std::sync::Mutex;

use async_trait::async_trait;

use super::{ChatRequest, LanguageModel, ModelInfo, Role, TokenSink};
use crate::error::Result;

/// Number of dimensions produced by [`FakeModel::embed`].
pub const FAKE_DIMENSIONS: usize = 64;

/// A language model that needs no runtime.
///
/// Embeddings are a normalised bag of hashed words, so texts that share words
/// are close. Chat answers echo the request's last user message and cite
/// source `[1]`, streamed word by word. Every chat request is recorded.
#[derive(Debug, Default)]
pub struct FakeModel {
    requests: Mutex<Vec<ChatRequest>>,
}

impl FakeModel {
    pub fn new() -> Self {
        Self::default()
    }

    /// Chat requests received so far.
    pub fn requests(&self) -> Vec<ChatRequest> {
        self.requests.lock().map(|r| r.clone()).unwrap_or_default()
    }
}

/// Hash a word into a bucket (FNV-1a), stable across platforms and runs.
fn bucket(word: &str) -> usize {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in word.bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    (hash % FAKE_DIMENSIONS as u64) as usize
}

/// The fake embedding of `text`.
pub fn fake_embedding(text: &str) -> Vec<f32> {
    let mut vector = vec![0.0_f32; FAKE_DIMENSIONS];
    for word in text
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
    {
        vector[bucket(&word.to_lowercase())] += 1.0;
    }
    let norm = vector.iter().map(|v| v * v).sum::<f32>().sqrt();
    if norm > 0.0 {
        vector.iter_mut().for_each(|v| *v /= norm);
    } else {
        vector[0] = 1.0;
    }
    vector
}

#[async_trait]
impl LanguageModel for FakeModel {
    async fn embed(&self, _model: &str, inputs: &[String]) -> Result<Vec<Vec<f32>>> {
        Ok(inputs.iter().map(|t| fake_embedding(t)).collect())
    }

    async fn chat(&self, request: ChatRequest, on_token: TokenSink<'_>) -> Result<String> {
        let last_user = request
            .messages
            .iter()
            .rev()
            .find(|m| m.role == Role::User)
            .map(|m| m.content.lines().next().unwrap_or_default().to_owned())
            .unwrap_or_default();
        if let Ok(mut requests) = self.requests.lock() {
            requests.push(request);
        }
        let answer = format!("Answer to: {last_user} [1]");
        for (index, word) in answer.split(' ').enumerate() {
            if index > 0 {
                on_token(" ");
            }
            on_token(word);
        }
        Ok(answer)
    }

    async fn list_models(&self) -> Result<Vec<ModelInfo>> {
        Ok(vec![
            ModelInfo {
                name: "fake-chat".into(),
                size: 0,
                family: Some("fake".into()),
                parameter_size: None,
                embedding: false,
            },
            ModelInfo {
                name: "fake-embed".into(),
                size: 0,
                family: Some("fake".into()),
                parameter_size: None,
                embedding: true,
            },
        ])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cosine(a: &[f32], b: &[f32]) -> f32 {
        a.iter().zip(b).map(|(x, y)| x * y).sum()
    }

    #[test]
    fn similar_texts_are_closer_than_unrelated_ones() {
        let invoice = fake_embedding("invoice payment due date");
        let payment = fake_embedding("when is the payment due");
        let weather = fake_embedding("sunny weather tomorrow afternoon");
        assert!(cosine(&invoice, &payment) > cosine(&invoice, &weather));
    }

    #[test]
    fn embeddings_are_normalised() {
        let v = fake_embedding("hello world");
        let norm: f32 = v.iter().map(|x| x * x).sum::<f32>().sqrt();
        assert!((norm - 1.0).abs() < 1e-5);
        assert_eq!(fake_embedding("").len(), FAKE_DIMENSIONS);
    }
}
