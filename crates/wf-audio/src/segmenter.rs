use std::collections::VecDeque;

use wf_core::config::VadConfig;

use crate::framer::{Frame, FRAME_SIZE};
use crate::resample::SAMPLE_RATE;
use crate::vad::Vad;

enum State {
    Idle,
    Speaking {
        frames: Vec<Frame>,
        silence_run: usize,
    },
}

/// Segmenteur : machine à états parole/silence avec pré-tampon glissant. Le VAD
/// ne rend qu'un verdict binaire par trame ; c'est ici que se fait le lissage
/// temporel (attendre `silence_ms` avant de refermer un segment, plutôt que de
/// couper au premier silence isolé) et la protection contre les mots tronqués
/// en début de segment (`pre_buffer_ms`).
pub struct Segmenter<V: Vad> {
    vad: V,
    /// Fenêtre glissante des dernières trames reçues, alimentée en permanence
    /// quel que soit l'état : au déclenchement d'un segment, son contenu est
    /// utilisé comme préfixe (sans lui, la première syllabe est
    /// systématiquement mangée, le VAD ne déclenchant qu'une fois la parole
    /// déjà commencée).
    pre_buffer: VecDeque<Frame>,
    pre_buffer_capacity: usize,
    silence_frames_to_close: usize,
    max_segment_frames: usize,
    min_segment_frames: usize,
    state: State,
}

impl<V: Vad> Segmenter<V> {
    pub fn new(vad: V, config: &VadConfig) -> Self {
        let frame_duration_ms = FRAME_SIZE as f32 / SAMPLE_RATE as f32 * 1000.0;
        let pre_buffer_capacity = ms_to_frames(config.pre_buffer_ms, frame_duration_ms);
        Self {
            vad,
            pre_buffer: VecDeque::with_capacity(pre_buffer_capacity),
            pre_buffer_capacity,
            silence_frames_to_close: ms_to_frames(config.silence_ms, frame_duration_ms),
            max_segment_frames: ms_to_frames(config.max_segment_ms, frame_duration_ms),
            min_segment_frames: ms_to_frames(config.min_segment_ms, frame_duration_ms),
            state: State::Idle,
        }
    }

    /// Traite une trame de 30 ms. Rend `Some(segment)` quand un segment vient
    /// de se refermer (silence suffisant ou durée maximale atteinte) et
    /// dépasse la durée minimale ; les segments trop courts (claquements,
    /// souffle) sont rejetés silencieusement.
    pub fn push_frame(&mut self, frame: Frame) -> Option<Vec<Frame>> {
        let is_speech = self.vad.is_speech(&frame);

        if self.pre_buffer.len() == self.pre_buffer_capacity {
            self.pre_buffer.pop_front();
        }
        self.pre_buffer.push_back(frame);

        match &mut self.state {
            State::Idle => {
                if !is_speech {
                    return None;
                }
                let frames: Vec<Frame> = self.pre_buffer.iter().copied().collect();
                self.state = State::Speaking {
                    frames,
                    silence_run: 0,
                };
            }
            State::Speaking {
                frames,
                silence_run,
            } => {
                frames.push(frame);
                if is_speech {
                    *silence_run = 0;
                } else {
                    *silence_run += 1;
                }
            }
        }

        self.close_if_needed()
    }

    /// Referme de force le segment en cours, s'il y en a un, sans attendre
    /// `silence_ms` ni `max_segment_ms` — à appeler quand le flux de trames
    /// se termine (ex. arrêt manuel de la session pendant que l'utilisateur
    /// parle encore). Sans cet appel, tout segment en cours au moment de la
    /// fermeture du flux serait perdu silencieusement : ni transcrit, ni
    /// signalé, car `push_frame` ne le referme normalement que sur un
    /// silence de fin suffisant.
    pub fn flush(&mut self) -> Option<Vec<Frame>> {
        let State::Speaking { frames, .. } = std::mem::replace(&mut self.state, State::Idle)
        else {
            return None;
        };
        (frames.len() >= self.min_segment_frames).then_some(frames)
    }

