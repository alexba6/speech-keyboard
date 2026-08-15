/** Choix du fournisseur cloud : des cartes, une par fournisseur connu, plus
 * une carte « personnalisé » pour toute autre API compatible OpenAI.
 *
 * Ce composant existe pour supprimer une classe d'erreurs, pas pour décorer.
 * Le seul réglage cloud était une URL en texte libre, et y coller le point
 * d'entrée documenté par son fournisseur (`…/v1/audio/transcriptions`)
 * produisait un 404 dont le message ne disait rien du réglage fautif. Une
 * carte choisie dans une liste ne se trompe pas d'URL : elle vient du
 * catalogue Rust (`wf_stt::providers`), et le champ texte ne survit que là
 * où il n'y a pas d'autre choix — le personnalisé et le serveur
 * auto-hébergé, dont l'hôte n'appartient qu'à celui qui l'exécute.
 *
 * Chaque fournisseur a sa propre clé au trousseau : basculer de l'un à
 * l'autre et revenir ne fait jamais ressaisir la première. */

import { useCallback, useEffect, useState } from "react";
import * as api from "./api";
import { ProviderLogo } from "./ProviderLogos";
import { CUSTOM_PROVIDER_ID } from "./types";
import type { Config, Provider, ProviderModel } from "./types";
import { Badge, Row } from "./ui";

/** La carte « personnalisé », qui n'est pas dans le catalogue Rust : elle se
 * définit par l'absence d'entrée (voir `wf_stt::providers::CUSTOM_ID`), donc
 * elle se décrit ici. Son état de clé est rempli au chargement, comme les
 * autres. */
const CUSTOM_PROVIDER: Provider = {
  id: CUSTOM_PROVIDER_ID,
  label: "Personnalisé",
  note: "Toute API compatible OpenAI. À toi de donner l'URL.",
  base_url: "",
  editable_base_url: true,
  needs_api_key: false,
  console_url: null,
  models: [],
  has_api_key: false,
};

/** Un tarif du catalogue, tel qu'il s'affiche sur une pastille de modèle.
 * Les fournisseurs publient en dollars ; la devise des réglages ne sert qu'à
 * l'affichage des coûts, sans conversion — d'où le `$` explicite ici plutôt
 * qu'un symbole emprunté. */
function formatCatalogPrice(pricePerMinute: number): string {
  if (pricePerMinute <= 0) return "gratuit";
  const perHour = (pricePerMinute * 60).toLocaleString("fr-FR", {
    maximumFractionDigits: 2,
  });
  return `${perHour} $/h`;
}

