/** Les quatre sections de réglages, une par entrée de la barre latérale.
 *
 * Chacune reçoit la configuration complète et un `patch` : l'enregistrement
 * est automatique (voir `SettingsApp`), il n'y a donc ni état local ni
 * bouton « Enregistrer » ici — une section décrit seulement ce qu'elle
 * affiche et ce qu'elle modifie. */

import { useEffect, useState } from "react";
import * as api from "./api";
import { ModelPicker } from "./ModelPicker";
import type { Config, InputDevice, OverlayAnchor, SttBackend, UiConfig } from "./types";
import { Badge, Card, Row, Segmented, Switch } from "./ui";

/** Coins nommés pour l'affichage de la position courante de la barre — elle
 * ne se choisit plus ici (voir `positionLabel`), elle se déplace à la
 * souris. */
const ANCHOR_LABELS: Record<OverlayAnchor, string> = {
  top_left: "Haut gauche",
  top_right: "Haut droite",
  bottom_left: "Bas gauche",
  bottom_right: "Bas droite",
};

/** Miroir de `wf_core::config::MAX_STT_THREADS` : au-delà, whisper.cpp est
 * limité par la mémoire et le daemon plafonne de lui-même. Sans ce
 * maximum ici, le champ acceptait 16 et affichait un chiffre que le moteur
 * n'utilisait pas. */
const MAX_STT_THREADS = 8;

const LANGUAGES = [
  { code: "fr", label: "Français" },
  { code: "en", label: "English" },
  { code: "es", label: "Español" },
  { code: "de", label: "Deutsch" },
  { code: "it", label: "Italiano" },
];

export interface SectionProps {
  config: Config;
  patch: (next: Config) => void;
  notify: (message: string, tone?: "ok" | "error") => void;
}

/** Champ numérique : renvoie la valeur au parent seulement quand elle est
 * exploitable. Un champ vidé pour être retapé produit `NaN`, qui écraserait
 * la configuration par une valeur invalide au premier caractère effacé. */
function NumberField({
  value,
  onChange,
  min = 0,
  max,
  width = "w-sm",
}: {
  value: number;
  onChange: (next: number) => void;
  min?: number;
  max?: number;
  width?: string;
}) {
  const [draft, setDraft] = useState(String(value));

  useEffect(() => {
    setDraft(String(value));
  }, [value]);

  return (
    <input
      type="number"
      min={min}
      max={max}
      className={`${width} mono`}
      value={draft}
      onChange={(event) => {
        setDraft(event.target.value);
        const parsed = Number(event.target.value);
        const inRange = parsed >= min && (max === undefined || parsed <= max);
        if (event.target.value !== "" && Number.isFinite(parsed) && inRange) {
          onChange(parsed);
        }
      }}
      onBlur={() => setDraft(String(value))}
    />
  );
}

