import { useCallback, useEffect, useRef, useState, type ReactElement } from "react";
import { listen } from "@tauri-apps/api/event";
import * as api from "./api";
import type { Config } from "./types";
import { AudioSection, EngineSection, OverlaySection, StorageSection } from "./sections";
import { HistoryTab } from "./HistoryTab";
import { StatsTab } from "./StatsTab";
import {
  ConfirmDialog,
  EngineIcon,
  HistoryIcon,
  MicIcon,
  OverlayIcon,
  StatsIcon,
  StorageIcon,
  Toast,
} from "./ui";
import "./settings.css";

type Pane = "audio" | "engine" | "overlay" | "storage" | "stats" | "history";

const PANES: {
  id: Pane;
  label: string;
  title: string;
  subtitle: string;
  icon: () => ReactElement;
  group: "settings" | "data";
}[] = [
  {
    id: "stats",
    label: "Statistiques",
    title: "Statistiques",
    subtitle: "Ce que ta voix a produit, jour après jour.",
    icon: StatsIcon,
    group: "data",
  },
  {
    id: "history",
    label: "Historique",
    title: "Historique",
    subtitle: "Toutes tes dictées, réécoutables et recopiables.",
    icon: HistoryIcon,
    group: "data",
  },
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
];

/** Délai avant écriture après une modification. Assez court pour que rien ne
 * soit perdu en fermant la fenêtre dans la foulée, assez long pour ne pas
 * écrire le fichier de configuration à chaque frappe dans un champ texte. */
const AUTOSAVE_DELAY_MS = 400;

type DaemonState = "idle" | "recording" | "transcribing";

/** État affiché par la pastille du pied de barre latérale. Ce n'est pas
 * exactement l'état du daemon : tant que le moteur n'est pas chargé, aucune
 * dictée n'est possible, et annoncer « Prêt » serait faux — c'est ce que
 * disent les deux états supplémentaires, avec leur propre couleur (bleu),
 * distincte du vert/rouge/orange de la dictée. */
type PillState = DaemonState | "preparing" | "unavailable";

const STATE_LABELS: Record<PillState, string> = {
  preparing: "Préparation…",
  unavailable: "Moteur indisponible",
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
  const [pane, setPane] = useState<Pane>("stats");
  const [config, setConfig] = useState<Config | null>(null);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [saveState, setSaveState] = useState<"idle" | "saving" | "saved">("idle");
  const [toast, setToast] = useState<{ message: string; tone: "ok" | "error" } | null>(null);
  const [confirm, setConfirm] = useState<ConfirmOptions | null>(null);
  const [daemonState, setDaemonState] = useState<DaemonState>("idle");
  const [engineState, setEngineState] = useState<"loading" | "ready" | "failed">("loading");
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

  // La barre écrit elle-même sa position dans le fichier de configuration
  // quand on la déplace à la souris. Sans cette reprise, le formulaire
  // garderait l'ancienne — et le prochain réglage modifié ici la réécrirait
  // par-dessus, ramenant la barre d'où elle vient. `setConfig` seul, sans
  // `patch` : il n'y a rien à réenregistrer, c'est déjà sur le disque.
  useEffect(() => {
    type Moved = Pick<Config["ui"], "anchor" | "monitor" | "offset">;
    const unlisten = listen<Moved>("overlay-moved", ({ payload }) =>
      setConfig((current) => current && { ...current, ui: { ...current.ui, ...payload } }),
    );
    return () => {
      unlisten.then((stop) => stop());
    };
  }, []);

  // État du daemon repris dans le pied de la barre latérale : la fenêtre de
  // réglages peut rester ouverte pendant une dictée, autant y voir ce qui se
  // passe sans revenir à la barre flottante.
  useEffect(() => {
    type Payload = {
      type: string;
      state?: DaemonState;
      status?: { state: "loading" | "ready" | "failed" };
    };
    // Un événement reçu avant la réponse à l'instantané est plus récent
    // qu'elle : l'instantané est alors ignoré (cf. `App.tsx`).
    let engineEventSeen = false;
    const unlisten = listen<Payload>("wf-event", (event) => {
      if (event.payload.type === "state_changed" && event.payload.state) {
        setDaemonState(event.payload.state);
      }
      if (event.payload.type === "engine_status" && event.payload.status) {
        engineEventSeen = true;
        setEngineState(event.payload.status.state);
      }
    });
    // Instantané lu après l'abonnement, pour ne pas manquer un changement
    // survenu pendant son enregistrement (cf. la même précaution dans
    // `App.tsx`).
    unlisten.then(() => {
      api
        .engineStatus()
        .then((status) => {
          if (!engineEventSeen) setEngineState(status.state);
        })
        .catch(() => {
          // Daemon pas encore publié : son premier événement donnera l'état.
        });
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

  // La disponibilité du moteur prime sur l'état de la session : sans moteur,
  // il n'y a pas de dictée à décrire.
  const pillState: PillState =
    engineState === "ready"
      ? daemonState
      : engineState === "failed"
        ? "unavailable"
        : "preparing";

  function renderPane() {
    if (pane === "history") {
      return <HistoryTab key={historyKey} notify={notify} askConfirm={askConfirm} />;
    }
    if (pane === "stats") {
      // Les métriques s'affichent sans attendre la configuration (page
      // d'ouverture) : le symbole de devise par défaut tient jusqu'à ce
      // qu'elle arrive.
      return (
        <StatsTab
          notify={notify}
          askConfirm={askConfirm}
          currency={config?.stt.cloud.currency ?? "€"}
        />
      );
    }
    if (loadError) {
      return (
        <div className="pane">
          <div className="error-box">
            <strong>Impossible de charger les réglages</strong>
            {loadError}
          </div>
        </div>
      );
    }
    if (!config) {
      return (
        <div className="pane">
          <div className="skeleton" />
          <div className="skeleton" />
          <div className="skeleton" />
        </div>
      );
    }
    const props = { config, patch, notify };
    switch (pane) {
      case "audio":
        return <AudioSection {...props} />;
      case "engine":
        return <EngineSection {...props} askConfirm={askConfirm} />;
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

        <div className="nav-label">Données</div>
        {navGroup("data")}
        <div className="nav-label">Réglages</div>
        {navGroup("settings")}

        <div className="side-foot">
          <div className="state-line">
            <span className={`state-pill ${pillState}`} />
            {STATE_LABELS[pillState]}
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
