import { useEffect, useMemo, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import * as api from "./api";
import type { SessionRecord } from "./types";

const PAGE_SIZE = 50;
const WAVE_BARS = 52;

/** Dates relatives en deçà d'une journée : dans une liste consultée juste
 * après une dictée, « il y a 2 min » se lit plus vite qu'un horodatage. */
function formatWhen(unixSeconds: number): string {
  const date = new Date(unixSeconds * 1000);
  const elapsedMinutes = Math.round((Date.now() - date.getTime()) / 60000);
  if (elapsedMinutes < 1) return "à l'instant";
  if (elapsedMinutes < 60) return `il y a ${elapsedMinutes} min`;
  if (elapsedMinutes < 24 * 60) {
    const hours = Math.floor(elapsedMinutes / 60);
    return `il y a ${hours} h`;
  }
  return date.toLocaleString(undefined, {
    day: "numeric",
    month: "short",
    hour: "2-digit",
    minute: "2-digit",
  });
}

function formatDuration(ms: number): string {
  const total = Math.round(ms / 1000);
  const minutes = Math.floor(total / 60);
  const seconds = total % 60;
  return minutes > 0 ? `${minutes} min ${seconds}s` : `${seconds}s`;
}

function formatClock(seconds: number): string {
  if (!Number.isFinite(seconds)) return "0:00";
  const minutes = Math.floor(seconds / 60);
  const rest = Math.floor(seconds % 60);
  return `${minutes}:${String(rest).padStart(2, "0")}`;
}

function base64ToBytes(base64: string): Uint8Array {
  const binary = atob(base64);
  const bytes = new Uint8Array(binary.length);
  for (let i = 0; i < binary.length; i += 1) {
    bytes[i] = binary.charCodeAt(i);
  }
  return bytes;
}

/** Réduit le signal décodé à `WAVE_BARS` crêtes, normalisées sur la plus
 * forte : la forme d'onde reste lisible que la dictée ait été murmurée ou
 * criée, comme le vumètre de la barre flottante. */
function peaksFrom(buffer: AudioBuffer): number[] {
  const data = buffer.getChannelData(0);
  const perBar = Math.floor(data.length / WAVE_BARS) || 1;
  const peaks: number[] = [];
  for (let bar = 0; bar < WAVE_BARS; bar += 1) {
    let peak = 0;
    const start = bar * perBar;
    for (let i = start; i < start + perBar && i < data.length; i += 1) {
      const value = Math.abs(data[i]);
      if (value > peak) peak = value;
    }
    peaks.push(peak);
  }
  const loudest = Math.max(...peaks, 0.01);
  return peaks.map((peak) => Math.max(0.06, peak / loudest));
}

function AudioPlayer({ audioPath }: { audioPath: string }) {
  const [url, setUrl] = useState<string | null>(null);
  const [peaks, setPeaks] = useState<number[] | null>(null);
  const [loading, setLoading] = useState(false);
  const [playing, setPlaying] = useState(false);
  const [position, setPosition] = useState(0);
  const [duration, setDuration] = useState(0);
  const audioRef = useRef<HTMLAudioElement | null>(null);

  // L'objet URL référence un Blob : le révoquer à la destruction, sinon
  // chaque écoute laisse le WAV entier en mémoire jusqu'au rechargement de
  // la fenêtre.
  useEffect(
    () => () => {
      if (url) URL.revokeObjectURL(url);
    },
    [url],
  );

  async function load() {
    setLoading(true);
    try {
      const bytes = base64ToBytes(await api.readAudio(audioPath));
      setUrl(URL.createObjectURL(new Blob([bytes], { type: "audio/wav" })));
      try {
        const context = new AudioContext();
        const decoded = await context.decodeAudioData(bytes.slice().buffer);
        setPeaks(peaksFrom(decoded));
        setDuration(decoded.duration);
        await context.close();
      } catch {
        // Décodage impossible : on garde la lecture, avec une piste plate.
        setPeaks(new Array(WAVE_BARS).fill(0.18));
      }
    } finally {
      setLoading(false);
    }
  }

  useEffect(() => {
    if (!url || !audioRef.current) return;
    audioRef.current.play().then(
      () => setPlaying(true),
      () => setPlaying(false),
    );
  }, [url]);

  function toggle() {
    if (!url) {
      load();
      return;
    }
    const audio = audioRef.current;
    if (!audio) return;
    if (audio.paused) {
      audio.play();
      setPlaying(true);
    } else {
      audio.pause();
      setPlaying(false);
    }
  }

  function seekTo(ratio: number) {
    const audio = audioRef.current;
    if (!audio || !Number.isFinite(audio.duration)) return;
    audio.currentTime = ratio * audio.duration;
    setPosition(audio.currentTime);
  }

  const progress = duration > 0 ? position / duration : 0;
  const bars = peaks ?? new Array(WAVE_BARS).fill(0.18);

  return (
    <div className="player">
      <button
        type="button"
        className="play-btn"
        onClick={toggle}
        disabled={loading}
        aria-label={playing ? "Mettre en pause" : "Écouter"}
      >
        {playing ? (
          <svg viewBox="0 0 12 12" aria-hidden="true">
            <rect x="2" y="1.5" width="3" height="9" rx="1" />
            <rect x="7" y="1.5" width="3" height="9" rx="1" />
          </svg>
        ) : (
          <svg viewBox="0 0 12 12" aria-hidden="true">
            <path d="M3 1.5 10 6l-7 4.5z" />
          </svg>
        )}
      </button>

      <button
        type="button"
        className="track"
        aria-label="Position de lecture"
        onClick={(event) => {
          const rect = event.currentTarget.getBoundingClientRect();
          seekTo((event.clientX - rect.left) / rect.width);
        }}
      >
        {bars.map((height, index) => (
          <span
            key={index}
            className={index / bars.length < progress ? "played" : ""}
            style={{ transform: `scaleY(${height})` }}
          />
        ))}
      </button>

      <span className="track-time">
        {url ? `${formatClock(position)} / ${formatClock(duration)}` : loading ? "chargement…" : ""}
      </span>

      {url && (
        <audio
          ref={audioRef}
          src={url}
          onTimeUpdate={(event) => setPosition(event.currentTarget.currentTime)}
          onLoadedMetadata={(event) => {
            if (Number.isFinite(event.currentTarget.duration)) {
              setDuration(event.currentTarget.duration);
            }
          }}
          onEnded={() => {
            setPlaying(false);
            setPosition(0);
          }}
        />
      )}
    </div>
  );
}

function Entry({
  record,
  onDeleted,
  notify,
  askConfirm,
}: {
  record: SessionRecord;
  onDeleted: (id: string) => void;
  notify: (message: string, tone?: "ok" | "error") => void;
  askConfirm: (options: {
    title: string;
    message: string;
    confirmLabel: string;
    onConfirm: () => void;
  }) => void;
}) {
  const [showPlayer, setShowPlayer] = useState(false);

  async function copyText() {
    await navigator.clipboard.writeText(record.text);
    notify("Texte copié dans le presse-papier.");
  }

  async function remove() {
    try {
      await api.deleteHistoryEntry(record.id);
      onDeleted(record.id);
    } catch (err) {
      notify(`Échec de la suppression : ${err}`, "error");
    }
  }

  return (
    <div className="entry">
      <div className="entry-top">
        <span className="entry-when">{formatWhen(record.created_at)}</span>
        <span className="entry-sep">·</span>
        <span className="entry-meta">{formatDuration(record.duration_ms)}</span>
        <span className="entry-sep">·</span>
        <span className="entry-meta">{record.engine}</span>
        <span className="entry-actions">
          {record.audio_path && !showPlayer && (
            <button
              type="button"
              className="icon-btn"
              title="Écouter"
              onClick={() => setShowPlayer(true)}
            >
              <svg viewBox="0 0 24 24" aria-hidden="true">
                <path d="M5 3.5 19 12 5 20.5z" />
              </svg>
            </button>
          )}
          <button type="button" className="icon-btn" title="Copier" onClick={copyText}>
            <svg viewBox="0 0 24 24" aria-hidden="true">
              <rect x="9" y="9" width="11" height="11" rx="2" />
              <path d="M5 15V5a2 2 0 0 1 2-2h8" />
            </svg>
          </button>
          <button
            type="button"
            className="icon-btn danger"
            title="Supprimer"
            onClick={() =>
              askConfirm({
                title: "Supprimer cette dictée ?",
                message:
                  "Le texte et l'éventuel fichier audio seront supprimés définitivement de l'historique.",
                confirmLabel: "Supprimer",
                onConfirm: remove,
              })
            }
          >
            <svg viewBox="0 0 24 24" aria-hidden="true">
              <path d="M4 7h16M9 7V5h6v2M6 7l1 13h10l1-13" />
            </svg>
          </button>
        </span>
      </div>

      <p className="entry-text">{record.text}</p>

      {showPlayer && record.audio_path && <AudioPlayer audioPath={record.audio_path} />}
    </div>
  );
}

export function HistoryTab({
  notify,
  askConfirm,
}: {
  notify: (message: string, tone?: "ok" | "error") => void;
  askConfirm: (options: {
    title: string;
    message: string;
    confirmLabel: string;
    onConfirm: () => void;
  }) => void;
}) {
  const [records, setRecords] = useState<SessionRecord[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [query, setQuery] = useState("");
  const [hasMore, setHasMore] = useState(false);
  const [loadingMore, setLoadingMore] = useState(false);

  function load() {
    api
      .listHistory(PAGE_SIZE, 0)
      .then((rows) => {
        setRecords(rows);
        setHasMore(rows.length === PAGE_SIZE);
      })
      .catch((err) => setError(String(err)));
  }

  useEffect(() => {
    load();
    const unlisten = listen<{ type: string }>("wf-event", (event) => {
      if (event.payload.type === "session_ended") {
        load();
      }
    });
    return () => {
      unlisten.then((stop) => stop());
    };
  }, []);

  /** Pagination réelle : l'ancienne version demandait toujours les 100
   * premières lignes, rendant tout le reste de l'historique inaccessible. */
  async function loadMore() {
    if (!records) return;
    setLoadingMore(true);
    try {
      const rows = await api.listHistory(PAGE_SIZE, records.length);
      setRecords([...records, ...rows]);
      setHasMore(rows.length === PAGE_SIZE);
    } catch (err) {
      notify(`Échec du chargement : ${err}`, "error");
    } finally {
      setLoadingMore(false);
    }
  }

  const filtered = useMemo(() => {
    if (!records) return null;
    const needle = query.trim().toLowerCase();
    if (!needle) return records;
    return records.filter((record) => record.text.toLowerCase().includes(needle));
  }, [records, query]);

  if (error) {
    return (
      <div className="error-box">
        <strong>Impossible de charger l'historique</strong>
        {error}
      </div>
    );
  }

  return (
    <div className="pane">
      <div className="search">
        <svg viewBox="0 0 24 24" aria-hidden="true">
          <circle cx="11" cy="11" r="7" />
          <path d="m16.5 16.5 4 4" />
        </svg>
        <input
          type="text"
          placeholder="Rechercher dans les dictées…"
          value={query}
          onChange={(event) => setQuery(event.target.value)}
        />
        {filtered && (
          <span className="search-count">
            {query.trim()
              ? `${filtered.length} résultat${filtered.length > 1 ? "s" : ""}`
              : `${records?.length ?? 0} dictée${(records?.length ?? 0) > 1 ? "s" : ""}`}
          </span>
        )}
      </div>

      {!filtered && (
        <>
          <div className="skeleton" />
          <div className="skeleton" />
          <div className="skeleton" />
        </>
      )}

      {filtered && filtered.length === 0 && (
        <p className="placeholder">
          {query.trim()
            ? "Aucune dictée ne correspond à cette recherche."
            : "Aucune dictée pour le moment. Lance-en une avec Super + Maj + D."}
        </p>
      )}

      {filtered?.map((record) => (
        <Entry
          key={record.id}
          record={record}
          notify={notify}
          askConfirm={askConfirm}
          onDeleted={(id) =>
            setRecords((current) => current?.filter((row) => row.id !== id) ?? null)
          }
        />
      ))}

      {filtered && !query.trim() && hasMore && (
        <button type="button" className="btn" onClick={loadMore} disabled={loadingMore}>
          {loadingMore ? "Chargement…" : "Charger les dictées plus anciennes"}
        </button>
      )}
    </div>
  );
}
