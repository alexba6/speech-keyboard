/** Page de métriques : les quatre
 * chiffres de tête, le calendrier d'activité (toujours 12 mois, indépendamment
 * du sélecteur de période — c'est l'identité de la page), son tiroir de
 * jour, le rythme (heures, jours de la semaine, longueur des dictées), la
 * répartition moteurs et les records. Toute l'agrégation vit côté Rust
 * (`wf_store::stats`) ; ce composant ne fait que mettre en forme ce que les
 * commandes Tauri renvoient.
 *
 * Le coût cloud n'apparaît que là où il a un sens : dans la carte des
 * moteurs, dans le tiroir d'un jour, et dans les records. Jamais en tuile de
 * tête — le moteur local est gratuit, et une jauge de dépense à zéro
 * permanente ne dirait rien. C'est une somme de coûts figés au tarif de leur
 * époque (voir `EngineBreakdown.cloud_cost_micros`), pas un recalcul : les
 * dictées antérieures au suivi des coûts sont signalées comme inconnues
 * plutôt que comptées pour zéro. */

import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import * as api from "./api";
import type {
  DayDetail,
  DayPoint,
  EngineBreakdown,
  ModelPerformance,
  ReliabilityBreakdown,
  StatsDetails,
  StatsOverview,
  StatsRangeId,
  StatsRecords,
} from "./types";
import { Card, Row, Segmented } from "./ui";

const RANGE_OPTIONS: { value: StatsRangeId; label: string }[] = [
  { value: "7d", label: "7 j" },
  { value: "30d", label: "30 j" },
  { value: "12m", label: "12 mois" },
  { value: "all", label: "Tout" },
];

type CalendarMetric = "words" | "count" | "speech_ms";
const METRIC_OPTIONS: { value: CalendarMetric; label: string }[] = [
  { value: "words", label: "Mots" },
  { value: "count", label: "Dictées" },
  { value: "speech_ms", label: "Durée" },
];

/** Base de conversion pour la tuile « temps économisé » : mots par minute
 * d'une frappe clavier moyenne. Pas encore un réglage : une constante assumée et affichée, pas un chiffre muet
 * caché dans le calcul. */
const TYPING_WPM = 40;

/** Semaines affichées au maximum : ~un an, comme le calendrier de
 * contributions dont s'inspire ce calendrier. Le nombre réellement affiché
 * s'adapte à la largeur disponible (voir `weeksToShow` dans `StatsTab`) —
 * ceci n'est qu'un plafond, jamais dépassé même sur une fenêtre très large. */
const MAX_WEEKS = 53;
/** Plancher : en dessous, le calendrier cesserait de raconter grand-chose.
 * Le défilement horizontal de `.heat-scroll` prend le relais sur une
 * fenêtre plus étroite que ça plutôt que de tasser les semaines. */
const MIN_WEEKS = 8;
/** Doit rester en phase avec la largeur de `.cell` + `.heat-grid` `gap` en
 * CSS : c'est le pas horizontal utilisé à la fois pour positionner les
 * étiquettes de mois (qui ne peuvent pas être des enfants du CSS Grid sans
 * casser l'alignement des semaines) et pour calculer combien de semaines
 * tiennent dans la largeur disponible. */
const CELL_PITCH_PX = 16;

const MONTHS = [
  "janv.",
  "févr.",
  "mars",
  "avr.",
  "mai",
  "juin",
  "juil.",
  "août",
  "sept.",
  "oct.",
  "nov.",
  "déc.",
];
const WEEKDAY_ROW_LABELS = ["", "mar", "", "jeu", "", "sam", ""];

// Lundi en premier (`local_dow = 0`), cohérent avec le reste de la page.
const WEEKDAY_LABELS = ["lun", "mar", "mer", "jeu", "ven", "sam", "dim"];
const DURATION_BUCKET_LABELS = ["< 10 s", "10–30 s", "30 s–2 min", "≥ 2 min"];

/** ≈ 340 mots par page A4 en police standard, interligne simple — une
 * conversion parlante pour le total de mots, pas une mesure précise. */
const WORDS_PER_PAGE = 340;

function isoDate(date: Date): string {
  const year = date.getFullYear();
  const month = String(date.getMonth() + 1).padStart(2, "0");
  const day = String(date.getDate()).padStart(2, "0");
  return `${year}-${month}-${day}`;
}

