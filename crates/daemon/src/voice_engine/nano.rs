//! Cohere Transcribe 2 Nano through transcribe.cpp (feature `voice-nano`).
//! Only `transcribe_cpp` and `tracing` here, so a throwaway crate can compile
//! this file alone against the pinned crate.

use std::path::Path;

/// The GGUF file at `file`, on the best device this build has (Metal on a
/// Mac with the crate's default feature, else the CPU), and a session using
/// `threads` CPU threads for what runs there.
pub fn load(file: &Path, threads: i32) -> Result<transcribe_cpp::Session, String> {
    let model = transcribe_cpp::Model::load(file).map_err(|e| format!("loading the speech model: {e}"))?;
    tracing::debug!("voice: transcribe.cpp on {}", model.backend());
    model
        .session_with(&transcribe_cpp::SessionOptions {
            n_threads: threads,
            ..Default::default()
        })
        .map_err(|e| format!("loading the speech model: {e}"))
}

/// The text of 16 kHz mono `samples`, and the language detected. Audio over
/// 35 s is cut into pieces by the crate itself.
pub fn run(session: &mut transcribe_cpp::Session, samples: &[f32]) -> Result<(String, Option<String>), String> {
    let opts = transcribe_cpp::RunOptions {
        // Detected, as Parakeet does.
        language: None,
        timestamps: transcribe_cpp::TimestampKind::None,
        ..Default::default()
    };
    let r = session.run(samples, &opts).map_err(|e| e.to_string())?;
    Ok((r.text.trim().to_string(), r.language))
}