export function AudioSection({ config, patch }: SectionProps) {
  const [devices, setDevices] = useState<InputDevice[]>([]);

  useEffect(() => {
    api.listInputDevices().then(setDevices).catch(() => setDevices([]));
  }, []);

  const vad = config.audio.vad;
  const patchVad = (next: Partial<typeof vad>) =>
    patch({ ...config, audio: { ...config.audio, vad: { ...vad, ...next } } });

  return (
    <div className="pane">
      <Card>
        <Row
          label="Langue de dictée"
          hint="Transmise au moteur. Améliore nettement la ponctuation et les accents."
        >
          <select
            className="w-md"
            value={config.language}
            onChange={(event) => patch({ ...config, language: event.target.value })}
          >
            {LANGUAGES.map((language) => (
              <option key={language.code} value={language.code}>
                {language.label} ({language.code})
              </option>
            ))}
            {/* Une langue configurée à la main hors de cette liste doit rester
                sélectionnée plutôt que d'être silencieusement remplacée. */}
            {!LANGUAGES.some((language) => language.code === config.language) && (
              <option value={config.language}>{config.language}</option>
            )}
          </select>
        </Row>
        <Row
          label="Micro"
          hint="Le périphérique par défaut suit ce que tu choisis dans les réglages système."
        >
          <select
            className="w-lg"
            value={config.audio.device ?? ""}
            onChange={(event) =>
              patch({
                ...config,
                audio: { ...config.audio, device: event.target.value || null },
              })
            }
          >
            <option value="">Par défaut du système</option>
            {devices.map((device) => (
              <option key={device.name} value={device.name}>
                {device.name}
                {device.is_default ? " (défaut)" : ""}
              </option>
            ))}
          </select>
        </Row>
      </Card>

      <Card
        title="Détection de parole"
        description="Découpe la dictée en segments transcrits au fil de l'eau."
      >
        <Row
          label="Silence avant de fermer un segment"
          hint="Trop court, tes phrases sont coupées ; trop long, la transcription tarde."
        >
          <NumberField value={vad.silence_ms} onChange={(silence_ms) => patchVad({ silence_ms })} />
          <span className="unit">ms</span>
        </Row>
        <Row
          label="Pré-tampon"
          hint="Audio conservé avant le déclenchement, pour ne pas manger la première syllabe."
        >
          <NumberField
            value={vad.pre_buffer_ms}
            onChange={(pre_buffer_ms) => patchVad({ pre_buffer_ms })}
          />
          <span className="unit">ms</span>
        </Row>
        <Row
          label="Durée maximale d'un segment"
          hint="Coupe une phrase qui n'en finit pas, pour que la transcription ne parte pas trop tard."
        >
          <NumberField
            value={vad.max_segment_ms}
            onChange={(max_segment_ms) => patchVad({ max_segment_ms })}
          />
          <span className="unit">ms</span>
        </Row>
        <Row
          label="Durée minimale d'un segment"
          hint="En dessous, le son est ignoré : claquements de porte, souffle, toux."
        >
          <NumberField
            value={vad.min_segment_ms}
            onChange={(min_segment_ms) => patchVad({ min_segment_ms })}
          />
          <span className="unit">ms</span>
        </Row>
      </Card>
    </div>
  );
}

export function EngineSection({
  config,
  patch,
  notify,
  askConfirm,
}: SectionProps & {
  askConfirm: (options: {
    title: string;
    message: string;
    confirmLabel: string;
    onConfirm: () => void;
  }) => void;
}) {
  const [apiKeySet, setApiKeySet] = useState<boolean | null>(null);
  const [apiKeyInput, setApiKeyInput] = useState("");
  const [editingKey, setEditingKey] = useState(false);

  useEffect(() => {
    api
      .apiKeyStatus()
      .then((status) => setApiKeySet(status.is_set))
      .catch(() => setApiKeySet(false));
  }, []);

  async function saveApiKey() {
    const key = apiKeyInput.trim();
    if (!key) return;
    try {
      await api.setApiKey(key);
      setApiKeyInput("");
      setApiKeySet(true);
      setEditingKey(false);
      notify("Clé API enregistrée dans le trousseau.");
    } catch (err) {
      notify(`Échec de l'enregistrement de la clé : ${err}`, "error");
    }
  }

  return (
    <div className="pane">
      <Card>
        <Row
          label="Moteur de transcription"
          hint="Local : rien ne sort de la machine. Cloud : plus rapide et plus précis, facturé à l'usage."
        >
          <Segmented<SttBackend>
            value={config.stt.backend}
            options={[
              { value: "local", label: "Local" },
              { value: "cloud", label: "Cloud" },
            ]}
            onChange={(backend) => patch({ ...config, stt: { ...config.stt, backend } })}
          />
        </Row>
      </Card>

      {config.stt.backend === "local" && (
        <Card
          title="Modèle local"
          description="whisper.cpp, exécuté sur ton processeur. Choisir un modèle le charge aussitôt : la dictée suivante l'utilise, sans redémarrer l'application."
        >
          <ModelPicker
            config={config}
            patch={patch}
            notify={notify}
            askConfirm={askConfirm}
          />
          <Row
            label="Fils d'exécution"
            hint={`Cœurs alloués à la transcription, ${MAX_STT_THREADS} au maximum : au-delà, le modèle est limité par la mémoire, pas par le processeur.`}
          >
            <NumberField
              value={config.stt.local.threads}
              min={1}
              max={MAX_STT_THREADS}
              onChange={(threads) =>
                patch({ ...config, stt: { ...config.stt, local: { ...config.stt.local, threads } } })
              }
            />
          </Row>
        </Card>
      )}

      {config.stt.backend === "cloud" && (
        <Card
          title="API compatible OpenAI"
          description="La clé est rangée dans le trousseau système, jamais dans le fichier de configuration."
        >
          <Row label="URL de base">
            <input
              type="text"
              className="w-lg mono"
              value={config.stt.cloud.base_url}
              onChange={(event) =>
                patch({
                  ...config,
                  stt: {
                    ...config.stt,
                    cloud: { ...config.stt.cloud, base_url: event.target.value },
                  },
                })
              }
            />
          </Row>
          <Row label="Modèle">
            <input
              type="text"
              className="w-md mono"
              value={config.stt.cloud.model}
              onChange={(event) =>
                patch({
                  ...config,
                  stt: { ...config.stt, cloud: { ...config.stt.cloud, model: event.target.value } },
                })
              }
            />
          </Row>
          <Row
            label="Clé API"
            hint={
              apiKeySet
                ? "Une clé est enregistrée. Elle ne peut pas être relue, seulement remplacée."
                : "Sans clé, le moteur cloud renverra une erreur d'authentification."
            }
          >
            {editingKey || apiKeySet === false ? (
              <>
                <input
                  type="password"
                  className="w-md mono"
                  placeholder="sk-…"
                  value={apiKeyInput}
                  onChange={(event) => setApiKeyInput(event.target.value)}
                  onKeyDown={(event) => {
                    if (event.key === "Enter") saveApiKey();
                  }}
                />
                <button
                  type="button"
                  className="btn primary"
                  onClick={saveApiKey}
                  disabled={!apiKeyInput.trim()}
                >
                  Enregistrer
                </button>
              </>
            ) : (
              <>
                <Badge tone={apiKeySet ? "ok" : "neutral"}>
                  {apiKeySet === null ? "vérification…" : "clé enregistrée"}
                </Badge>
                <button type="button" className="btn" onClick={() => setEditingKey(true)}>
                  Remplacer
                </button>
              </>
            )}
          </Row>
        </Card>
      )}
    </div>
  );
}

