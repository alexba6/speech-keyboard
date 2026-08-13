import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type { Anchor, UiConfig, WfEvent } from "./events";
import { beepEnd, beepStart } from "./beep";
import "./App.css";

/** Le bouton micro reste à une position fixe (bord gauche ou droit de la
 * fenêtre, centré verticalement) quel que soit l'état — seul le vumètre à
 * côté s'ouvre et se referme. Une position fixe est ce qui permet une région
 * XShape constante côté Rust (voir `src-tauri/src/overlay.rs`), calculée une
 * seule fois. */
function anchorSide(anchor: Anchor): "left" | "right" {
  return anchor === "top-left" || anchor === "bottom-left" ? "left" : "right";
}

/** État visuel de la barre : les trois états du daemon, plus un état local
 * `pasted` (confirmation de copie) qu'il n'a pas de raison de connaître.
 * Celui-ci s'intercale devant le retour au repos : le daemon annonce
 * `text_copied` puis `state_changed { idle }` dans la foulée, et la coche
 * doit rester lisible un instant avant que la barre ne se referme. */
type UiState = "idle" | "recording" | "transcribing" | "pasted";

// Le vumètre se normalise sur la crête récente plutôt que sur un facteur
// d'échelle fixe : le RMS absolu dépend entièrement du gain du micro et de
// la distance de la bouche, si bien qu'un facteur constant écrase tout en
// bas sur une entrée faible et sature sur une entrée forte. Ici la barre la
// plus haute correspond toujours au passage le plus fort des dernières
// secondes, quel que soit le niveau d'entrée.

// Bruit de fond considéré comme du silence : retranché avant normalisation,
// pour que le souffle ambiant reste à plat au lieu d'être amplifié jusqu'en
// haut dès qu'on ne parle pas.
const NOISE_FLOOR = 0.004;
// Crête minimale au dénominateur : empêche d'amplifier un silence pur
// (crête ≈ 0) en un vumètre agité.
const MIN_PEAK = 0.02;
// Décroissance de la crête par trame (30 ms) : 0.995 ≈ moitié en ~4,5 s. La
// crête monte instantanément mais redescend lentement — l'échelle suit une
// voix qui baisse sans osciller à chaque syllabe.
const PEAK_DECAY = 0.995;
// Courbe appliquée après normalisation : <1 relève les niveaux moyens, la
// parole normale occupe la moitié haute du vumètre au lieu de raser le bas.
const LEVEL_CURVE = 0.7;
// Barres du vumètre défilant, calibrées sur la largeur de la pilule
// (290px - 2×14px de marge intérieure, barres de 3px espacées de 2px).
const WAVE_BARS = 52;
// Les trames audio font 30 ms (`wf_audio::FRAME_SIZE` à 16 kHz), donc autant
// d'événements `rms_level` par seconde. Une barre toutes les deux trames
// (60 ms) donne un défilement lisible à l'œil et ~3 s d'historique visible ;
// une barre par trame défilerait deux fois trop vite pour être lue.
const FRAMES_PER_BAR = 2;
// Durée d'affichage de la coche de confirmation avant retour au repos.
const PASTED_HOLD_MS = 1300;

