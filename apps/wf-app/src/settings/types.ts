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

/** Distance du bouton micro au coin d'ancrage, en pixels, vers l'intérieur
 * de l'écran. C'est la position du bouton — la seule partie visible de la
 * barre au repos — et non celle de sa fenêtre. */
export interface OverlayOffset {
  x: number;
  y: number;
}

export interface UiConfig {
  overlay_enabled: boolean;
  /** Coin de référence, mis à jour par le glisser-déposer de la barre. */
  anchor: OverlayAnchor;
  /** Marge par défaut depuis le bord, et distance à laquelle la barre se
   * colle au bord quand on la relâche près de lui. */
  margin_px: number;
  beep: boolean;
  /** Écran sur lequel la barre a été posée, par son nom de sortie. */
  monitor: string | null;
  /** `null` tant que la barre n'a jamais été déplacée à la souris. */
  offset: OverlayOffset | null;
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

/** Un modèle local du catalogue `wf_stt::models`, croisé avec l'état du
 * disque et le moteur réellement chargé. */
export interface ModelEntry {
  id: string;
  label: string;
  note: string;
  /** Vitesse et qualité relatives, de 1 à 5 ; `null` hors catalogue. */
  speed: number | null;
  accuracy: number | null;
  quantized: boolean | null;
  /** Taille réelle sur le disque, ou estimation du téléchargement à venir. */
  size_bytes: number | null;
  downloaded: boolean;
  /** Désigné par `stt.local.model` (pas forcément chargé). */
  selected: boolean;
  /** Réellement chargé en mémoire à cet instant. */
  loaded: boolean;
}

export interface ModelsInfo {
  directory: string;
  disk_bytes: number;
  models: ModelEntry[];
}

/** Ce que le daemon a réellement chargé — à ne pas confondre avec ce que dit
 * la configuration, cf. `EngineStatus` côté Rust. */
export interface EngineStatus {
  state: "loading" | "ready" | "failed";
  backend: SttBackend;
  model: string;
  engine: string;
  load_ms: number | null;
  message: string | null;
  stale: boolean;
  model_bytes: number | null;
  process_rss_bytes: number | null;
  segments: number;
  realtime_factor: number | null;
}

/** Charge utile de l'événement `model-download` émis pendant un
 * téléchargement. */
export interface DownloadProgress {
  model: string;
  received_bytes: number;
  total_bytes: number | null;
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