    fn close_if_needed(&mut self) -> Option<Vec<Frame>> {
        let should_close = match &self.state {
            State::Speaking {
                frames,
                silence_run,
            } => {
                *silence_run >= self.silence_frames_to_close
                    || frames.len() >= self.max_segment_frames
            }
            State::Idle => false,
        };
        if !should_close {
            return None;
        }

        let State::Speaking { frames, .. } = std::mem::replace(&mut self.state, State::Idle) else {
            unreachable!("close_if_needed appelé hors de l'état Speaking")
        };

        if frames.len() >= self.min_segment_frames {
            Some(frames)
        } else {
            None
        }
    }
}

/// Convertit une durée en millisecondes en nombre de trames, avec un
/// plancher d'une trame : une capacité de 0 casserait à la fois le
/// pré-tampon (qui doit toujours contenir au moins la trame déclenchante) et
/// les seuils de silence/durée (qui doivent toujours progresser).
fn ms_to_frames(ms: u32, frame_duration_ms: f32) -> usize {
    ((ms as f32 / frame_duration_ms).round() as usize).max(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// VAD simulé : rend les verdicts d'un script préétabli, indépendamment du
    /// contenu des trames (parole et silence forcés).
    struct ScriptedVad {
        script: VecDeque<bool>,
    }

    impl ScriptedVad {
        fn new(script: impl IntoIterator<Item = bool>) -> Self {
            Self {
                script: script.into_iter().collect(),
            }
        }
    }

    impl Vad for ScriptedVad {
        fn is_speech(&mut self, _frame: &Frame) -> bool {
            self.script.pop_front().unwrap_or(false)
        }
    }

    fn vad_config(
        pre_buffer_ms: u32,
        silence_ms: u32,
        max_segment_ms: u32,
        min_segment_ms: u32,
    ) -> VadConfig {
        VadConfig {
            pre_buffer_ms,
            silence_ms,
            max_segment_ms,
            min_segment_ms,
        }
    }

    fn silent_frame() -> Frame {
        [0.0; FRAME_SIZE]
    }

    /// Trame identifiable par un marqueur dans son premier échantillon, pour
    /// vérifier précisément quelles trames (et pas seulement combien) se
    /// retrouvent dans un segment.
    fn marked_frame(id: usize) -> Frame {
        let mut frame = [0.0; FRAME_SIZE];
        frame[0] = id as f32;
        frame
    }

    fn run(vad_config: &VadConfig, script: Vec<bool>) -> Vec<Vec<Frame>> {
        let mut segmenter = Segmenter::new(ScriptedVad::new(script.clone()), vad_config);
        let mut segments = Vec::new();
        for _ in 0..script.len() {
            if let Some(segment) = segmenter.push_frame(silent_frame()) {
                segments.push(segment);
            }
        }
        segments
    }

    #[test]
    fn three_utterances_separated_by_silence_produce_three_segments() {
        let config = vad_config(300, 700, 20_000, 250);
        let mut script = vec![false; 5]; // amorce, ne doit produire aucun segment
        for _ in 0..3 {
            script.extend(std::iter::repeat_n(true, 10)); // ~300 ms de "parole"
            script.extend(std::iter::repeat_n(false, 34)); // >700 ms de silence : referme
        }

        let segments = run(&config, script);

        assert_eq!(segments.len(), 3);
    }

    #[test]
    fn pre_buffer_prepends_exactly_the_last_300ms_before_speech_onset() {
        // pre_buffer_ms=300 → 10 trames ; silence_ms=700 → 23 trames.
        let config = vad_config(300, 700, 20_000, 0);

        let mut script = vec![false; 15]; // amorce plus longue que le pré-tampon (10 trames)
        script.push(true); // déclenche le segment
        script.extend(std::iter::repeat_n(false, 23)); // referme exactement au seuil

        let mut segmenter = Segmenter::new(ScriptedVad::new(script.clone()), &config);
        let mut result = None;
        for i in 0..script.len() {
            if let Some(segment) = segmenter.push_frame(marked_frame(i)) {
                result = Some(segment);
            }
        }

        let segment = result.expect("un segment doit être produit");
        // 10 trames de pré-tampon (les dernières avant et y compris le
        // déclenchement, marqueurs 6..=15) + 23 trames de silence de clôture
        // (16..=38). Si le pré-tampon manquait, le segment commencerait au
        // marqueur 15 (la trame de parole elle-même) et la première syllabe
        // serait perdue.
        assert_eq!(segment.len(), 10 + 23);
        assert_eq!(segment.first().unwrap()[0], 6.0);
        assert_eq!(segment.last().unwrap()[0], 38.0);
    }

    #[test]
    fn long_utterance_is_cut_at_max_duration_without_losing_data() {
        // Parole continue, jamais de silence : coupe uniquement sur la durée max.
        let config = vad_config(90, 700, 300, 0); // pré-tampon 3 trames, max 10 trames
        let total_frames = 40;
        let script = vec![true; total_frames];

        let mut segmenter = Segmenter::new(ScriptedVad::new(script), &config);
        let mut segments: Vec<Vec<Frame>> = Vec::new();
        for i in 0..total_frames {
            if let Some(segment) = segmenter.push_frame(marked_frame(i)) {
                segments.push(segment);
            }
        }

        assert!(
            segments.len() >= 3,
            "au moins 3 segments attendus, obtenu {}",
            segments.len()
        );
        for segment in &segments {
            assert_eq!(segment.len(), 10);
        }
        // Aucune perte de données à la coupure : chaque segment reprend au
        // plus tard immédiatement après la fin du précédent (le pré-tampon
        // peut même créer un léger recouvrement, jamais un trou).
        for pair in segments.windows(2) {
            let previous_last = pair[0].last().unwrap()[0];
            let next_first = pair[1].first().unwrap()[0];
            assert!(
                next_first <= previous_last + 1.0,
                "trou détecté entre deux segments : {previous_last} puis {next_first}"
            );
        }
    }

    #[test]
    fn flush_closes_a_segment_still_open_when_the_stream_ends() {
        // Silence bref, parole ininterrompue jusqu'à la fin du flux (arrêt
        // manuel avant les silence_ms qui referment normalement).
        let config = vad_config(0, 700, 20_000, 250);
        let script = std::iter::repeat_n(true, 10).collect::<Vec<_>>(); // ~300 ms, jamais de silence

        let mut segmenter = Segmenter::new(ScriptedVad::new(script.clone()), &config);
        for _ in 0..script.len() {
            assert!(segmenter.push_frame(silent_frame()).is_none());
        }

        let segment = segmenter.flush();
        assert_eq!(segment.map(|s| s.len()), Some(10));
        // Le flush ne laisse rien à refermer une deuxième fois.
        assert!(segmenter.flush().is_none());
    }

    #[test]
    fn flush_rejects_a_pending_segment_shorter_than_minimum() {
        let config = vad_config(0, 700, 20_000, 1_000); // min 1000 ms ≈ 34 trames
        let script = vec![true; 5]; // bien en dessous du minimum

        let mut segmenter = Segmenter::new(ScriptedVad::new(script.clone()), &config);
        for _ in 0..script.len() {
            segmenter.push_frame(silent_frame());
        }

        assert!(segmenter.flush().is_none());
    }

    #[test]
    fn flush_on_idle_state_is_a_no_op() {
        let config = vad_config(300, 700, 20_000, 250);
        let mut segmenter = Segmenter::new(ScriptedVad::new(vec![false; 3]), &config);
        for _ in 0..3 {
            segmenter.push_frame(silent_frame());
        }

        assert!(segmenter.flush().is_none());
    }

    #[test]
    fn segment_shorter_than_minimum_is_rejected() {
        let config = vad_config(0, 700, 20_000, 1_000); // min 1000 ms ≈ 34 trames
        let mut script = vec![false; 5];
        script.push(true); // une seule trame de "parole" : claquement
        script.extend(std::iter::repeat_n(false, 34)); // referme

        let segments = run(&config, script);

        assert!(segments.is_empty());
    }
}
