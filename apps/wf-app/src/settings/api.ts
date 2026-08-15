import { invoke } from "@tauri-apps/api/core";
import type {
  ApiKeyStatus,
  Config,
  DayDetail,
  DayPoint,
  EngineStatus,
  InputDevice,
  ModelsInfo,
  Provider,
  SessionRecord,
  StatsDetails,
  StatsOverview,
  StatsRangeId,
  StatsRecords,
} from "./types";

export const getSettings = () => invoke<Config>("get_settings");
export const saveSettings = (config: Config) => invoke<void>("save_settings", { config });
export const listInputDevices = () => invoke<InputDevice[]>("list_input_devices");
export const apiKeyStatus = (provider: string) =>
  invoke<ApiKeyStatus>("api_key_status", { provider });
export const setApiKey = (provider: string, key: string) =>
  invoke<void>("set_api_key", { provider, key });
export const listProviders = () => invoke<Provider[]>("list_providers");
export const listModels = () => invoke<ModelsInfo>("list_models");
export const engineStatus = () => invoke<EngineStatus>("engine_status");
export const reloadEngine = () => invoke<void>("reload_engine");
/** Rend `false` si le téléchargement a été annulé, `true` s'il est complet. */
export const downloadModel = (model: string) => invoke<boolean>("download_model", { model });
export const cancelModelDownload = (model: string) =>
  invoke<void>("cancel_model_download", { model });
export const deleteModel = (model: string) => invoke<void>("delete_model", { model });
export const installGnomeShortcut = () => invoke<void>("install_gnome_shortcut");
export const listHistory = (limit: number, offset: number) =>
  invoke<SessionRecord[]>("list_history", { limit, offset });
export const deleteHistoryEntry = (id: string) => invoke<void>("delete_history_entry", { id });
export const clearHistory = () => invoke<void>("clear_history");
export const readAudio = (audioPath: string) => invoke<string>("read_audio", { audioPath });
export const statsOverview = (range: StatsRangeId) =>
  invoke<StatsOverview>("stats_overview", { range });
export const statsCalendar = (from: string, to: string) =>
  invoke<DayPoint[]>("stats_calendar", { from, to });
export const statsDay = (date: string) => invoke<DayDetail | null>("stats_day", { date });
export const resetStats = () => invoke<void>("reset_stats");
export const exportStats = () => invoke<string>("export_stats");
export const statsDetails = (range: StatsRangeId) =>
  invoke<StatsDetails>("stats_details", { range });
export const statsRecords = () => invoke<StatsRecords>("stats_records");
