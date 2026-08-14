import { invoke } from "@tauri-apps/api/core";
import type {
  ApiKeyStatus,
  Config,
  EngineStatus,
  InputDevice,
  ModelsInfo,
  SessionRecord,
} from "./types";

export const getSettings = () => invoke<Config>("get_settings");
export const saveSettings = (config: Config) => invoke<void>("save_settings", { config });
export const listInputDevices = () => invoke<InputDevice[]>("list_input_devices");
export const apiKeyStatus = () => invoke<ApiKeyStatus>("api_key_status");
export const setApiKey = (key: string) => invoke<void>("set_api_key", { key });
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
