use std::fs::File;
use std::io::BufWriter;
use std::path::{Path, PathBuf};

use hound::{SampleFormat, WavSpec, WavWriter};

use crate::error::{AudioError, AudioResult};
use crate::resample::SAMPLE_RATE;

/// Écrit un flux mono 16 kHz en WAV PCM 16 bits. Sert aux exemples de
/// vérification manuelle et à la persistance des sessions.
pub struct WavFileWriter {
    path: PathBuf,
    writer: WavWriter<BufWriter<File>>,
}

impl WavFileWriter {
    pub fn create(path: impl AsRef<Path>) -> AudioResult<Self> {
        let path = path.as_ref().to_path_buf();
        let spec = WavSpec {
            channels: 1,
            sample_rate: SAMPLE_RATE,
            bits_per_sample: 16,
            sample_format: SampleFormat::Int,
        };
        let writer = WavWriter::create(&path, spec).map_err(|source| AudioError::Wav {
            path: path.clone(),
            source,
        })?;
        wf_core::paths::restrict_file(&path).map_err(|source| AudioError::Wav {
            path: path.clone(),
            source: source.into(),
        })?;
        Ok(Self { path, writer })
    }

    /// Écrit une trame d'échantillons `f32` dans `[-1.0, 1.0]`, quantifiée en
    /// PCM 16 bits signé.
    pub fn write_frame(&mut self, frame: &[f32]) -> AudioResult<()> {
        for &sample in frame {
            let quantized = (sample.clamp(-1.0, 1.0) * i16::MAX as f32) as i16;
            self.writer
                .write_sample(quantized)
                .map_err(|source| AudioError::Wav {
                    path: self.path.clone(),
                    source,
                })?;
        }
        Ok(())
    }

    pub fn finalize(self) -> AudioResult<()> {
        let path = self.path.clone();
        self.writer
            .finalize()
            .map_err(|source| AudioError::Wav { path, source })
    }
}