function App() {
  const [uiState, setUiStateValue] = useState<UiState>("idle");
  const [anchor, setAnchor] = useState<Anchor>("bottom-right");
  const beepEnabled = useRef(false);
  const pastedTimer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  // Miroir synchrone de `uiState` : les décisions prises à la réception d'un
  // événement (bip de départ, coche à ne pas écourter) dépendent de l'état
  // courant et déclenchent des effets de bord — les prendre dans une
  // fonction de mise à jour React serait fragile, celle-ci pouvant être
  // rejouée.
  const uiStateRef = useRef<UiState>("idle");

  function setUiState(next: UiState) {
    uiStateRef.current = next;
    setUiStateValue(next);
  }

  // Barres du vumètre mises à jour directement sur le DOM (pas via React
  // state) : les échantillons `rms_level` arrivent bien plus vite que ce qui
  // vaut la peine de faire re-rendre tout le composant.
  const barRefs = useRef<Array<HTMLSpanElement | null>>([]);
  const samples = useRef<number[]>(new Array(WAVE_BARS).fill(0));
  // Crête des trames accumulées depuis la dernière barre poussée : sans ça,
  // ne garder qu'une trame sur deux ferait manquer les pics tombant sur une
  // trame ignorée, et le vumètre sous-estimerait la voix.
  const pendingPeak = useRef(0);
  const framesSincePush = useRef(0);
  // Crête glissante servant de référence haute au vumètre (cf. PEAK_DECAY).
  const peak = useRef(MIN_PEAK);

  /** Ramène un RMS brut sur [0, 1] en le rapportant à la crête des dernières
   * secondes, de sorte que le passage le plus fort touche toujours le haut
   * du vumètre quel que soit le gain du micro. */
  function normalize(rms: number): number {
    const above = Math.max(0, rms - NOISE_FLOOR);
    peak.current = Math.max(above, peak.current * PEAK_DECAY, MIN_PEAK);
    return Math.min(1, (above / peak.current) ** LEVEL_CURVE);
  }

  function paintWave() {
    samples.current.forEach((level, i) => {
      const bar = barRefs.current[i];
      if (bar) bar.style.transform = `scaleY(${Math.max(0.08, level)})`;
    });
  }

  /** Pousse l'échantillon le plus récent à droite (contre le micro) et fait
   * glisser les autres vers la gauche : le son « sort » du micro et s'en
   * éloigne, comme la forme d'onde d'un mémo vocal. */
  function pushSample(rms: number) {
    pendingPeak.current = Math.max(pendingPeak.current, normalize(rms));
    framesSincePush.current += 1;
    if (framesSincePush.current < FRAMES_PER_BAR) {
      return;
    }
    framesSincePush.current = 0;
    samples.current.shift();
    samples.current.push(pendingPeak.current);
    pendingPeak.current = 0;
    paintWave();
  }

  function flattenWave() {
    samples.current = new Array(WAVE_BARS).fill(0);
    pendingPeak.current = 0;
    framesSincePush.current = 0;
    // Chaque session repart d'une échelle neutre : la crête d'une dictée
    // précédente (ou d'un claquement de porte) ne doit pas écraser la
    // suivante.
    peak.current = MIN_PEAK;
    paintWave();
  }

  useEffect(() => {
    invoke<UiConfig>("ui_config").then((config) => {
      setAnchor(config.anchor);
      beepEnabled.current = config.beep;
    });

    const unlisten = listen<WfEvent>("wf-event", ({ payload }) => {
      switch (payload.type) {
        case "state_changed":
          // Le retour au repos suit immédiatement `text_copied` : la coche de
          // confirmation garde la main jusqu'au bout de son minuteur, qui
          // refermera la barre lui-même.
          if (payload.state === "idle" && uiStateRef.current === "pasted") {
            break;
          }
          clearTimeout(pastedTimer.current);
          if (beepEnabled.current && uiStateRef.current === "idle" && payload.state === "recording") {
            beepStart();
          }
          setUiState(payload.state);
          // Au passage en transcription l'onde est laissée telle quelle : elle
          // se fige et grise (cf. `.ui-transcribing` dans App.css) pour
          // montrer un son capturé, en cours de traitement. Elle s'aplatit en
          // revanche au repos et au début d'une nouvelle capture.
          if (payload.state !== "transcribing") {
            flattenWave();
          }
          break;
        case "rms_level":
          pushSample(payload.rms);
          break;
        case "text_copied":
          setUiState("pasted");
          clearTimeout(pastedTimer.current);
          pastedTimer.current = setTimeout(() => {
            setUiState("idle");
            flattenWave();
          }, PASTED_HOLD_MS);
          break;
        case "session_ended":
          // Le retour au repos est annoncé juste après par `state_changed` :
          // il n'y a que le bip à jouer ici.
          if (beepEnabled.current) {
            beepEnd();
          }
          break;
      }
    });

    return () => {
      unlisten.then((stop) => stop());
      clearTimeout(pastedTimer.current);
    };
  }, []);

  const side = anchorSide(anchor);

  return (
    <div className="overlay">
      <div className={`wave-shell side-${side} ui-${uiState}`}>
        <span className="wave" aria-hidden="true">
          {Array.from({ length: WAVE_BARS }, (_, i) => (
            <span
              key={i}
              className="wave-bar"
              ref={(el) => {
                barRefs.current[i] = el;
              }}
            />
          ))}
        </span>
      </div>
      <button
        type="button"
        aria-label="Basculer l'enregistrement"
        className={`record-button side-${side} ui-${uiState}`}
        onClick={() => invoke("toggle")}
      >
        <svg className="mic-icon" viewBox="0 0 24 24" aria-hidden="true">
          <rect className="mic-body" x="9" y="2.5" width="6" height="11" rx="3" />
          <path d="M5.5 11.5a6.5 6.5 0 0 0 13 0" />
          <path d="M12 18v3.2" />
        </svg>
        {/* Arc de chargement pendant la transcription : il tourne autour du
            micro, qui reste visible — le bouton garde son identité et son
            rôle (il est toujours cliquable). `pathLength={1}` permet de
            décrire la portion visible du cercle en fraction (App.css). */}
        <svg className="spinner" viewBox="0 0 34 34" aria-hidden="true">
          <circle cx="17" cy="17" r="15" pathLength={1} />
        </svg>
        {/* `pathLength={1}` normalise la longueur du tracé : le pointillé qui
            anime la coche (App.css) se règle alors sur 0..1 au lieu de
            dépendre de la longueur réelle du chemin — une valeur en dur trop
            courte tronquerait silencieusement la pointe. */}
        <svg className="check-icon" viewBox="0 0 24 24" aria-hidden="true">
          <path d="M6 12.4 L10.2 16.6 L18 8.2" pathLength={1} />
        </svg>
      </button>
    </div>
  );
}

export default App;