/** Décrit en toutes lettres où la barre se trouve. Sa position n'est plus
 * un réglage qu'on choisit ici mais le résultat d'un geste (on l'attrape par
 * son bouton micro et on la pose) : ces réglages en rendent compte, et
 * offrent de la rapatrier si elle a fini quelque part d'introuvable — sur un
 * écran débranché depuis, typiquement. */
function positionLabel(ui: UiConfig): string {
  const screen = ui.monitor ? `${ui.monitor} · ` : "";
  if (!ui.offset) {
    return `${screen}coin ${ANCHOR_LABELS[ui.anchor].toLowerCase()} · ${ui.margin_px} px des bords`;
  }
  const horizontal = ui.anchor.endsWith("right") ? "du bord droit" : "du bord gauche";
  const vertical = ui.anchor.startsWith("bottom") ? "du bas" : "du haut";
  return `${screen}${Math.round(ui.offset.x)} px ${horizontal} · ${Math.round(ui.offset.y)} px ${vertical}`;
}

/** La barre est-elle déjà à sa place d'origine ? Le bouton de rappel n'a
 * alors rien à faire. */
function isDefaultPosition(ui: UiConfig): boolean {
  return ui.anchor === "bottom_right" && ui.offset === null && ui.monitor === null;
}

export function OverlaySection({ config, patch, notify }: SectionProps) {
  const [installing, setInstalling] = useState(false);

  async function installShortcut() {
    setInstalling(true);
    try {
      await api.installGnomeShortcut();
      notify("Raccourci installé : Super + Maj + D bascule la dictée.");
    } catch (err) {
      notify(`Échec de l'installation : ${err}`, "error");
    } finally {
      setInstalling(false);
    }
  }

  return (
    <div className="pane">
      <Card>
        <Row
          label="Afficher la barre"
          hint="Sans elle, seuls le raccourci clavier et la pastille pilotent la dictée."
        >
          <Switch
            label="Afficher la barre flottante"
            checked={config.ui.overlay_enabled}
            onChange={(overlay_enabled) =>
              patch({ ...config, ui: { ...config.ui, overlay_enabled } })
            }
          />
        </Row>
        <Row
          label="Position"
          hint="Attrape le bouton micro et pose la barre où tu veux, sur n'importe quel écran. Relâchée près d'un bord, elle s'y aligne d'elle-même."
        >
          <Badge>{positionLabel(config.ui)}</Badge>
          <button
            type="button"
            className="btn"
            onClick={() =>
              patch({
                ...config,
                ui: { ...config.ui, anchor: "bottom_right", monitor: null, offset: null },
              })
            }
            disabled={isDefaultPosition(config.ui)}
          >
            Replacer en bas à droite
          </button>
        </Row>
        <Row
          label="Marge depuis le bord"
          hint="Distance à laquelle la barre se colle quand on la relâche près d'un bord. Utile pour dégager un dock ou une barre de tâches."
        >
          <NumberField
            value={config.ui.margin_px}
            onChange={(margin_px) => patch({ ...config, ui: { ...config.ui, margin_px } })}
          />
          <span className="unit">px</span>
        </Row>
        <Row
          label="Bip de début et de fin"
          hint="Confirme le démarrage sans avoir à regarder l'écran."
        >
          <Switch
            label="Bip de début et de fin"
            checked={config.ui.beep}
            onChange={(beep) => patch({ ...config, ui: { ...config.ui, beep } })}
          />
        </Row>
      </Card>

      <Card
        title="Raccourci clavier"
        description="Bascule la dictée depuis n'importe quelle application."
      >
        <Row
          label="Raccourci global"
          hint="Ajouté aux raccourcis personnalisés de GNOME. Modifiable ensuite dans les réglages du système."
        >
          <Badge>Super + Maj + D</Badge>
          <button type="button" className="btn" onClick={installShortcut} disabled={installing}>
            {installing ? "Installation…" : "Installer"}
          </button>
        </Row>
      </Card>

      <Card title="Sortie">
        <Row
          label="Copier dans le presse-papier"
          hint="Le texte est prêt à coller dès la fin de la dictée."
        >
          <Switch
            label="Copier dans le presse-papier"
            checked={config.output.clipboard}
            onChange={(clipboard) =>
              patch({ ...config, output: { ...config.output, clipboard } })
            }
          />
        </Row>
        <Row
          label="Collage automatique"
          hint="Indisponible sous Linux : demande une simulation de frappe que Wayland interdit."
          disabled
        >
          <Switch label="Collage automatique" checked={false} disabled onChange={() => {}} />
        </Row>
      </Card>
    </div>
  );
}

