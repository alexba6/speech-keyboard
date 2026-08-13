/** Bip de début/fin de session (`config.ui.beep`) : généré via Web
 * Audio, pas de fichier audio à empaqueter. Le `AudioContext` est créé au
 * premier bip et réutilisé ensuite (WebKitGTK exige un geste utilisateur
 * pour le tout premier son : le clic sur le bouton d'enregistrement en est
 * un ; le déclenchement par raccourci clavier seul, sans jamais avoir
 * cliqué le bouton, peut donc rester silencieux la toute première fois). */

let audioContext: AudioContext | null = null;

function context(): AudioContext {
  if (!audioContext) {
    audioContext = new AudioContext();
  }
  return audioContext;
}

function tone(frequencyHz: number, durationMs: number) {
  const ctx = context();
  const oscillator = ctx.createOscillator();
  const gain = ctx.createGain();
  oscillator.frequency.value = frequencyHz;
  gain.gain.setValueAtTime(0.15, ctx.currentTime);
  gain.gain.exponentialRampToValueAtTime(0.0001, ctx.currentTime + durationMs / 1000);
  oscillator.connect(gain);
  gain.connect(ctx.destination);
  oscillator.start();
  oscillator.stop(ctx.currentTime + durationMs / 1000);
}

export function beepStart() {
  tone(880, 90);
}

export function beepEnd() {
  tone(440, 120);
}
