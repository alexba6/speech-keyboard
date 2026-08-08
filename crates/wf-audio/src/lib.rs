//! Capture micro (`cpal`), downmix mono, resampling 16 kHz, découpage en trames
//! de 30 ms, VAD par énergie et segmentation aux silences. L'écriture WAV de
//! session consomme les [`Frame`] et segments produits ici.

mod capture;
mod devices;
mod error;
mod framer;
mod resample;
mod segmenter;
mod vad;
mod wav;

pub use capture::{start_capture, Capture};
pub use devices::{list_input_devices, InputDevice};
pub use error::{AudioError, AudioResult};
pub use framer::{Frame, FRAME_SIZE};
pub use resample::SAMPLE_RATE;
pub use segmenter::Segmenter;
pub use vad::{EnergyVad, Vad};
pub use wav::WavFileWriter;