export function StorageSection({
  config,
  patch,
  notify,
  onCleared,
  askConfirm,
}: SectionProps & {
  onCleared: () => void;
  askConfirm: (options: {
    title: string;
    message: string;
    confirmLabel: string;
    onConfirm: () => void;
  }) => void;
}) {
  async function clearAll() {
    try {
      await api.clearHistory();
      notify("Historique et fichiers audio effacés.");
      onCleared();
    } catch (err) {
      notify(`Échec de l'effacement : ${err}`, "error");
    }
  }

  return (
    <div className="pane">
      <Card>
        <Row
          label="Conserver l'audio"
          hint="Permet de réécouter une dictée depuis l'historique. Sans ça, seul le texte est gardé."
        >
          <Switch
            label="Conserver l'audio"
            checked={config.storage.keep_audio}
            onChange={(keep_audio) =>
              patch({ ...config, storage: { ...config.storage, keep_audio } })
            }
          />
        </Row>
        <Row
          label="Suppression automatique"
          hint="Efface les dictées plus anciennes que ce délai. Vide, rien n'est jamais supprimé."
        >
          <NumberField
            value={config.storage.retention_days ?? 0}
            onChange={(days) =>
              patch({
                ...config,
                storage: { ...config.storage, retention_days: days > 0 ? days : null },
              })
            }
          />
          <span className="unit">jours</span>
        </Row>
      </Card>

      <Card title="Zone dangereuse" description="Ces actions sont irréversibles." danger>
        <Row
          label="Effacer tout l'historique"
          hint="Supprime toutes les dictées enregistrées et tous les fichiers audio associés."
        >
          <button
            type="button"
            className="btn danger"
            onClick={() =>
              askConfirm({
                title: "Effacer tout l'historique ?",
                message:
                  "Toutes les dictées et tous les fichiers audio seront supprimés définitivement. Cette action ne peut pas être annulée.",
                confirmLabel: "Tout effacer",
                onConfirm: clearAll,
              })
            }
          >
            Tout effacer
          </button>
        </Row>
      </Card>
    </div>
  );
}
