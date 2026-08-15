use std::sync::mpsc::{self, Receiver, SyncSender, TrySendError};

use cpal::traits::{DeviceTrait, StreamTrait};
use cpal::{FromSample, InputCallbackInfo, Sample, SampleFormat};
use tracing::{error, warn};

use crate::devices::resolve_device;
use crate::error::{AudioError, AudioResult};
use crate::framer::Framer;
use crate::resample::LinearResampler;

pub use crate::framer::Frame;

/// Capacité du canal borné entre le thread temps réel de `cpal` et le
/// consommateur (~1,9 s de trames de 30 ms). Volontairement petite : en cas de
/// retard du consommateur, on préfère perdre des trames plutôt que bloquer le
/// callback audio.
const CHANNEL_CAPACITY: usize = 64;

/// Flux de capture ouvert : micro → mono 16 kHz → trames de 480 échantillons.
///
/// **Garder cette valeur en vie** tant que la capture doit continuer : la
/// laisser tomber (`Drop`) arrête le flux `cpal` sous-jacent. La poignée doit
/// donc vivre aussi longtemps que la tâche de session.
pub struct Capture {
    _stream: cpal::Stream,
    pub frames: Receiver<Frame>,
    pub device_name: String,
    pub source_sample_rate: u32,
    pub source_channels: u16,
}

/// Ouvre le flux d'entrée (périphérique nommé, ou celui par défaut du
/// système si `device_name` est `None`) avec sa configuration native, et
/// démarre la conversion vers mono 16 kHz / trames de 30 ms.
pub fn start_capture(device_name: Option<&str>) -> AudioResult<Capture> {
    let device = resolve_device(device_name)?;
    let description_name = device
        .description()
        .map(|d| d.name().to_string())
        .unwrap_or_else(|_| "périphérique inconnu".to_string());

    let supported_config = device.default_input_config().map_err(AudioError::Cpal)?;
    let sample_format = supported_config.sample_format();
    let channels = supported_config.channels();
    let source_sample_rate = supported_config.sample_rate();
    let stream_config: cpal::StreamConfig = supported_config.into();

    let (tx, rx) = mpsc::sync_channel::<Frame>(CHANNEL_CAPACITY);

    let stream = build_stream(
        &device,
        &stream_config,
        sample_format,
        channels,
        source_sample_rate,
        tx,
    )?;
    stream.play().map_err(AudioError::Cpal)?;

    Ok(Capture {
        _stream: stream,
        frames: rx,
        device_name: description_name,
        source_sample_rate,
        source_channels: channels,
    })
}

/// État du pipeline downmix → resampling → framing → envoi, vivant dans le
/// callback temps réel. Aucun champ n'alloue après construction.
struct CapturePipeline {
    channels: u16,
    resampler: LinearResampler,
    framer: Framer,
    tx: SyncSender<Frame>,
    dropped_frames: u64,
}

impl CapturePipeline {
    fn new(channels: u16, source_sample_rate: u32, tx: SyncSender<Frame>) -> Self {
        Self {
            channels,
            resampler: LinearResampler::new(source_sample_rate),
            framer: Framer::new(),
            tx,
            dropped_frames: 0,
        }
    }

    /// Downmixe une trame interleaved (un échantillon par canal) en mono, la
    /// pousse dans le resampler puis le framer, et envoie toute trame de 30 ms
    /// close vers le canal borné via un envoi **non bloquant**.
    fn process_interleaved<T>(&mut self, data: &[T])
    where
        T: Sample,
        f32: FromSample<T>,
    {
        let channels = self.channels as usize;
        for channel_frame in data.chunks_exact(channels) {
            let mono = channel_frame
                .iter()
                .map(|&s| f32::from_sample(s))
                .sum::<f32>()
                / channels as f32;
            self.process_mono_sample(mono);
        }
    }

    fn process_mono_sample(&mut self, mono: f32) {
        let framer = &mut self.framer;
        let tx = &self.tx;
        let dropped_frames = &mut self.dropped_frames;

        self.resampler.push(mono, |resampled| {
            let Some(frame) = framer.push(resampled) else {
                return;
            };
            match tx.try_send(frame) {
                Ok(()) => {}
                Err(TrySendError::Full(_)) => {
                    *dropped_frames += 1;
                    // Le consommateur est en retard : on perd la trame plutôt
                    // que de bloquer le thread temps réel. Journalisé en
                    // puissances de deux pour éviter de saturer les logs.
                    if dropped_frames.is_power_of_two() {
                        warn!(
                            dropped_frames = *dropped_frames,
                            "trame audio perdue : le consommateur est en retard"
                        );
                    }
                }
                Err(TrySendError::Disconnected(_)) => {}
            }
        });
    }
}

fn build_stream(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    sample_format: SampleFormat,
    channels: u16,
    source_sample_rate: u32,
    tx: SyncSender<Frame>,
) -> AudioResult<cpal::Stream> {
    let err_fn = |err: cpal::Error| error!(error = %err, "erreur sur le flux audio d'entrée");

    macro_rules! build_typed_stream {
        ($sample_ty:ty) => {{
            let mut pipeline = CapturePipeline::new(channels, source_sample_rate, tx);
            device.build_input_stream(
                *config,
                move |data: &[$sample_ty], _: &InputCallbackInfo| {
                    pipeline.process_interleaved(data);
                },
                err_fn,
                None,
            )
        }};
    }

    let stream = match sample_format {
        SampleFormat::F32 => build_typed_stream!(f32),
        SampleFormat::I8 => build_typed_stream!(i8),
        SampleFormat::I16 => build_typed_stream!(i16),
        SampleFormat::I32 => build_typed_stream!(i32),
        SampleFormat::U8 => build_typed_stream!(u8),
        SampleFormat::U16 => build_typed_stream!(u16),
        SampleFormat::U32 => build_typed_stream!(u32),
        other => return Err(AudioError::UnsupportedSampleFormat(other)),
    }
    .map_err(AudioError::Cpal)?;

    Ok(stream)
}
