use crate::framer::{Frame, FRAME_SIZE};

/// Vad — synchrone. Verdict binaire par trame de 30 ms. Le lissage temporel
/// n'est pas sa responsabilité mais celle du [`crate::segmenter::Segmenter`].
pub trait Vad {
    fn is_speech(&mut self, frame: &Frame) -> bool;
}

/// Ratio minimal entre l'énergie d'une trame et le plancher de bruit pour
/// qu'elle soit classée comme parole.
const THRESHOLD_RATIO: f32 = 2.5;

/// Seuil absolu plancher, pour éviter l'hypersensibilité dans une pièce très
/// silencieuse où `noise_floor` approcherait 0.
const MIN_THRESHOLD: f32 = 0.01;

/// Vitesse de descente du plancher de bruit (moyenne mobile exponentielle).
const ADAPTATION_RATE: f32 = 0.05;

/// VAD par énergie RMS avec plancher de bruit adaptatif. **L'adaptation ne se
/// fait que vers le bas** : sans cette contrainte, une parole soutenue finirait
/// par faire monter le plancher jusqu'à couper la voix. Un VAD neuronal
/// (Silero/ONNX) pourrait le remplacer derrière le même trait.
pub struct EnergyVad {
    noise_floor: f32,
    initialized: bool,
}

impl EnergyVad {
    pub fn new() -> Self {
        Self {
            noise_floor: 0.0,
            initialized: false,
        }
    }

    fn threshold(&self) -> f32 {
        (self.noise_floor * THRESHOLD_RATIO).max(MIN_THRESHOLD)
    }
}

impl Default for EnergyVad {
    fn default() -> Self {
        Self::new()
    }
}

impl Vad for EnergyVad {
    fn is_speech(&mut self, frame: &Frame) -> bool {
        let energy = rms(frame);

        if !self.initialized {
            // Amorce : la première trame fixe le plancher initial.
            self.noise_floor = energy;
            self.initialized = true;
            return energy > self.threshold();
        }

        let is_speech = energy > self.threshold();
        if !is_speech && energy < self.noise_floor {
            self.noise_floor += (energy - self.noise_floor) * ADAPTATION_RATE;
        }
        is_speech
    }
}

fn rms(frame: &Frame) -> f32 {
    let sum_sq: f32 = frame.iter().map(|&s| s * s).sum();
    (sum_sq / FRAME_SIZE as f32).sqrt()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn silent_frame() -> Frame {
        [0.0; FRAME_SIZE]
    }

    fn loud_frame(amplitude: f32) -> Frame {
        let mut frame = [0.0; FRAME_SIZE];
        for (i, sample) in frame.iter_mut().enumerate() {
            // Un signal simple, non nul en RMS (une sinusoïde plutôt qu'une
            // valeur constante, plus représentative d'un vrai signal audio).
            *sample = amplitude * ((i as f32) * 0.3).sin();
        }
        frame
    }

    #[test]
    fn silence_is_never_classified_as_speech_once_the_floor_settles() {
        let mut vad = EnergyVad::new();
        for _ in 0..50 {
            assert!(!vad.is_speech(&silent_frame()));
        }
    }

    #[test]
    fn a_loud_frame_after_silence_is_classified_as_speech() {
        let mut vad = EnergyVad::new();
        for _ in 0..20 {
            vad.is_speech(&silent_frame());
        }
        assert!(vad.is_speech(&loud_frame(0.2)));
    }

    #[test]
    fn sustained_loud_speech_never_raises_the_floor_enough_to_stop_detecting_it() {
        let mut vad = EnergyVad::new();
        for _ in 0..20 {
            vad.is_speech(&silent_frame());
        }
        // Une parole soutenue ne doit jamais faire monter le plancher de bruit
        // au point de ne plus être détectée.
        for _ in 0..300 {
            assert!(vad.is_speech(&loud_frame(0.2)));
        }
    }

    #[test]
    fn noise_floor_adapts_downward_to_a_quieter_room() {
        // Un son juste sous le seuil initial (plancher amorcé à 0.02 * 2.5).
        let probe = loud_frame(0.016);

        // Sans période de silence, ce son reste sous le seuil.
        let mut baseline = EnergyVad::new();
        for _ in 0..10 {
            baseline.is_speech(&loud_frame(0.02));
        }
        assert!(!baseline.is_speech(&probe));

        // Après une période de silence, le plancher descend et le même son
        // est maintenant détecté comme parole.
        let mut adapted = EnergyVad::new();
        for _ in 0..10 {
            adapted.is_speech(&loud_frame(0.02));
        }
        for _ in 0..200 {
            adapted.is_speech(&silent_frame());
        }
        assert!(adapted.is_speech(&probe));
    }
}
