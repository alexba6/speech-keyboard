/// Fréquence d'échantillonnage cible de tout le pipeline (Whisper attend du 16
/// kHz mono).
pub const SAMPLE_RATE: u32 = 16_000;

/// Resampler linéaire mono à état minimal, sans allocation : appelé depuis le
/// thread temps réel de `cpal`. On ne passera à `rubato` que si l'aliasing
/// s'avère audible sur un micro 48 kHz.
///
/// Algorithme standard : on maintient la position temporelle (en unité
/// d'échantillons source) du prochain échantillon de sortie dû, et on
/// interpole linéairement entre les deux derniers échantillons source reçus
/// chaque fois que cette position est atteinte.
pub struct LinearResampler {
    /// Nombre d'échantillons source par échantillon de sortie (> 1 en sous-échantillonnage).
    step: f64,
    next_output_time: f64,
    input_index: i64,
    prev: f32,
    curr: f32,
    have_sample: bool,
}

impl LinearResampler {
    pub fn new(source_rate: u32) -> Self {
        Self {
            step: source_rate as f64 / SAMPLE_RATE as f64,
            next_output_time: 0.0,
            input_index: -1,
            prev: 0.0,
            curr: 0.0,
            have_sample: false,
        }
    }

    /// Pousse un échantillon mono à la fréquence source ; `emit` est appelé
    /// pour chaque échantillon produit à [`SAMPLE_RATE`] (zéro, une ou
    /// plusieurs fois selon le ratio de fréquences).
    pub fn push(&mut self, sample: f32, mut emit: impl FnMut(f32)) {
        self.prev = self.curr;
        self.curr = sample;
        self.input_index += 1;

        if !self.have_sample {
            self.have_sample = true;
            return;
        }

        while self.next_output_time < self.input_index as f64 {
            let frac = (self.next_output_time - (self.input_index as f64 - 1.0)) as f32;
            emit(self.prev + (self.curr - self.prev) * frac);
            self.next_output_time += self.step;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identity_resampling_preserves_sample_count_and_values() {
        let mut resampler = LinearResampler::new(SAMPLE_RATE);
        let input: Vec<f32> = (0..1000).map(|i| (i as f32) * 0.001).collect();
        let mut output = Vec::new();
        for &sample in &input {
            resampler.push(sample, |s| output.push(s));
        }
        // Un échantillon de latence (interpolation entre prev et curr) : la
        // sortie est le flux d'entrée décalé d'une position.
        assert_eq!(output.len(), input.len() - 1);
        for (a, b) in output.iter().zip(input.iter()) {
            assert!((a - b).abs() < 1e-6);
        }
    }

    #[test]
    fn downsampling_48k_to_16k_produces_one_third_the_samples() {
        let mut resampler = LinearResampler::new(48_000);
        let input_len = 48_000; // 1 seconde à 48 kHz
        let mut output_count = 0;
        for i in 0..input_len {
            let sample = (i as f32 * 0.01).sin();
            resampler.push(sample, |_| output_count += 1);
        }
        // ~16 000 échantillons pour 1 s de source à 48 kHz, à un ou deux
        // échantillons près selon l'alignement de la fenêtre.
        assert!(
            (output_count as i64 - SAMPLE_RATE as i64).abs() <= 2,
            "attendu ~{} échantillons, obtenu {output_count}",
            SAMPLE_RATE
        );
    }

    #[test]
    fn upsampling_8k_to_16k_doubles_the_samples() {
        let mut resampler = LinearResampler::new(8_000);
        let input_len = 8_000;
        let mut output_count = 0;
        for i in 0..input_len {
            resampler.push((i as f32).sin(), |_| output_count += 1);
        }
        assert!((output_count as i64 - 16_000).abs() <= 2);
    }
}
