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
  /** Fournisseur du catalogue, ou `"custom"`. `null` dans une configuration
   * antérieure au catalogue : le fournisseur est alors déduit de `base_url`
   * côté Rust, jamais imposé. */
  provider: string | null;
  /** Consultée seulement pour les fournisseurs qui n'imposent pas leur URL
   * (personnalisé, serveur auto-hébergé). */
  base_url: string;
  model: string;
  /** Tarif facturé par l'API, par minute d'audio envoyé. Jamais rétroactif :
   * chaque dictée fige le coût qu'il a produit (voir `cost_micros`). */
  price_per_minute: number;
  /** Symbole de devise, affichage seul — aucune conversion nulle part. */
  currency: string;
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

/** Identifiant du mode « personnalisé » : miroir de
 * `wf_stt::providers::CUSTOM_ID`. Absent du catalogue par construction —
 * c'est cette absence qui le définit. */
export const CUSTOM_PROVIDER_ID = "custom";

export interface ProviderModel {
  id: string;
  label: string;
  note: string;
  /** Tarif public du fournisseur, en dollars par minute, au moment de la
   * dernière mise à jour du catalogue. Sert de valeur de départ : c'est
   * `stt.cloud.price_per_minute` qui fait foi ensuite. */
  price_per_minute: number;
}

/** Un fournisseur du catalogue `wf_stt::providers`, croisé avec la présence
 * d'une clé pour lui dans le trousseau. */
export interface Provider {
  id: string;
  label: string;
  note: string;
  base_url: string;
  /** L'URL n'est qu'un point de départ modifiable (serveur auto-hébergé). */
  editable_base_url: boolean;
  needs_api_key: boolean;
  console_url: string | null;
  /** Vide = pas de liste fermée, le champ modèle redevient libre. */
  models: ProviderModel[];
  has_api_key: boolean;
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

/** Miroir de `wf_store::StatsRange::parse` : les seuls identifiants que
 * `stats_overview` accepte. */
export type StatsRangeId = "7d" | "30d" | "12m" | "all";

/** Les quatre chiffres de tête de la page de métriques, sur une période. */
export interface StatsOverview {
  words_total: number;
  /** `null` pour la période `"all"`, qui n'a pas de période précédente. */
  words_previous_period: number | null;
  sessions_total: number;
  speech_ms_total: number;
  /** Jours consécutifs actifs jusqu'à aujourd'hui inclus ; `0` si la série
   * est rompue (aucune dictée aboutie aujourd'hui). */
  current_streak_days: number;
  longest_streak_days: number;
}

/** Un point du calendrier d'activité — un par jour *actif* seulement. */
export interface DayPoint {
  date: string;
  count: number;
  words: number;
  speech_ms: number;
}

/** Détail d'un jour, pour le tiroir du calendrier. */
export interface DayDetail {
  date: string;
  count: number;
  words: number;
  speech_ms: number;
  first_created_at: number;
  last_created_at: number;
  /** Coût cloud du jour, en micro-unités de devise (10⁻⁶ €), figé au tarif de
   * l'époque. Compte toutes les issues : une session vide après un appel
   * abouti a été facturée quand même. */
  cost_micros: number;
  /** Parmi `count`, combien ont encore une ligne dans l'historique — jamais
   * toutes si des dictées de ce jour ont été supprimées ou purgées depuis. */
  still_in_history: number;
}

export interface DurationBuckets {
  under_10s: number;
  s10_30: number;
  s30_2m: number;
  over_2m: number;
}

/** Les `empty` sont des déclenchements sans parole, les `error` de vrais
 * échecs du moteur — deux problèmes différents. */
export interface ReliabilityBreakdown {
  ok: number;
  empty: number;
  error: number;
}

export interface EngineBreakdown {
  local_words: number;
  local_sessions: number;
  cloud_words: number;
  cloud_sessions: number;
  /** Coût cloud de la période, en micro-unités de devise (10⁻⁶ €) : une somme
   * de coûts figés chacun au tarif de son époque. */
  cloud_cost_micros: number;
  /** Dictées cloud dont le coût est *inconnu* (antérieures au suivi des
   * coûts). Tant qu'il y en a, le total ci-dessus est un minorant. */
  cloud_unpriced_sessions: number;
}

export interface ModelPerformance {
  model: string;
  speech_ms: number;
  compute_ms: number;
}

/** Le reste du catalogue de métriques (niveaux 2 et 3), sur la période
 * choisie. */
export interface StatsDetails {
  hourly_words: number[];
  weekday_words: number[];
  duration_buckets: DurationBuckets;
  reliability: ReliabilityBreakdown;
  engine_breakdown: EngineBreakdown;
  model_performance: ModelPerformance[];
}

/** Records absolus (niveau 4), jamais bornés à une période. */
export interface StatsRecords {
  total_words: number;
  longest_dictation_words: number;
  longest_dictation_ms: number;
  /** Total dépensé en cloud depuis le premier jour, en micro-unités de
   * devise. */
  total_cost_micros: number;
  /** Dictées cloud sans tarif enregistré, depuis le premier jour. */
  unpriced_cloud_sessions: number;
}
