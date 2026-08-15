//! Binaire de test manuel : un fichier WAV (mono 16 kHz, PCM 16 bits, comme
//! produit par `wf-audio`) en entrée, la transcription en sortie.
//!
//! Usage : `cargo run --example transcribe -p wf-stt -- fichier.wav`

use std::time::Instant;

#[tokio::main]
async fn main() {
    wf_core::logging::init_logging();

    let path = std::env::args().nth(1).unwrap_or_else(|| {
        eprintln!("usage: transcribe <fichier.wav>");
        std::process::exit(2);
    });

    let config = wf_core::Config::load_or_init().unwrap_or_else(|err| {
        eprintln!("avertissement: config illisible ({err}), utilisation des défauts");
        wf_core::Config::default()
    });

    let pcm = read_wav_as_pcm(&path).unwrap_or_else(|err| {
        eprintln!("erreur: {err}");
        std::process::exit(1);
    });

    let engine = wf_stt::build_engine(&config.stt).unwrap_or_else(|err| {
        eprintln!("erreur: {err}");
        std::process::exit(1);
    });
    println!("Moteur : {}", engine.name());

    let warmup_started = Instant::now();
    if let Err(err) = engine.warmup().await {
        eprintln!("erreur au warmup: {err}");
        std::process::exit(1);
    }
    println!(
        "Warmup effectué en {:.2} s",
        warmup_started.elapsed().as_secs_f64()
    );

    let started = Instant::now();
    match engine.transcribe(&pcm, &config.language).await {
        Ok(text) => {
            println!("Transcription ({:.2} s) :", started.elapsed().as_secs_f64());
            println!("{text}");
        }
        Err(err) => {
            eprintln!("erreur de transcription: {err}");
            std::process::exit(1);
        }
    }
}

fn read_wav_as_pcm(path: &str) -> Result<Vec<f32>, String> {
    let mut reader =
        hound::WavReader::open(path).map_err(|err| format!("lecture de {path}: {err}"))?;
    let spec = reader.spec();
    if spec.sample_rate != 16_000 || spec.channels != 1 {
        eprintln!(
            "avertissement: {path} est en {} Hz / {} canal/aux, le contrat SttEngine attend 16 kHz mono \
             (fichier produit hors de wf-audio ?)",
            spec.sample_rate, spec.channels
        );
    }

    let samples: Result<Vec<f32>, _> = match spec.sample_format {
        hound::SampleFormat::Int => reader
            .samples::<i16>()
            .map(|s| s.map(|s| s as f32 / i16::MAX as f32))
            .collect(),
        hound::SampleFormat::Float => reader.samples::<f32>().collect(),
    };
    samples.map_err(|err| format!("lecture des échantillons de {path}: {err}"))
}