function formatWords(n: number): string {
  return n.toLocaleString("fr-FR");
}

function formatDuration(ms: number): string {
  const totalMinutes = Math.round(ms / 60_000);
  const hours = Math.floor(totalMinutes / 60);
  const minutes = totalMinutes % 60;
  return hours === 0 ? `${minutes} min` : `${hours} h ${String(minutes).padStart(2, "0")}`;
}

/** Un coût en micro-unités de devise (10⁻⁶ €), rendu lisible sans jamais
 * l'arrondir jusqu'à le faire disparaître : une dépense réelle affichée
 * « 0,00 € » se lirait comme « gratuit ». */
function formatCost(micros: number, currency: string): string {
  const value = micros / 1_000_000;
  if (micros > 0 && value < 0.001) return `< 0,001 ${currency}`;
  const formatted = value.toLocaleString("fr-FR", {
    minimumFractionDigits: 2,
    maximumFractionDigits: value < 1 ? 3 : 2,
  });
  return `${formatted} ${currency}`;
}

/** Réserve à afficher quand des dictées cloud n'ont pas de tarif enregistré
 * (antérieures au suivi des coûts) : le total montré est alors un minorant,
 * et le taire le ferait passer pour complet. `null` quand il n'y en a
 * aucune. */
function unpricedNote(count: number): string | null {
  if (count <= 0) return null;
  return count === 1
    ? "1 dictée cloud antérieure au suivi des coûts n'est pas comptée : son tarif n'a jamais été enregistré."
    : `${count} dictées cloud antérieures au suivi des coûts ne sont pas comptées : leur tarif n'a jamais été enregistré.`;
}

function formatDayLabel(date: Date): string {
  return date.toLocaleDateString("fr-FR", {
    weekday: "long",
    day: "numeric",
    month: "long",
    year: "numeric",
  });
}

function formatClock(unixSeconds: number): string {
  return new Date(unixSeconds * 1000).toLocaleTimeString("fr-FR", {
    hour: "2-digit",
    minute: "2-digit",
  });
}

/** Décrit la période réellement affichée par le calendrier, qui varie avec
 * la largeur disponible (voir `weeksToShow`) — jamais un « 12 derniers
 * mois » figé qui mentirait dès que la fenêtre est plus étroite. */
function periodLabel(weeks: number): string {
  return weeks >= 48 ? "12 derniers mois" : `${weeks} dernières semaines`;
}

/** Conversion parlante du total de mots : « 168 240 mots » ne dit rien à
 * personne, une poignée de pages A4 se visualise. Vide en dessous d'une
 * page pleine — la conversion n'apporte rien à ce stade. */
function pagesEquivalent(words: number): string {
  const pages = Math.round(words / WORDS_PER_PAGE);
  return pages > 0 ? `≈ ${pages.toLocaleString("fr-FR")} page${pages > 1 ? "s" : ""} A4` : "";
}

/** Grille Monday-first alignée sur `today` et large de `weeks` semaines : le
 * premier jour est toujours un lundi, donc jamais de case vide à gauche —
 * seulement, parfois, à droite (la semaine en cours, incomplète). */
function buildGridDays(today: Date, weeks: number): Date[] {
  const start = new Date(today);
  start.setDate(start.getDate() - (weeks * 7 - 1));
  start.setDate(start.getDate() - ((start.getDay() + 6) % 7));
  const days: Date[] = [];
  for (const cursor = new Date(start); cursor <= today; cursor.setDate(cursor.getDate() + 1)) {
    days.push(new Date(cursor));
  }
  return days;
}

/** Seuils par quantiles des jours actifs (jamais par division sur le
 * maximum, qui écraserait toute une année dans le premier palier dès qu'un
 * seul jour sort du lot). */
function quantileThresholds(values: number[]): [number, number, number, number] {
  if (values.length === 0) return [1, 2, 3, 4];
  const sorted = [...values].sort((a, b) => a - b);
  const at = (p: number) => sorted[Math.min(sorted.length - 1, Math.floor(sorted.length * p))];
  return [at(0.2), at(0.4), at(0.6), at(0.8)];
}

