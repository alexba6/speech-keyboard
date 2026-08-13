import { useCallback, useEffect, useRef, useState, type ReactElement } from "react";
import { listen } from "@tauri-apps/api/event";
import * as api from "./api";
import type { Config } from "./types";
import { AudioSection, EngineSection, OverlaySection, StorageSection } from "./sections";
import { HistoryTab } from "./HistoryTab";
import {
  ConfirmDialog,
  EngineIcon,
  HistoryIcon,
  MicIcon,
  OverlayIcon,
  StorageIcon,
  Toast,
} from "./ui";
import "./settings.css";

type Pane = "audio" | "engine" | "overlay" | "storage" | "history";

const PANES: {
  id: Pane;
  label: string;
  title: string;
  subtitle: string;
  icon: () => ReactElement;
  group: "settings" | "data";
}[] = [
  {
    id: "audio",
    label: "Audio",
    title: "Audio",
    subtitle: "Langue de dictée, micro et découpage de la parole.",
    icon: MicIcon,
    group: "settings",
  },
  {
    id: "engine",
    label: "Moteur",
    title: "Moteur",
    subtitle: "Où et comment l'audio est transformé en texte.",
    icon: EngineIcon,
    group: "settings",
  },
  {
    id: "overlay",
    label: "Barre flottante",
    title: "Barre flottante",
    subtitle: "Apparence de la barre, raccourci global et sortie du texte.",
    icon: OverlayIcon,
    group: "settings",
  },
  {
    id: "storage",
    label: "Stockage",
    title: "Stockage",
    subtitle: "Ce qui est conservé sur le disque, et pour combien de temps.",
    icon: StorageIcon,
    group: "settings",
  },
  {
    id: "history",
    label: "Historique",
    title: "Historique",
    subtitle: "Toutes tes dictées, réécoutables et recopiables.",
    icon: HistoryIcon,
    group: "data",
  },
];

/** Délai avant écriture après une modification. Assez court pour que rien ne
 * soit perdu en fermant la fenêtre dans la foulée, assez long pour ne pas
 * écrire le fichier de configuration à chaque frappe dans un champ texte. */
const AUTOSAVE_DELAY_MS = 400;

type DaemonState = "idle" | "recording" | "transcribing";

const STATE_LABELS: Record<DaemonState, string> = {
  idle: "Prêt",
  recording: "Enregistrement",
  transcribing: "Transcription",
};

interface ConfirmOptions {
  title: string;
  message: string;
  confirmLabel: string;
  onConfirm: () => void;
}

