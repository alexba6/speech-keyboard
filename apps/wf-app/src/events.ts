/** Miroir TypeScript de `wf_core::events::{DaemonState, Event}` (sérialisation
 * `#[serde(tag = "type", rename_all = "snake_case")]` côté Rust) : ne pas
 * faire diverger ces types sans modifier les deux côtés à la fois. */

export type DaemonState = "idle" | "recording" | "transcribing";

export type WfEvent =
  | { type: "state_changed"; state: DaemonState }
  | { type: "rms_level"; rms: number }
  | { type: "segment_transcribed"; text: string }
  | { type: "session_ended"; text: string }
  | { type: "text_copied" }
  | { type: "error"; message: string };

export type Anchor = "top-left" | "top-right" | "bottom-left" | "bottom-right";

export interface UiConfig {
  anchor: Anchor;
  beep: boolean;
}
