import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type { Anchor, DaemonState, UiConfig, WfEvent } from "./events";
import { beepEnd, beepStart } from "./beep";
import "./App.css";

/** Le bouton d'enregistrement reste à une position fixe (bord gauche ou
 * droit de la fenêtre, centré verticalement) quel que soit l'état — seule
 * la pastille décorative à côté grandit/rétrécit. Une position fixe est ce
 * qui permet une région XShape constante côté Rust (voir
 * `src-tauri/src/overlay.rs`), calculée une seule fois. */
function anchorSide(anchor: Anchor): "left" | "right" {
  return anchor === "top-left" || anchor === "bottom-left" ? "left" : "right";
}

function App() {
  const [anchor, setAnchor] = useState<Anchor>("bottom-right");
  const [state, setState] = useState<DaemonState>("idle");
  const [text, setText] = useState("");
  const [rms, setRms] = useState(0);
  // Un segment vocal typique culmine largement sous 0.3 en RMS ; ce facteur
  // donne une amplitude de vumètre lisible sans jamais saturer en usage normal.
  const rmsScale = 4;
  const beepEnabled = useRef(false);

  useEffect(() => {
    invoke<UiConfig>("ui_config").then((config) => {
      setAnchor(config.anchor);
      beepEnabled.current = config.beep;
    });

    const unlisten = listen<WfEvent>("wf-event", ({ payload }) => {
      switch (payload.type) {
        case "state_changed":
          setState((previous) => {
            if (beepEnabled.current && previous === "idle" && payload.state === "recording") {
              beepStart();
            }
            return payload.state;
          });
          if (payload.state === "recording") {
            setText("");
          }
          break;
        case "rms_level":
          setRms(payload.rms);
          break;
        case "segment_transcribed":
          setText((current) => (current ? `${current} ${payload.text}` : payload.text));
          break;
        case "session_ended":
          if (beepEnabled.current) {
            beepEnd();
          }
          break;
      }
    });

    return () => {
      unlisten.then((stop) => stop());
    };
  }, []);

  const active = state !== "idle";
  const meterLevel = Math.min(1, rms * rmsScale);
  const side = anchorSide(anchor);

  return (
    <div className="overlay">
      <div className={`bar-shell side-${side} ${active ? "active" : "idle"}`}>
        <span className="meter">
          <span className="meter-fill" style={{ transform: `scaleY(${meterLevel})` }} />
        </span>
        <span className="text">{text}</span>
      </div>
      <button
        type="button"
        aria-label="Basculer l'enregistrement"
        className={`record-button side-${side} state-${state}`}
        onClick={() => invoke("toggle")}
      >
        <span className="dot" />
      </button>
    </div>
  );
}

export default App;
