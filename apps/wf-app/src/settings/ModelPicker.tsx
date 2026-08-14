/** Choix du modèle local : catalogue, état du disque, et surtout ce que le
 * daemon a réellement chargé en mémoire.
 *
 * La distinction configuration / moteur chargé structure tout ce fichier.
 * `stt.local.model` n'est qu'un souhait : entre le clic et le modèle en RAM
 * il y a un téléchargement possible et quelques secondes de chargement, et
 * ça peut échouer. Une liste qui n'afficherait que la configuration
 * mentirait — c'est exactement le défaut qu'avait le `<select>` précédent,
 * qui laissait croire qu'un changement de modèle avait pris effet alors que
 * le daemon gardait l'ancien jusqu'au redémarrage. */

import { useCallback, useEffect, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import * as api from "./api";
import type { Config, DownloadProgress, EngineStatus, ModelEntry, ModelsInfo } from "./types";
import { Badge } from "./ui";

/** Tailles affichées comme le gestionnaire de fichiers de GNOME : base 1000,
 * pour que « 574 Mo » ici corresponde à « 574 Mo » dans Nautilus. */
function formatBytes(bytes: number): string {
  if (bytes >= 1_000_000_000) return `${(bytes / 1_000_000_000).toFixed(1).replace(".", ",")} Go`;
  return `${Math.round(bytes / 1_000_000)} Mo`;
}

function formatDuration(ms: number): string {
  if (ms < 1000) return `${ms} ms`;
  return `${(ms / 1000).toFixed(1).replace(".", ",")} s`;
}

/** Jauge à cinq crans pour la vitesse et la qualité. Deux chiffres relatifs
 * valent mieux qu'une promesse en millisecondes qui dépend de la machine :
 * le vrai débit mesuré est affiché à part, pour le modèle chargé. */
function Meter({ value, label }: { value: number; label: string }) {
  return (
    <span className="meter" title={`${label} : ${value}/5`} aria-label={`${label} ${value} sur 5`}>
      <span className="meter-label">{label}</span>
      {[1, 2, 3, 4, 5].map((step) => (
        <i key={step} className={step <= value ? "on" : ""} />
      ))}
    </span>
  );
}

/** Bandeau d'état du moteur : la réponse à « qu'est-ce qui tourne, là,
 * maintenant ? ». */
function EngineStrip({
  status,
  onRetry,
}: {
  status: EngineStatus | null;
  onRetry: () => void;
}) {
  if (!status) {
    return (
      <div className="engine-strip">
        <span className="engine-dot loading" />
        <div className="engine-lines">
          <div className="engine-title">état du moteur indisponible</div>
        </div>
      </div>
    );
  }

  const facts: string[] = [];
  if (status.model_bytes !== null) facts.push(`${formatBytes(status.model_bytes)} sur le disque`);
  if (status.load_ms !== null) facts.push(`chargé en ${formatDuration(status.load_ms)}`);
  if (status.process_rss_bytes !== null) {
    facts.push(`${formatBytes(status.process_rss_bytes)} en mémoire (processus entier)`);
  }
  if (status.realtime_factor !== null) {
    facts.push(
      `${status.realtime_factor.toFixed(1).replace(".", ",")}× le temps réel sur ${
        status.segments
      } segment${status.segments > 1 ? "s" : ""}`,
    );
  }

  // Un moteur « prêt » mais périmé, c'est le court instant entre le choix
  // d'un modèle et la fin de son chargement : l'ancien transcrit encore.
  const pending = status.state === "ready" && status.stale;
  const tone = status.state === "failed" ? "failed" : pending ? "pending" : status.state;
  const title =
    status.state === "loading"
      ? `chargement de ${status.engine}…`
      : status.state === "failed"
        ? `échec du chargement de ${status.engine}`
        : status.engine;

  return (
    <div className="engine-strip">
      <span className={`engine-dot ${tone}`} />
      <div className="engine-lines">
        <div className="engine-title mono">{title}</div>
        {status.state === "failed" && status.message && (
          <div className="engine-error">{status.message}</div>
        )}
        {status.state !== "failed" && facts.length > 0 && (
          <div className="engine-facts">{facts.join(" · ")}</div>
        )}
        {pending && <div className="engine-facts">le modèle choisi n'est pas encore chargé…</div>}
      </div>
      {status.state === "failed" && (
        <button type="button" className="btn" onClick={onRetry}>
          Réessayer
        </button>
      )}
    </div>
  );
}

export function ModelPicker({
  config,
  patch,
  notify,
  askConfirm,
}: {
  config: Config;
  patch: (next: Config) => void;
  notify: (message: string, tone?: "ok" | "error") => void;
  askConfirm: (options: {
    title: string;
    message: string;
    confirmLabel: string;
    onConfirm: () => void;
  }) => void;
}) {
  const [info, setInfo] = useState<ModelsInfo | null>(null);
  const [status, setStatus] = useState<EngineStatus | null>(null);
  const [progress, setProgress] = useState<Record<string, DownloadProgress>>({});
  const [busy, setBusy] = useState<string | null>(null);

  const selected = config.stt.local.model;

  const refresh = useCallback(() => {
    api.listModels().then(setInfo).catch(() => setInfo(null));
    api.engineStatus().then(setStatus).catch(() => setStatus(null));
  }, []);

  useEffect(refresh, [refresh, selected]);

  // Le daemon annonce chaque étape du chargement : c'est ce qui fait vivre le
  // bandeau sans interroger le backend en boucle.
  useEffect(() => {
    const unlisten = listen<{ type: string }>("wf-event", (event) => {
      if (event.payload.type === "engine_status") refresh();
    });
    return () => {
      unlisten.then((stop) => stop());
    };
  }, [refresh]);

  useEffect(() => {
    const unlisten = listen<DownloadProgress>("model-download", (event) =>
      setProgress((current) => ({ ...current, [event.payload.model]: event.payload })),
    );
    return () => {
      unlisten.then((stop) => stop());
    };
  }, []);

  // Le débit constaté et la mémoire résidente bougent pendant l'usage sans
  // qu'aucun événement ne le signale : un rafraîchissement lent suffit à les
  // garder justes sans donner l'impression d'un compteur qui s'agite.
  const refreshRef = useRef(refresh);
  refreshRef.current = refresh;
  useEffect(() => {
    const timer = setInterval(() => refreshRef.current(), 4000);
    return () => clearInterval(timer);
  }, []);

  function select(model: string) {
    patch({
      ...config,
      stt: { ...config.stt, local: { ...config.stt.local, model } },
    });
  }

  /** Un seul geste : télécharge puis, une fois le fichier complet,
   * sélectionne — ce qui déclenche le chargement côté daemon. La
   * sélection n'a lieu qu'après réussite, pour ne pas laisser la
   * configuration désigner un modèle absent. */
  async function downloadAndSelect(model: string) {
    setBusy(model);
    setProgress((current) => ({
      ...current,
      [model]: { model, received_bytes: 0, total_bytes: null },
    }));
    try {
      const completed = await api.downloadModel(model);
      if (completed) {
        notify("Modèle téléchargé.");
        select(model);
      } else {
        notify("Téléchargement annulé.");
      }
    } catch (err) {
      notify(`Échec du téléchargement : ${err}`, "error");
    } finally {
      setBusy(null);
      setProgress(({ [model]: _dropped, ...rest }) => rest);
      refresh();
    }
  }

  async function remove(model: ModelEntry) {
    try {
      await api.deleteModel(model.id);
      notify(`${model.label} supprimé du disque.`);
      refresh();
    } catch (err) {
      notify(`Échec de la suppression : ${err}`, "error");
    }
  }

  async function retry() {
    try {
      await api.reloadEngine();
    } catch (err) {
      notify(`Échec du rechargement : ${err}`, "error");
    }
  }

  return (
    <>
      <EngineStrip status={status} onRetry={retry} />

      <div className="model-list" role="radiogroup" aria-label="Modèle local">
        {info?.models.map((model) => {
          const downloading = progress[model.id] !== undefined;
          const download = progress[model.id];
          const percent =
            download?.total_bytes != null && download.total_bytes > 0
              ? Math.round((download.received_bytes / download.total_bytes) * 100)
              : null;

          return (
            <div
              key={model.id}
              className={`model ${model.id === selected ? "on" : ""}`}
              role="radio"
              aria-checked={model.id === selected}
              tabIndex={0}
              onClick={() => {
                if (busy || model.id === selected) return;
                if (model.downloaded) select(model.id);
                else downloadAndSelect(model.id);
              }}
              onKeyDown={(event) => {
                if (event.key === "Enter" || event.key === " ") {
                  event.preventDefault();
                  event.currentTarget.click();
                }
              }}
            >
              <span className="model-radio" />
              <div className="model-body">
                <div className="model-head">
                  <span className="model-name">{model.label}</span>
                  <span className="model-id mono">{model.id}</span>
                  {model.size_bytes !== null && (
                    <span className="model-size mono">
                      {model.downloaded ? "" : "≈ "}
                      {formatBytes(model.size_bytes)}
                    </span>
                  )}
                  {model.loaded && <Badge tone="ok">chargé en RAM</Badge>}
                  {!model.loaded && model.id === selected && status?.state === "failed" && (
                    <Badge tone="warn">échec</Badge>
                  )}
                  {!model.loaded && model.id === selected && status?.state !== "failed" && (
                    <Badge tone="prep">chargement…</Badge>
                  )}
                  {!model.downloaded && !downloading && <Badge>non téléchargé</Badge>}
                </div>
                <div className="model-note">{model.note}</div>
                {(model.speed !== null || model.accuracy !== null) && (
                  <div className="model-meters">
                    {model.speed !== null && <Meter value={model.speed} label="vitesse" />}
                    {model.accuracy !== null && <Meter value={model.accuracy} label="qualité" />}
                  </div>
                )}
                {downloading && (
                  <div className="model-progress">
                    <div className="bar">
                      <i style={percent === null ? undefined : { width: `${percent}%` }} />
                    </div>
                    <span className="mono">
                      {formatBytes(download.received_bytes)}
                      {download.total_bytes != null && ` / ${formatBytes(download.total_bytes)}`}
                      {percent !== null && ` · ${percent} %`}
                    </span>
                  </div>
                )}
              </div>
              <div className="model-actions">
                {downloading ? (
                  <button
                    type="button"
                    className="btn"
                    onClick={(event) => {
                      event.stopPropagation();
                      api.cancelModelDownload(model.id).catch(() => {});
                    }}
                  >
                    Annuler
                  </button>
                ) : !model.downloaded ? (
                  <button
                    type="button"
                    className="btn"
                    disabled={busy !== null}
                    onClick={(event) => {
                      event.stopPropagation();
                      downloadAndSelect(model.id);
                    }}
                  >
                    Télécharger
                  </button>
                ) : (
                  model.id !== selected && (
                    <button
                      type="button"
                      className="btn danger"
                      onClick={(event) => {
                        event.stopPropagation();
                        askConfirm({
                          title: `Supprimer ${model.label} ?`,
                          message: `Le fichier ${
                            model.size_bytes ? formatBytes(model.size_bytes) : ""
                          } sera effacé du disque. Il pourra être téléchargé de nouveau plus tard.`,
                          confirmLabel: "Supprimer",
                          onConfirm: () => remove(model),
                        });
                      }}
                    >
                      Supprimer
                    </button>
                  )
                )}
              </div>
            </div>
          );
        })}
      </div>

      {info && (
        <div className="model-foot">
          <span className="mono">{info.directory}</span>
          <span>{formatBytes(info.disk_bytes)} occupés par les modèles téléchargés</span>
        </div>
      )}
    </>
  );
}
