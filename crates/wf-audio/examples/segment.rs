//! Binaire de test manuel : capture depuis le micro, segmente aux silences,
//! écrit chaque segment dans un WAV numéroté pour vérification à l'écoute (un
//! segment par phrase, aucun mot tronqué en début de segment).
//!
//! Usage : `cargo run --example segment -p wf-audio -- [secondes] [préfixe]`

use std::sync::mpsc::RecvTimeoutError;
use std::time::{Duration, Instant};

fn main() {
    wf_core::logging::init_logging();

    let mut args = std::env::args().skip(1);
    let seconds: u64 = args.next().and_then(|s| s.parse().ok()).unwrap_or(30);
    let prefix = args.next().unwrap_or_else(|| "segment".to_string());

    let config = wf_core::Config::load_or_init().unwrap_or_else(|err| {
        eprintln!("avertissement: config illisible ({err}), utilisation des défauts");
        wf_core::Config::default()
    });

    let capture = wf_audio::start_capture(config.audio.device.as_deref()).unwrap_or_else(|err| {
        eprintln!("erreur: {err}");
        std::process::exit(1);
    });
    println!(
        "Flux ouvert sur « {} » ({} Hz, {} canal/aux).",
        capture.device_name, capture.source_sample_rate, capture.source_channels
    );

    let mut segmenter = wf_audio::Segmenter::new(wf_audio::EnergyVad::new(), &config.audio.vad);

    println!(
        "Écoute pendant {seconds} s : parlez, faites des pauses d'au moins 1 s entre les phrases..."
    );
    let deadline = Instant::now() + Duration::from_secs(seconds);
    let mut segment_count = 0u32;

    while Instant::now() < deadline {
        let frame = match capture.frames.recv_timeout(Duration::from_millis(200)) {
            Ok(frame) => frame,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => break,
        };

        let Some(segment) = segmenter.push_frame(frame) else {
            continue;
        };

        segment_count += 1;
        let duration_s =
            segment.len() as f64 * wf_audio::FRAME_SIZE as f64 / wf_audio::SAMPLE_RATE as f64;
        let path = format!("{prefix}-{segment_count:02}.wav");
        match write_segment(&path, &segment) {
            Ok(()) => println!("Segment {segment_count} : {duration_s:.2} s -> {path}"),
            Err(err) => eprintln!("erreur d'écriture du segment {segment_count}: {err}"),
        }
    }

    println!("Terminé : {segment_count} segment(s) écrit(s).");
}

fn write_segment(path: &str, frames: &[wf_audio::Frame]) -> wf_audio::AudioResult<()> {
    let mut writer = wf_audio::WavFileWriter::create(path)?;
    for frame in frames {
        writer.write_frame(frame)?;
    }
    writer.finalize()
}
