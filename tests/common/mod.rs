use eling::core::error::Result;
use eling::http::embedder::Embedder;

pub struct KeywordEmbedder {
    model: &'static str,
    buckets: [&'static [&'static str]; 4],
}

impl KeywordEmbedder {
    pub const fn new(model: &'static str, buckets: [&'static [&'static str]; 4]) -> Self {
        Self { model, buckets }
    }

    pub fn encode(&self, text: &str) -> Vec<f32> {
        let lower = text.to_lowercase();
        let mut vec = vec![0.01_f32; 4];
        for (idx, keywords) in self.buckets.iter().enumerate() {
            if keywords.iter().any(|kw| lower.contains(kw)) {
                vec[idx] = 1.0;
            }
        }
        vec
    }
}

impl Embedder for KeywordEmbedder {
    fn model_name(&self) -> &str {
        self.model
    }

    fn embed_query(&self, text: &str) -> Result<Option<Vec<f32>>> {
        Ok(Some(self.encode(text)))
    }

    fn embed_documents(&self, texts: &[String]) -> Result<Vec<Option<Vec<f32>>>> {
        Ok(texts.iter().map(|t| Some(self.encode(t))).collect())
    }
}