function levelFor(value: number, [t20, t40, t60, t80]: [number, number, number, number]): number {
  if (value <= 0) return 0;
  if (value <= t20) return 1;
  if (value <= t40) return 2;
  if (value <= t60) return 3;
  if (value <= t80) return 4;
  return 5;
}

function metricLabel(point: DayPoint, metric: CalendarMetric): string {
  switch (metric) {
    case "words":
      return `${formatWords(point.words)} mot${point.words > 1 ? "s" : ""}`;
    case "count":
      return `${point.count} dictée${point.count > 1 ? "s" : ""}`;
    case "speech_ms":
      return formatDuration(point.speech_ms);
  }
}

function cellAriaLabel(day: Date, point: DayPoint | undefined): string {
  const dateLabel = formatDayLabel(day);
  if (!point) return `${dateLabel}, aucune dictée`;
  return `${dateLabel}, ${point.count} dictée${point.count > 1 ? "s" : ""}, ${formatWords(point.words)} mots`;
}

function Kpi({
  label,
  value,
  unit,
  sub,
  accent,
}: {
  label: string;
  value: string;
  unit?: string;
  sub?: string;
  accent?: boolean;
}) {
  return (
    <div className={accent ? "kpi kpi-accent" : "kpi"}>
      <span className="kpi-label">{label}</span>
      <span className="kpi-val">
        {value}
        {unit && <span className="kpi-unit">{unit}</span>}
      </span>
      {sub && <span className="kpi-sub">{sub}</span>}
    </div>
  );
}

function KpiRow({ overview, range }: { overview: StatsOverview; range: StatsRangeId }) {
  const wordsDelta = (() => {
    if (overview.words_previous_period === null) return "depuis le début";
    if (overview.words_previous_period <= 0) return "pas de période précédente comparable";
    const pct = Math.round(
      ((overview.words_total - overview.words_previous_period) / overview.words_previous_period) *
        100,
    );
    return `${pct >= 0 ? "+" : ""}${pct} % vs période précédente`;
  })();

  const spokenMinutes = overview.speech_ms_total / 60_000;
  const savedMinutes = Math.max(0, overview.words_total / TYPING_WPM - spokenMinutes);
  const wpm = overview.speech_ms_total > 0 ? Math.round(overview.words_total / spokenMinutes) : null;

  return (
    <div className="kpis">
      <Kpi label="Mots dictés" value={formatWords(overview.words_total)} sub={wordsDelta} />
      <Kpi
        label="Temps économisé"
        value={formatDuration(savedMinutes * 60_000)}
        sub={`base frappe : ${TYPING_WPM} mots/min`}
      />
      <Kpi
        label="Débit moyen"
        value={wpm !== null ? String(wpm) : "—"}
        unit={wpm !== null ? "mots/min" : undefined}
        sub={overview.speech_ms_total > 0 ? `sur ${formatDuration(overview.speech_ms_total)} de parole` : "—"}
      />
      <Kpi
        label={range === "all" ? "Meilleure série" : "Série en cours"}
        value={String(range === "all" ? overview.longest_streak_days : overview.current_streak_days)}
        unit="jours"
        sub={`record : ${overview.longest_streak_days} jour${overview.longest_streak_days > 1 ? "s" : ""}`}
        accent
      />
    </div>
  );
}

/** Barres verticales à teinte unique : la forme de la distribution est
 * l'information, pas la palette (heures de la journée, jours de la semaine,
 * longueur des dictées). La barre de tête est simplement plus claire —
 * même famille de teinte que le reste, jamais une couleur à part — et
 * porte seule une légende, pour ne pas encombrer chaque barre d'un chiffre. */
function Bars({ values, labels, peakCaption }: { values: number[]; labels: string[]; peakCaption?: (index: number, value: number) => string }) {
  const max = Math.max(1, ...values);
  const peakIndex = values.indexOf(Math.max(...values));
  const hasData = values.some((v) => v > 0);
  return (
    <div className="bars">
      {values.map((value, index) => (
        <div key={index} className={`bar-col${hasData && index === peakIndex && value > 0 ? " peak" : ""}`}>
          <span className="bar-fill" style={{ height: `${Math.max(2, (value / max) * 100)}%` }} />
          <em>{labels[index]}</em>
        </div>
      ))}
      {hasData && peakCaption && (
        <span className="bars-caption">{peakCaption(peakIndex, values[peakIndex])}</span>
      )}
    </div>
  );
}

