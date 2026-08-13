/** Miroir TypeScript de `wf_core::config::Config` — doit rester en phase
 * avec `crates/wf-core/src/config.rs` champ pour champ : `Config` dérive
 * `#[serde(deny_unknown_fields)]`, donc `save_settings` n'accepte que la
 * forme exacte reçue de `get_settings` (aller-retour complet, jamais une
 * mise à jour partielle). */

export type SttBackend = "local" | "cloud";
export type OverlayAnchor = "top_left" | "top_right" | "bottom_left" | "bottom_right";

export interface VadConfig {
  pre_buffer_ms: number;
  silence_ms: number;
  max_segment_ms: number;
  min_segment_ms: number;
}

export interface AudioConfig {
  device: string | null;
  vad: VadConfig;
}

export interface LocalSttConfig {
  model: string;
  threads: number;
}

export interface CloudSttConfig {
  base_url: string;
  model: string;
}

export interface SttConfig {
  backend: SttBackend;
  local: LocalSttConfig;
  cloud: CloudSttConfig;
}

export interface OutputConfig {
  clipboard: boolean;
}

export interface UiConfig {
  overlay_enabled: boolean;
  anchor: OverlayAnchor;
  margin_px: number;
  beep: boolean;
}

export interface StorageConfig {
  keep_audio: boolean;
  retention_days: number | null;
}

export interface Config {
  language: string;
  audio: AudioConfig;
  stt: SttConfig;
  output: OutputConfig;
  ui: UiConfig;
  storage: StorageConfig;
}

export interface InputDevice {
  name: string;
  is_default: boolean;
}

export interface ApiKeyStatus {
  is_set: boolean;
}

export interface ModelStatus {
  downloaded: boolean;
}

export interface SessionRecord {
  id: string;
  created_at: number;
  text: string;
  duration_ms: number;
  engine: string;
  language: string;
  audio_path: string | null;
}
