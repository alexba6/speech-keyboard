pub const FRAME_SIZE: usize = 480; // 30 ms à 16 kHz (granularité du VAD/segmenteur)

pub type Frame = [f32; FRAME_SIZE];

/// Accumule des échantillons 16 kHz mono en trames fixes de [`FRAME_SIZE`],
/// sans allocation : le tampon est réutilisé d'un appel à l'autre.
pub struct Framer {
    buffer: Frame,
    len: usize,
}

impl Framer {
    pub fn new() -> Self {
        Self {
            buffer: [0.0; FRAME_SIZE],
            len: 0,
        }
    }

    /// Ajoute un échantillon ; rend `Some(trame)` quand une trame complète
    /// vient de se refermer.
    pub fn push(&mut self, sample: f32) -> Option<Frame> {
        self.buffer[self.len] = sample;
        self.len += 1;
        if self.len == FRAME_SIZE {
            self.len = 0;
            Some(self.buffer)
        } else {
            None
        }
    }
}

impl Default for Framer {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn emits_a_frame_exactly_every_frame_size_samples() {
        let mut framer = Framer::new();
        let mut frames = 0;
        for i in 0..(FRAME_SIZE * 3) {
            if let Some(frame) = framer.push(i as f32) {
                frames += 1;
                assert_eq!(frame.len(), FRAME_SIZE);
            }
        }
        assert_eq!(frames, 3);
    }

    #[test]
    fn partial_frame_is_not_emitted() {
        let mut framer = Framer::new();
        for i in 0..(FRAME_SIZE - 1) {
            assert!(framer.push(i as f32).is_none());
        }
    }
}
