/** Miroir TypeScript de `wf_core::events::{DaemonState, Event}` (sérialisation
 * `#[serde(tag = "type", rename_all = "snake_case")]` côté Rust) : ne pas
 * faire diverger ces types sans modifier les deux côtés à la fois. */

export type DaemonState = "idle" | "recording" | "transcribing";

/** Miroir *partiel* de `wf_core::events::EngineStatus` : la barre ne se sert
 * que de la disponibilité du moteur. Le détail (taille du modèle, débit
 * constaté, cause de l'échec) est l'affaire de la fenêtre de réglages, qui a
 * son propre miroir complet dans `settings/types.ts`. */
export interface EngineStatusEvent {
  state: "loading" | "ready" | "failed";
  engine: string;
}

export type WfEvent =
  | { type: "state_changed"; state: DaemonState }
  | { type: "rms_level"; rms: number }
  | { type: "segment_transcribed"; text: string }
  | { type: "session_ended"; text: string }
  | { type: "text_copied" }
  | { type: "error"; message: string }
  | { type: "engine_status"; status: EngineStatusEvent };

/** Coin d'écran auquel la barre est rapportée — miroir de
 * `wf_core::config::OverlayAnchor` (sérialisation `snake_case`). Ce n'est
 * plus un réglage choisi dans une liste : le glisser-déposer retient le coin
 * le plus proche du bouton, et la barre en déduit de quel côté ouvrir son
 * vumètre (toujours vers l'intérieur de l'écran). */
export type Anchor = "top_left" | "top_right" | "bottom_left" | "bottom_right";

export interface UiConfig {
  anchor: Anchor;
  beep: boolean;
  engine_ready: boolean;
}

/** Charge utile de l'événement `overlay-moved`, émis par
 * `overlay::overlay_drag_end` quand la barre vient d'être déposée. La barre
 * y lit son nouveau côté ; la fenêtre de réglages s'en sert pour rester en
 * phase avec le fichier de configuration qu'elle vient de voir changer sous
 * elle (voir `settings/SettingsApp.tsx`). */
export interface OverlayMoved {
  anchor: Anchor;
  monitor: string | null;
  offset: { x: number; y: number };
}