export function ProviderPicker({
  config,
  patch,
  notify,
}: {
  config: Config;
  patch: (next: Config) => void;
  notify: (message: string, tone?: "ok" | "error") => void;
}) {
  const [providers, setProviders] = useState<Provider[] | null>(null);
  const [apiKeyInput, setApiKeyInput] = useState("");
  const [editingKey, setEditingKey] = useState(false);

  // `get_settings` résout toujours le fournisseur, y compris pour une
  // configuration antérieure au catalogue : ce champ n'est `null` qu'entre
  // le montage et la première réponse.
  const selectedId = config.stt.cloud.provider ?? CUSTOM_PROVIDER_ID;

  const load = useCallback(async () => {
    try {
      const catalog = await api.listProviders();
      const custom = { ...CUSTOM_PROVIDER, has_api_key: false };
      // L'état de la clé du mode personnalisé se lit à part : il n'a pas
      // d'entrée dans le catalogue Rust, mais il a bien une clé à lui.
      try {
        custom.has_api_key = (await api.apiKeyStatus(CUSTOM_PROVIDER_ID)).is_set;
      } catch {
        // Trousseau indisponible : la carte s'affiche sans badge de clé
        // plutôt que de faire échouer toute la liste.
      }
      setProviders([...catalog, custom]);
    } catch (err) {
      notify(`Impossible de lire le catalogue des fournisseurs : ${err}`, "error");
      setProviders([CUSTOM_PROVIDER]);
    }
  }, [notify]);

  useEffect(() => {
    load();
  }, [load]);

  // Changer de fournisseur remet le formulaire de clé au repos : la clé
  // tapée pour l'un ne doit pas se retrouver enregistrée chez l'autre.
  useEffect(() => {
    setApiKeyInput("");
    setEditingKey(false);
  }, [selectedId]);

  const selected = providers?.find((provider) => provider.id === selectedId) ?? null;

  function patchCloud(next: Partial<Config["stt"]["cloud"]>) {
    patch({
      ...config,
      stt: { ...config.stt, cloud: { ...config.stt.cloud, ...next } },
    });
  }

  /** Choisir un fournisseur ne fait pas que changer un identifiant : il
   * emmène avec lui son URL, son modèle par défaut et le tarif public de ce
   * modèle. Sans quoi on hériterait du modèle du fournisseur précédent, que
   * le nouveau ne connaît pas — et d'un tarif faux. */
  function selectProvider(provider: Provider) {
    if (provider.id === selectedId) return;
    const model = provider.models[0] as ProviderModel | undefined;
    patchCloud({
      provider: provider.id,
      base_url: provider.editable_base_url ? provider.base_url : "",
      model: model?.id ?? config.stt.cloud.model,
      price_per_minute: model?.price_per_minute ?? config.stt.cloud.price_per_minute,
    });
  }

  function selectModel(model: ProviderModel) {
    // Le tarif suit le modèle : c'est une proposition, pas une contrainte —
    // le champ reste modifiable juste en dessous, et lui seul entre dans le
    // calcul des coûts.
    patchCloud({ model: model.id, price_per_minute: model.price_per_minute });
  }

  async function saveApiKey() {
    const key = apiKeyInput.trim();
    if (!key) return;
    try {
      await api.setApiKey(selectedId, key);
      setApiKeyInput("");
      setEditingKey(false);
      setProviders(
        (current) =>
          current?.map((provider) =>
            provider.id === selectedId ? { ...provider, has_api_key: true } : provider,
          ) ?? null,
      );
      notify(`Clé ${selected?.label ?? selectedId} enregistrée dans le trousseau.`);
    } catch (err) {
      notify(`Échec de l'enregistrement de la clé : ${err}`, "error");
    }
  }

  if (!providers) return <div className="skeleton" />;

  return (
    <>
      <div className="provider-grid" role="radiogroup" aria-label="Fournisseur cloud">
        {providers.map((provider) => (
          <div
            key={provider.id}
            className={`provider ${provider.id === selectedId ? "on" : ""}`}
            role="radio"
            aria-checked={provider.id === selectedId}
            tabIndex={0}
            onClick={() => selectProvider(provider)}
            onKeyDown={(event) => {
              if (event.key === "Enter" || event.key === " ") {
                event.preventDefault();
                event.currentTarget.click();
              }
            }}
          >
            <ProviderLogo id={provider.id} />
            <div className="provider-name">{provider.label}</div>
            <div className="provider-note">{provider.note}</div>
            <div className="provider-foot">
              {provider.needs_api_key ? (
                <Badge tone={provider.has_api_key ? "ok" : "neutral"}>
                  {provider.has_api_key ? "clé enregistrée" : "clé requise"}
                </Badge>
              ) : (
                <Badge tone={provider.has_api_key ? "ok" : "neutral"}>
                  {provider.has_api_key ? "clé enregistrée" : "sans clé"}
                </Badge>
              )}
              {provider.models.length > 0 && (
                <span className="provider-price mono">
                  {formatCatalogPrice(provider.models[0].price_per_minute)}
                </span>
              )}
            </div>
          </div>
        ))}
      </div>

      {selected?.editable_base_url && (
        <Row
          label="URL de base"
          hint="Jusqu'à la version de l'API, sans le point d'entrée. Un « /audio/transcriptions » collé à la fin est retiré tout seul."
        >
          <input
            type="text"
            className="w-lg mono"
            placeholder={selected.base_url || "https://exemple.test/v1"}
            value={config.stt.cloud.base_url}
            onChange={(event) => patchCloud({ base_url: event.target.value })}
          />
        </Row>
      )}

      {selected && selected.models.length > 0 ? (
        <Row label="Modèle" hint={selected.models.find((m) => m.id === config.stt.cloud.model)?.note}>
          <div className="chips">
            {selected.models.map((model) => (
              <button
                key={model.id}
                type="button"
                className={`chip ${model.id === config.stt.cloud.model ? "on" : ""}`}
                aria-pressed={model.id === config.stt.cloud.model}
                onClick={() => selectModel(model)}
              >
                <span className="mono">{model.label}</span>
                <span className="chip-price">{formatCatalogPrice(model.price_per_minute)}</span>
              </button>
            ))}
          </div>
        </Row>
      ) : (
        <Row
          label="Modèle"
          hint="Le nom exact attendu par ton serveur — aucune convention commune ici."
        >
          <input
            type="text"
            className="w-md mono"
            value={config.stt.cloud.model}
            onChange={(event) => patchCloud({ model: event.target.value })}
          />
        </Row>
      )}

      <Row
        label="Clé API"
        hint={
          selected?.needs_api_key === false
            ? `Facultative pour ${selected.label} : la plupart de ces serveurs n'en demandent aucune. Sans clé, aucun en-tête d'authentification n'est envoyé.`
            : selected?.has_api_key
              ? `Une clé est enregistrée pour ${selected.label}. Elle ne peut pas être relue, seulement remplacée. Chaque fournisseur garde la sienne.`
              : `Sans clé, ${selected?.label ?? "ce fournisseur"} renverra une erreur d'authentification.${
                  selected?.console_url ? ` À obtenir sur ${selected.console_url}` : ""
                }`
        }
      >
        {editingKey || !selected?.has_api_key ? (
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
            <Badge tone="ok">clé enregistrée</Badge>
            <button type="button" className="btn" onClick={() => setEditingKey(true)}>
              Remplacer
            </button>
          </>
        )}
      </Row>
    </>
  );
}