export function SettingsApp() {
  const [pane, setPane] = useState<Pane>("audio");
  const [config, setConfig] = useState<Config | null>(null);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [saveState, setSaveState] = useState<"idle" | "saving" | "saved">("idle");
  const [toast, setToast] = useState<{ message: string; tone: "ok" | "error" } | null>(null);
  const [confirm, setConfirm] = useState<ConfirmOptions | null>(null);
  const [daemonState, setDaemonState] = useState<DaemonState>("idle");
  const [historyKey, setHistoryKey] = useState(0);

  const saveTimer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const savedTimer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const toastTimer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);

  const notify = useCallback((message: string, tone: "ok" | "error" = "ok") => {
    setToast({ message, tone });
    clearTimeout(toastTimer.current);
    toastTimer.current = setTimeout(() => setToast(null), tone === "error" ? 5000 : 2600);
  }, []);

  useEffect(() => {
    api
      .getSettings()
      .then(setConfig)
      .catch((err) => setLoadError(String(err)));
  }, []);

  // Ouverture ciblée depuis le menu de la zone de notification (`tray.rs`).
  useEffect(() => {
    const unlisten = listen<"settings" | "history">("open-tab", (event) =>
      setPane(event.payload === "history" ? "history" : "audio"),
    );
    return () => {
      unlisten.then((stop) => stop());
    };
  }, []);

  // État du daemon repris dans le pied de la barre latérale : la fenêtre de
  // réglages peut rester ouverte pendant une dictée, autant y voir ce qui se
  // passe sans revenir à la barre flottante.
  useEffect(() => {
    const unlisten = listen<{ type: string; state?: DaemonState }>("wf-event", (event) => {
      if (event.payload.type === "state_changed" && event.payload.state) {
        setDaemonState(event.payload.state);
      }
    });
    return () => {
      unlisten.then((stop) => stop());
    };
  }, []);

  useEffect(
    () => () => {
      clearTimeout(saveTimer.current);
      clearTimeout(savedTimer.current);
      clearTimeout(toastTimer.current);
    },
    [],
  );

  /** Applique une modification et l'enregistre sans intervention : le daemon
   * recharge sa configuration à chaud, il n'y a donc rien à valider. Le
   * témoin en haut à droite est le seul retour visuel. */
  const patch = useCallback(
    (next: Config) => {
      setConfig(next);
      setSaveState("saving");
      clearTimeout(saveTimer.current);
      clearTimeout(savedTimer.current);
      saveTimer.current = setTimeout(async () => {
        try {
          await api.saveSettings(next);
          setSaveState("saved");
          savedTimer.current = setTimeout(() => setSaveState("idle"), 1600);
        } catch (err) {
          setSaveState("idle");
          notify(`Échec de l'enregistrement : ${err}`, "error");
        }
      }, AUTOSAVE_DELAY_MS);
    },
    [notify],
  );

  const askConfirm = useCallback((options: ConfirmOptions) => setConfirm(options), []);

  const current = PANES.find((entry) => entry.id === pane) ?? PANES[0];

  function renderPane() {
    if (pane === "history") {
      return <HistoryTab key={historyKey} notify={notify} askConfirm={askConfirm} />;
    }
    if (loadError) {
      return (
        <div className="error-box">
          <strong>Impossible de charger les réglages</strong>
          {loadError}
        </div>
      );
    }
    if (!config) {
      return (
        <>
          <div className="skeleton" />
          <div className="skeleton" />
          <div className="skeleton" />
        </>
      );
    }
    const props = { config, patch, notify };
    switch (pane) {
      case "audio":
        return <AudioSection {...props} />;
      case "engine":
        return <EngineSection {...props} />;
      case "overlay":
        return <OverlaySection {...props} />;
      case "storage":
        return (
          <StorageSection
            {...props}
            askConfirm={askConfirm}
            onCleared={() => setHistoryKey((key) => key + 1)}
          />
        );
    }
  }

  function navGroup(group: "settings" | "data") {
    return (
      <nav className="nav">
        {PANES.filter((entry) => entry.group === group).map((entry) => {
          const Icon = entry.icon;
          return (
            <button
              key={entry.id}
              type="button"
              className={entry.id === pane ? "active" : ""}
              onClick={() => setPane(entry.id)}
            >
              <Icon />
              {entry.label}
            </button>
          );
        })}
      </nav>
    );
  }

  return (
    <div className="app">
      <aside className="side">
        <div className="brand">
          <span className="brand-mark">
            <MicIcon />
          </span>
          <span>
            <div className="brand-name">Speech Keyboard</div>
            <div className="brand-version">0.1.0</div>
          </span>
        </div>

        <div className="nav-label">Réglages</div>
        {navGroup("settings")}
        <div className="nav-label">Données</div>
        {navGroup("data")}

        <div className="side-foot">
          <div className="state-line">
            <span className={`state-pill ${daemonState}`} />
            {STATE_LABELS[daemonState]}
          </div>
        </div>
      </aside>

      <div className="main">
        <div className="head">
          <div>
            <h1>{current.title}</h1>
            <p>{current.subtitle}</p>
          </div>
          <span
            className={`saved ${saveState === "idle" ? "" : "visible"} ${
              saveState === "saving" ? "saving" : ""
            }`}
          >
            {saveState === "saved" && (
              <svg viewBox="0 0 24 24" aria-hidden="true">
                <path d="M5 12.5 10 17.5 19 7.5" />
              </svg>
            )}
            {saveState === "saving" ? "enregistrement…" : "enregistré"}
          </span>
        </div>

        <div className="scroll">{renderPane()}</div>
      </div>

      {confirm && (
        <ConfirmDialog
          title={confirm.title}
          message={confirm.message}
          confirmLabel={confirm.confirmLabel}
          onCancel={() => setConfirm(null)}
          onConfirm={() => {
            confirm.onConfirm();
            setConfirm(null);
          }}
        />
      )}

      {toast && <Toast message={toast.message} tone={toast.tone} />}
    </div>
  );
}
