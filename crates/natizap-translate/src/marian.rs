//! One translation model: a Marian network from OPUS-MT, its vocabulary
//! and the pieces its source side cuts text into, run on the CPU by
//! `candle`. What it writes is pieces of the vocabulary, joined back.

use std::collections::HashMap;
use std::path::Path;

use candle_core::{DType, Device, Tensor};
use candle_nn::VarBuilder;
use candle_transformers::models::marian::{Config, MTModel};

use crate::TranslateError;
use crate::pieces::{Piece, Pieces, join};

/// The most pieces a translated line runs to, past which the model is
/// stuck repeating itself.
const MOST_PIECES: usize = 512;

/// A model translating one way.
pub(crate) struct Marian {
    model: MTModel,
    config: Config,
    source: Pieces,
    ids: HashMap<String, u32>,
    pieces: Vec<String>,
    unknown: u32,
}

impl Marian {
    /// Loads the model whose files are in `dir`.
    pub(crate) fn load(dir: &Path) -> Result<Self, TranslateError> {
        let read = |name: &str| {
            let path = dir.join(name);
            std::fs::read(&path).map_err(|source| TranslateError::Io { path, source })
        };
        let broken = |what: &str| TranslateError::Model(format!("{}: {what}", dir.display()));
        let mut config: serde_json::Value = serde_json::from_slice(&read("config.json")?)
            .map_err(|error| broken(&error.to_string()))?;
        // Older models' settings leave out what was then always so.
        if let Some(settings) = config.as_object_mut() {
            settings
                .entry("share_encoder_decoder_embeddings")
                .or_insert(serde_json::Value::Bool(true));
        }
        let config: Config =
            serde_json::from_value(config).map_err(|error| broken(&error.to_string()))?;
        let ids: HashMap<String, u32> = serde_json::from_slice(&read("vocab.json")?)
            .map_err(|error| broken(&error.to_string()))?;
        let mut pieces = vec![String::new(); ids.values().max().map_or(0, |&id| id as usize + 1)];
        for (piece, &id) in &ids {
            pieces[id as usize].clone_from(piece);
        }
        let source = Pieces::parse(&read("source.spm")?).ok_or_else(|| broken("source.spm"))?;
        let unknown = *ids.get("<unk>").ok_or_else(|| broken("no <unk>"))?;
        // The English-to-Arabic model has no safetensors conversion on
        // Hugging Face; candle reads its PyTorch weights as they are.
        let weights = if dir.join("model.safetensors").is_file() {
            let tensors =
                candle_core::safetensors::load(dir.join("model.safetensors"), &Device::Cpu)
                    .map_err(|error| broken(&error.to_string()))?;
            VarBuilder::from_tensors(tensors, DType::F32, &Device::Cpu)
        } else {
            VarBuilder::from_pth(dir.join("pytorch_model.bin"), DType::F32, &Device::Cpu)
                .map_err(|error| broken(&error.to_string()))?
        };
        let model = MTModel::new(&config, weights).map_err(|error| broken(&error.to_string()))?;
        Ok(Self {
            model,
            config,
            source,
            ids,
            pieces,
            unknown,
        })
    }

    /// `line` translated, after the token `language` naming the language
    /// to translate into, for a model that translates into several.
    pub(crate) fn translate(
        &mut self,
        line: &str,
        language: Option<&str>,
    ) -> Result<String, TranslateError> {
        let mut input: Vec<u32> = language
            .and_then(|token| self.ids.get(token).copied())
            .into_iter()
            .collect();
        input.extend(self.source.cut(line).into_iter().map(|piece| match piece {
            Piece::Known(piece) => self.ids.get(piece).copied().unwrap_or(self.unknown),
            Piece::Unknown => self.unknown,
        }));
        input.push(self.config.eos_token_id);
        let translated = self.generate(&input);
        self.model.reset_kv_cache();
        let output = translated.map_err(|error| TranslateError::Model(error.to_string()))?;
        let pieces = output
            .iter()
            .filter(|&&id| {
                id != self.config.eos_token_id
                    && id != self.config.pad_token_id
                    && id != self.unknown
            })
            .filter_map(|&id| self.pieces.get(id as usize).map(String::as_str));
        Ok(join(pieces))
    }

    /// The pieces' ids the model writes for `input`, one at a time, each
    /// the likeliest.
    fn generate(&mut self, input: &[u32]) -> candle_core::Result<Vec<u32>> {
        let device = Device::Cpu;
        let encoded = self
            .model
            .encoder()
            .forward(&Tensor::new(input, &device)?.unsqueeze(0)?, 0)?;
        let mut written = vec![self.config.decoder_start_token_id];
        let most = MOST_PIECES.min(input.len() * 3 + 10);
        for step in 0..most {
            // After the first step the decoder remembers what came before.
            let from = if step == 0 { 0 } else { written.len() - 1 };
            let next = Tensor::new(&written[from..], &device)?.unsqueeze(0)?;
            let logits = self.model.decode(&next, &encoded, from)?.squeeze(0)?;
            let mut last: Vec<f32> = logits.get(logits.dim(0)? - 1)?.to_vec1()?;
            // Padding is never written, as the model's settings ask.
            if let Some(pad) = last.get_mut(self.config.pad_token_id as usize) {
                *pad = f32::NEG_INFINITY;
            }
            let token = last
                .iter()
                .enumerate()
                .max_by(|a, b| a.1.total_cmp(b.1))
                .map_or(self.config.eos_token_id, |(id, _)| {
                    u32::try_from(id).unwrap_or(self.config.eos_token_id)
                });
            if token == self.config.eos_token_id || token == self.config.forced_eos_token_id {
                break;
            }
            written.push(token);
        }
        Ok(written.split_off(1))
    }
}
