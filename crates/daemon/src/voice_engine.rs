//! The native engines behind `svc::voice`, compiled only with the `voice`
//! feature. Reading aloud is a separate process, see `svc::voice`.
//!
//! One recogniser, two engines, chosen by the catalog entry's `engine`:
//!
//! * **sherpa-onnx** (statically linked through `sherpa-rs`) runs Parakeet
//!   TDT, a NeMo transducer (`model_type = "nemo_transducer"`). The default.
//! * **transcribe.cpp** (the `transcribe-cpp` crate, feature `voice-nano`)
//!   runs Cohere Transcribe 2 Nano from one GGUF file: Metal on a Mac, the
//!   CPU elsewhere. Audio over 35 s is cut into pieces by the crate itself.
//!
//! Both detect the language themselves and take 16 kHz mono f32.

use sbxw_core::voice::{Engine, Model};
use std::path::Path;
use std::time::Instant;

pub struct Stt {
    /// Which model, for the log lines that tell the engines apart.
    id: &'static str,
    inner: Inner,
}

enum Inner {
    Sherpa(sherpa_rs::transducer::TransducerRecognizer),
    #[cfg(feature = "voice-nano")]
    Nano(transcribe_cpp::Session),
}

/// CPU threads, as many as there are cores up to 4.
fn threads() -> i32 {
    std::thread::available_parallelism().map(|n| n.get().min(4)).unwrap_or(2) as i32
}

impl Stt {
    pub fn load(m: &'static Model, dir: &Path) -> Result<Self, String> {
        sbxw_core::voice::engine_built(m, cfg!(feature = "voice-nano"))?;
        let t = Instant::now();
        let inner = match m.engine {
            Engine::Sherpa => Inner::Sherpa(load_sherpa(dir)?),
            #[cfg(feature = "voice-nano")]
            Engine::TranscribeCpp => Inner::Nano(load_nano(m, dir)?),
            _ => return Err(format!("'{}' is not a speech recognition model", m.id)),
        };
        tracing::info!("voice: speech model loaded in {} ms ({})", t.elapsed().as_millis(), m.id);
        Ok(Stt { id: m.id, inner })
    }

    pub fn transcribe(&mut self, samples: &[f32]) -> String {
        let t = Instant::now();
        // With the language Nano detected, for the log: Parakeet does not say.
        let (text, lang): (String, Option<String>) = match &mut self.inner {
            Inner::Sherpa(r) => (r.transcribe(crate::svc::voice::SAMPLE_RATE, samples), None),
            #[cfg(feature = "voice-nano")]
            Inner::Nano(s) => {
                let opts = transcribe_cpp::RunOptions {
                    // Detected, as Parakeet does.
                    language: None,
                    timestamps: transcribe_cpp::TimestampKind::None,
                    ..Default::default()
                };
                match s.run(samples, &opts) {
                    Ok(r) => (r.text.trim().to_string(), r.language),
                    Err(e) => {
                        tracing::warn!("voice: transcription failed ({}): {e}", self.id);
                        (String::new(), None)
                    }
                }
            }
        };
        // Lengths, times and the language only: never the words.
        tracing::info!(
            "voice: transcribed {} ms of audio in {} ms ({}{})",
            samples.len() as u64 * 1000 / crate::svc::voice::SAMPLE_RATE as u64,
            t.elapsed().as_millis(),
            self.id,
            lang.map(|l| format!(", language {l}")).unwrap_or_default()
        );
        text
    }
}

fn load_sherpa(dir: &Path) -> Result<sherpa_rs::transducer::TransducerRecognizer, String> {
    let p = |f: &str| dir.join(f).to_string_lossy().into_owned();
    let cfg = sherpa_rs::transducer::TransducerConfig {
        encoder: p("encoder.int8.onnx"),
        decoder: p("decoder.int8.onnx"),
        joiner: p("joiner.int8.onnx"),
        tokens: p("tokens.txt"),
        model_type: "nemo_transducer".into(),
        num_threads: threads(),
        sample_rate: crate::svc::voice::SAMPLE_RATE as i32,
        feature_dim: 128,
        decoding_method: "greedy_search".into(),
        ..Default::default()
    };
    sherpa_rs::transducer::TransducerRecognizer::new(cfg).map_err(|e| format!("loading the speech model: {e}"))
}

/// The entry's one GGUF file, on the best device this build has (Metal on a
/// Mac with the crate's default feature, else the CPU), and a session using
/// up to 4 CPU threads for what runs there.
#[cfg(feature = "voice-nano")]
fn load_nano(m: &Model, dir: &Path) -> Result<transcribe_cpp::Session, String> {
    let file = m.include.first().ok_or_else(|| format!("'{}' names no file", m.id))?;
    let model = transcribe_cpp::Model::load(dir.join(file)).map_err(|e| format!("loading the speech model: {e}"))?;
    tracing::debug!("voice: {} on {}", m.id, model.backend());
    model
        .session_with(&transcribe_cpp::SessionOptions {
            n_threads: threads(),
            ..Default::default()
        })
        .map_err(|e| format!("loading the speech model: {e}"))
}