function Reliability({ reliability }: { reliability: ReliabilityBreakdown }) {
  const total = reliability.ok + reliability.empty + reliability.error;
  if (total === 0) return <p className="placeholder">Pas encore de dictée sur cette période.</p>;
  const pct = (n: number) => Math.round((n / total) * 100);
  return (
    <div className="reliability">
      <span className="reliability-item ok">
        <i />
        {pct(reliability.ok)} % aboutissent
      </span>
      <span className="reliability-item warn">
        <i />
        {pct(reliability.empty)} % vides
      </span>
      <span className="reliability-item live">
        <i />
        {pct(reliability.error)} % en échec
      </span>
    </div>
  );
}

/** Barre empilée à deux segments plutôt qu'un camembert : les valeurs se
 * lisent à côté, la longueur se compare d'un coup d'œil. Local en vert de
 * marque (le choix par défaut, gratuit), cloud en gris neutre — pas une
 * paire catégorielle validée séparément, une émphase délibérée sur le
 * chemin local. */
function EngineSplit({
  breakdown,
  currency,
}: {
  breakdown: EngineBreakdown;
  currency: string;
}) {
  const total = breakdown.local_words + breakdown.cloud_words;
  if (total === 0) return <p className="placeholder">Pas encore de dictée sur cette période.</p>;
  const unpriced = unpricedNote(breakdown.cloud_unpriced_sessions);
  return (
    <div className="engine-split">
      <div className="engine-split-bar">
        <span className="local" style={{ flexGrow: breakdown.local_words || 0.0001 }} />
        <span className="cloud" style={{ flexGrow: breakdown.cloud_words || 0.0001 }} />
      </div>
      <div className="engine-split-legend">
        <span>
          <i className="local" />
          Local — {formatWords(breakdown.local_words)} mots ({breakdown.local_sessions} dictée
          {breakdown.local_sessions > 1 ? "s" : ""})
        </span>
        <span>
          <i className="cloud" />
          Cloud — {formatWords(breakdown.cloud_words)} mots ({breakdown.cloud_sessions} dictée
          {breakdown.cloud_sessions > 1 ? "s" : ""})
        </span>
      </div>
      {/* Le coût ne s'affiche que s'il y a eu du cloud sur la période :
          sinon la ligne n'apprendrait rien qu'un « 0,00 € » trompeur, le
          local n'étant pas facturé du tout. */}
      {breakdown.cloud_sessions > 0 && (
        <p className="engine-split-cost">
          Coût estimé du cloud sur la période :{" "}
          <b>{formatCost(breakdown.cloud_cost_micros, currency)}</b>
        </p>
      )}
      {unpriced && <p className="drawer-ghost">{unpriced}</p>}
    </div>
  );
}

function ModelPerfList({ entries }: { entries: ModelPerformance[] }) {
  if (entries.length === 0) return null;
  return (
    <ul className="model-perf">
      {entries.map((entry) => {
        const factor = entry.compute_ms > 0 ? entry.speech_ms / entry.compute_ms : null;
        return (
          <li key={entry.model}>
            <span className="mono">{entry.model}</span>
            <span>{factor !== null ? `×${factor.toFixed(1)} temps réel` : "—"}</span>
          </li>
        );
      })}
    </ul>
  );
}

