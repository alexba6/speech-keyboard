//! Binaire de test manuel : enregistre depuis le périphérique configuré (ou
//! celui par défaut) et écrit un WAV pour vérification à l'écoute.
//!
//! Usage : `cargo run --example record -p wf-audio -- [secondes] [sortie.wav]`

use std::sync::mpsc::RecvTimeoutError;
use std::time::{Duration, Instant};

fn main() {
    wf_core::logging::init_logging();

    let mut args = std::env::args().skip(1);
    let seconds: u64 = args.next().and_then(|s| s.parse().ok()).unwrap_or(10);
    let out_path = args.next().unwrap_or_else(|| "capture.wav".to_string());

    let config = wf_core::Config::load_or_init().unwrap_or_else(|err| {
        eprintln!("avertissement: config illisible ({err}), utilisation des défauts");
        wf_core::Config::default()
    });

    println!("Périphériques d'entrée disponibles :");
    match wf_audio::list_input_devices() {
        Ok(devices) => {
            for device in devices {
                let marker = if device.is_default { " (défaut)" } else { "" };
                println!("  - {}{marker}", device.name);
            }
        }
        Err(err) => eprintln!("avertissement: énumération des périphériques impossible ({err})"),
    }

    let device_from_config = config.audio.device.as_deref();
    println!(
        "Ouverture du flux ({})...",
        device_from_config.unwrap_or("périphérique par défaut")
    );
    let capture = wf_audio::start_capture(device_from_config).unwrap_or_else(|err| {
        eprintln!("erreur: {err}");
        std::process::exit(1);
    });
    println!(
        "Flux ouvert sur « {} » ({} Hz, {} canal/aux).",
        capture.device_name, capture.source_sample_rate, capture.source_channels
    );

    let mut writer = wf_audio::WavFileWriter::create(&out_path).unwrap_or_else(|err| {
        eprintln!("erreur: {err}");
        std::process::exit(1);
    });

    println!("Enregistrement de {seconds} s, parlez...");
    let deadline = Instant::now() + Duration::from_secs(seconds);
    let mut frame_count = 0u64;
    while Instant::now() < deadline {
        match capture.frames.recv_timeout(Duration::from_millis(200)) {
            Ok(frame) => {
                frame_count += 1;
                if let Err(err) = writer.write_frame(&frame) {
                    eprintln!("erreur d'écriture WAV: {err}");
                    break;
                }
            }
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }

    if let Err(err) = writer.finalize() {
        eprintln!("erreur: {err}");
        std::process::exit(1);
    }

    let recorded_seconds =
        (frame_count as f64 * wf_audio::FRAME_SIZE as f64) / wf_audio::SAMPLE_RATE as f64;
    println!("Écrit {recorded_seconds:.1} s dans {out_path}");
}