export function StatsTab({
  notify,
  askConfirm,
  currency,
}: {
  notify: (message: string, tone?: "ok" | "error") => void;
  askConfirm: (options: {
    title: string;
    message: string;
    confirmLabel: string;
    onConfirm: () => void;
  }) => void;
  /** Symbole de devise des réglages cloud. Cette page s'affiche avant que la
   * configuration ne soit chargée (c'est le tableau de bord d'ouverture) :
   * l'appelant retombe sur le symbole par défaut en attendant. */
  currency: string;
}) {
  const [range, setRange] = useState<StatsRangeId>("30d");
  const [metric, setMetric] = useState<CalendarMetric>("words");
  const [overview, setOverview] = useState<StatsOverview | null>(null);
  const [calendar, setCalendar] = useState<DayPoint[] | null>(null);
  const [details, setDetails] = useState<StatsDetails | null>(null);
  // Jamais bornés à une période (voir StatsRecords) : chargés une fois,
  // pas à chaque changement de `range`.
  const [records, setRecords] = useState<StatsRecords | null>(null);
  const [error, setError] = useState<string | null>(null);

  const [selectedDate, setSelectedDate] = useState<string | null>(null);
  const [dayDetail, setDayDetail] = useState<DayDetail | null | undefined>(undefined);
  const selectedDateRef = useRef<string | null>(null);
  useEffect(() => {
    selectedDateRef.current = selectedDate;
  }, [selectedDate]);

  const [tooltip, setTooltip] = useState<{ x: number; y: number; date: string; label: string } | null>(
    null,
  );
  const [focusedIndex, setFocusedIndex] = useState(0);
  const cellRefs = useRef<(HTMLButtonElement | null)[]>([]);
  const scrollRef = useRef<HTMLDivElement>(null);
  const dayLabelsRef = useRef<HTMLDivElement>(null);

  // Calculée une fois par montage : la précision à la journée suffit ici,
  // pas besoin de suivre l'horloge minute par minute (même choix que
  // l'historique pour ses horodatages relatifs).
  const today = useMemo(() => new Date(), []);

  // Combien de semaines tiennent dans la largeur réellement disponible —
  // c'est ce qui rend le calendrier adaptatif façon GitHub plutôt que de
  // s'en remettre uniquement au défilement horizontal. Mesuré sur
  // `.heat-scroll` (pas sur la grille elle-même, qui se dimensionne à son
  // contenu) et sur la colonne des libellés de jour, dont la largeur
  // dépend de la police plutôt que d'être supposée.
  const [weeksToShow, setWeeksToShow] = useState(MAX_WEEKS);
  useEffect(() => {
    const container = scrollRef.current;
    if (!container) return;
    let debounce: ReturnType<typeof setTimeout> | undefined;
    const measure = () => {
      const gutter = (dayLabelsRef.current?.offsetWidth ?? 0) + 8; // gap de `.heat`
      const available = container.clientWidth - gutter;
      const fit = Math.floor(available / CELL_PITCH_PX);
      setWeeksToShow(Math.max(MIN_WEEKS, Math.min(MAX_WEEKS, fit)));
    };
    measure();
    const observer = new ResizeObserver(() => {
      clearTimeout(debounce);
      debounce = setTimeout(measure, 120);
    });
    observer.observe(container);
    return () => {
      clearTimeout(debounce);
      observer.disconnect();
    };
  }, []);

  const days = useMemo(() => buildGridDays(today, weeksToShow), [today, weeksToShow]);
  const trailingVoid = (7 - (days.length % 7)) % 7;

  useEffect(() => {
    setFocusedIndex(days.length - 1);
  }, [days.length]);

  const load = useCallback(() => {
    api
      .statsOverview(range)
      .then(setOverview)
      .catch((err) => setError(String(err)));
    api
      .statsCalendar(isoDate(days[0]), isoDate(today))
      .then(setCalendar)
      .catch((err) => setError(String(err)));
    api
      .statsDetails(range)
      .then(setDetails)
      .catch((err) => setError(String(err)));
    api
      .statsRecords()
      .then(setRecords)
      .catch((err) => setError(String(err)));
  }, [range, days, today]);

  useEffect(() => {
    load();
  }, [load]);

  useEffect(() => {
    const unlisten = listen<{ type: string }>("wf-event", (event) => {
      if (event.payload.type !== "session_ended") return;
      load();
      if (selectedDateRef.current) {
        api.statsDay(selectedDateRef.current).then(setDayDetail).catch(() => {});
      }
    });
    return () => {
      unlisten.then((stop) => stop());
    };
  }, [load]);

  useEffect(() => {
    if (!selectedDate) {
      setDayDetail(undefined);
      return;
    }
    setDayDetail(undefined);
    api
      .statsDay(selectedDate)
      .then(setDayDetail)
      .catch(() => setDayDetail(null));
  }, [selectedDate]);

  // Ouvre sur la semaine en cours plutôt que sur l'an dernier — pertinent
  // seulement si la grille ne tient pas déjà tout entière dans la largeur
  // disponible (voir `weeksToShow`).
  useEffect(() => {
    const el = scrollRef.current;
    if (el) el.scrollLeft = el.scrollWidth;
  }, [calendar, weeksToShow]);

  const pointsByDate = useMemo(() => {
    const map = new Map<string, DayPoint>();
    for (const point of calendar ?? []) map.set(point.date, point);
    return map;
  }, [calendar]);

  const thresholds = useMemo(
    () => quantileThresholds((calendar ?? []).map((point) => point[metric]).filter((v) => v > 0)),
    [calendar, metric],
  );

  const monthLabels = useMemo(() => {
    const labels: { column: number; label: string }[] = [];
    let previousMonth = -1;
    days.forEach((day, index) => {
      if (day.getMonth() !== previousMonth && day.getDate() <= 7) {
        previousMonth = day.getMonth();
        labels.push({ column: Math.floor(index / 7), label: MONTHS[day.getMonth()] });
      }
    });
    return labels;
  }, [days]);

  const totalDictationsInView = useMemo(
    () => (calendar ?? []).reduce((sum, point) => sum + point.count, 0),
    [calendar],
  );

  const bestDay = useMemo(() => {
    if (!calendar || calendar.length === 0) return null;
    return calendar.reduce((best, point) => (point.words > best.words ? point : best), calendar[0]);
  }, [calendar]);

  function onCellKeyDown(event: React.KeyboardEvent<HTMLButtonElement>, index: number) {
    const delta = { ArrowUp: -1, ArrowDown: 1, ArrowLeft: -7, ArrowRight: 7 }[event.key];
    if (delta === undefined) return;
    event.preventDefault();
    const next = Math.max(0, Math.min(days.length - 1, index + delta));
    setFocusedIndex(next);
    cellRefs.current[next]?.focus();
  }

  function showTooltip(event: React.MouseEvent<HTMLButtonElement>, day: Date, point: DayPoint | undefined) {
    const rect = event.currentTarget.getBoundingClientRect();
    setTooltip({
      x: rect.left + rect.width / 2,
      y: rect.top,
      date: formatDayLabel(day),
      label: point ? metricLabel(point, metric) : "Aucune dictée",
    });
  }

  async function handleExport() {
    try {
      const csv = await api.exportStats();
      const blob = new Blob([csv], { type: "text/csv;charset=utf-8" });
      const url = URL.createObjectURL(blob);
      const link = document.createElement("a");
      link.href = url;
      link.download = `speech-keyboard-statistiques-${isoDate(today)}.csv`;
      link.click();
      URL.revokeObjectURL(url);
    } catch (err) {
      notify(`Échec de l'export : ${err}`, "error");
    }
  }

  async function handleReset() {
    try {
      await api.resetStats();
      setSelectedDate(null);
      load();
      notify("Statistiques réinitialisées.");
    } catch (err) {
      notify(`Échec de la réinitialisation : ${err}`, "error");
    }
  }

  if (error) {
    return (
      <div className="error-box">
        <strong>Impossible de charger les statistiques</strong>
        {error}
      </div>
    );
  }

  if (!overview || !calendar || !details || !records) {
    return (
      <div className="pane">
        <div className="skeleton" />
        <div className="skeleton" />
        <div className="skeleton" />
      </div>
    );
  }

  const isEmpty = calendar.length === 0 && overview.longest_streak_days === 0;

  return (
    <div className="pane">
      {!isEmpty && (
        <div className="stats-head">
          <Segmented value={range} options={RANGE_OPTIONS} onChange={setRange} />
        </div>
      )}

      {isEmpty ? (
        <p className="placeholder">
          Ta première dictée allumera la première case du calendrier ci-dessous.
        </p>
      ) : (
        <KpiRow overview={overview} range={range} />
      )}

      <Card>
        <div className="heat-head">
          <div>
            <h3 className="heat-title">
              {isEmpty
                ? "Calendrier d'activité"
                : `${formatWords(totalDictationsInView)} dictée${totalDictationsInView > 1 ? "s" : ""} sur les ${periodLabel(weeksToShow)}`}
            </h3>
          </div>
          <Segmented value={metric} options={METRIC_OPTIONS} onChange={setMetric} />
        </div>

        <div className="heat-scroll" ref={scrollRef}>
          <div className="heat">
            <div className="heat-days" ref={dayLabelsRef}>
              {WEEKDAY_ROW_LABELS.map((label, index) => (
                <span key={index}>{label}</span>
              ))}
            </div>
            <div className="heat-cols">
              <div className="heat-months">
                {monthLabels.map(({ column, label }) => (
                  <span key={column} style={{ left: column * CELL_PITCH_PX }}>
                    {label}
                  </span>
                ))}
              </div>
              <div className="heat-grid" role="grid" aria-label="Activité de dictée par jour">
                {days.map((day, index) => {
                  const iso = isoDate(day);
                  const point = pointsByDate.get(iso);
                  const level = levelFor(point ? point[metric] : 0, thresholds);
                  const isToday = index === days.length - 1;
                  return (
                    <button
                      key={iso}
                      type="button"
                      ref={(el) => {
                        cellRefs.current[index] = el;
                      }}
                      className={`cell${isToday ? " today" : ""}${selectedDate === iso ? " sel" : ""}`}
                      data-lvl={level}
                      tabIndex={index === focusedIndex ? 0 : -1}
                      aria-label={cellAriaLabel(day, point)}
                      onMouseEnter={(event) => showTooltip(event, day, point)}
                      onMouseLeave={() => setTooltip(null)}
                      onFocus={() => setFocusedIndex(index)}
                      onClick={() => setSelectedDate(iso)}
                      onKeyDown={(event) => onCellKeyDown(event, index)}
                    />
                  );
                })}
                {Array.from({ length: trailingVoid }, (_, i) => (
                  <span key={`void-${i}`} className="cell void" aria-hidden="true" />
                ))}
              </div>
            </div>
          </div>
        </div>

        <div className="heat-foot">
          <span>Clique une case pour le détail du jour.</span>
          <span className="heat-legend">
            Moins
            {[0, 1, 2, 3, 4, 5].map((level) => (
              <i key={level} data-lvl={level} />
            ))}
            Plus
          </span>
        </div>

        {selectedDate && (
          <div className="drawer">
            <div className="drawer-head">
              <span className="drawer-date">
                {formatDayLabel(new Date(`${selectedDate}T00:00:00`))}
              </span>
              <button
                type="button"
                className="icon-btn"
                aria-label="Fermer le détail du jour"
                onClick={() => setSelectedDate(null)}
              >
                <svg viewBox="0 0 24 24" aria-hidden="true">
                  <path d="M6 6l12 12M18 6 6 18" />
                </svg>
              </button>
            </div>

            {dayDetail === undefined && <p className="placeholder">Chargement…</p>}
            {dayDetail === null && <p className="placeholder">Aucune dictée ce jour-là.</p>}
            {dayDetail && (
              <>
                <div className="drawer-stats">
                  <div>
                    <span className="drawer-stat-label">Dictées</span>
                    <span className="drawer-stat-val">{dayDetail.count}</span>
                  </div>
                  <div>
                    <span className="drawer-stat-label">Mots</span>
                    <span className="drawer-stat-val">{formatWords(dayDetail.words)}</span>
                  </div>
                  <div>
                    <span className="drawer-stat-label">Parole</span>
                    <span className="drawer-stat-val">{formatDuration(dayDetail.speech_ms)}</span>
                  </div>
                  <div>
                    <span className="drawer-stat-label">Débit</span>
                    <span className="drawer-stat-val">
                      {dayDetail.speech_ms > 0
                        ? `${Math.round(dayDetail.words / (dayDetail.speech_ms / 60_000))} mots/min`
                        : "—"}
                    </span>
                  </div>
                  {dayDetail.cost_micros > 0 && (
                    <div>
                      <span className="drawer-stat-label">Coût cloud</span>
                      <span className="drawer-stat-val">
                        {formatCost(dayDetail.cost_micros, currency)}
                      </span>
                    </div>
                  )}
                  <div>
                    <span className="drawer-stat-label">Première / dernière</span>
                    <span className="drawer-stat-val">
                      {dayDetail.count > 1
                        ? `${formatClock(dayDetail.first_created_at)} → ${formatClock(dayDetail.last_created_at)}`
                        : formatClock(dayDetail.first_created_at)}
                    </span>
                  </div>
                </div>
                <p className="drawer-ghost">
                  {dayDetail.still_in_history === dayDetail.count
                    ? `${dayDetail.count} dictée${dayDetail.count > 1 ? "s" : ""} encore consultable${
                        dayDetail.count > 1 ? "s" : ""
                      } dans l'historique.`
                    : dayDetail.still_in_history === 0
                      ? "Aucune de ces dictées n'est encore dans l'historique."
                      : `${dayDetail.still_in_history} sur ${dayDetail.count} encore consultable${
                          dayDetail.still_in_history > 1 ? "s" : ""
                        } — les autres ont été supprimées ou purgées.`}
                </p>
              </>
            )}
          </div>
        )}
      </Card>

      {!isEmpty && (
        <>
          <Card title="Rythme" description="Quand et comment tu dictes, sur la période choisie.">
            <div className="chart-block">
              <div className="chart-block-head">
                <h4>Heures de la journée</h4>
              </div>
              <Bars
                values={details.hourly_words}
                labels={details.hourly_words.map((_, hour) => (hour % 3 === 0 ? String(hour) : ""))}
                peakCaption={(hour, value) =>
                  `Pic à ${hour} h — ${formatWords(value)} mots`
                }
              />
            </div>
            <div className="chart-block">
              <div className="chart-block-head">
                <h4>Jours de la semaine</h4>
              </div>
              <Bars values={details.weekday_words} labels={WEEKDAY_LABELS} />
            </div>
            <div className="chart-block">
              <div className="chart-block-head">
                <h4>Longueur des dictées</h4>
              </div>
              <Bars
                values={[
                  details.duration_buckets.under_10s,
                  details.duration_buckets.s10_30,
                  details.duration_buckets.s30_2m,
                  details.duration_buckets.over_2m,
                ]}
                labels={DURATION_BUCKET_LABELS}
              />
            </div>
          </Card>

          <Card title="Fiabilité" description="Part des sessions qui aboutissent réellement à du texte.">
            <Reliability reliability={details.reliability} />
          </Card>

          <Card title="Moteurs" description="Répartition local / cloud, et vitesse par modèle.">
            <EngineSplit breakdown={details.engine_breakdown} currency={currency} />
            <ModelPerfList entries={details.model_performance} />
          </Card>

          <p className="records">
            {bestDay && (
              <span>
                Meilleur jour : {formatWords(bestDay.words)} mots, le{" "}
                {formatDayLabel(new Date(`${bestDay.date}T00:00:00`))}.
              </span>
            )}
            {records.longest_dictation_words > 0 && (
              <span>
                Plus longue dictée : {formatWords(records.longest_dictation_words)} mots (
                {formatDuration(records.longest_dictation_ms)}).
              </span>
            )}
            <span>
              Plus longue série : {overview.longest_streak_days} jour
              {overview.longest_streak_days > 1 ? "s" : ""}.
            </span>
            {records.total_words > 0 && (
              <span>
                Depuis le début : {formatWords(records.total_words)} mots
                {pagesEquivalent(records.total_words) && ` (${pagesEquivalent(records.total_words)})`}.
              </span>
            )}
            {records.total_cost_micros > 0 && (
              <span>
                Dépensé en cloud depuis le début :{" "}
                {formatCost(records.total_cost_micros, currency)}.
              </span>
            )}
          </p>
        </>
      )}

      <Card
        title="Zone dangereuse"
        description="Distincte de l'historique : réinitialiser les statistiques ne touche à aucune dictée."
        danger
      >
        <Row label="Exporter en CSV" hint="Toutes les statistiques, sans le texte des dictées.">
          <button type="button" className="btn" onClick={handleExport}>
            Exporter
          </button>
        </Row>
        <Row
          label="Réinitialiser les statistiques"
          hint="Efface le calendrier, les séries et les totaux. L'historique n'est pas touché."
        >
          <button
            type="button"
            className="btn danger"
            onClick={() =>
              askConfirm({
                title: "Réinitialiser les statistiques ?",
                message:
                  "Le calendrier d'activité, les séries et tous les totaux seront remis à zéro. Cette action ne peut pas être annulée. Ni l'historique ni les fichiers audio ne sont concernés.",
                confirmLabel: "Réinitialiser",
                onConfirm: handleReset,
              })
            }
          >
            Réinitialiser
          </button>
        </Row>
      </Card>

      {tooltip && (
        <div
          className="heat-tip"
          style={{ left: tooltip.x, top: tooltip.y }}
          role="tooltip"
        >
          <span className="heat-tip-date">{tooltip.date}</span>
          <b>{tooltip.label}</b>
        </div>
      )}
    </div>
  );
}
