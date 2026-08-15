/** Logos des fournisseurs cloud, en SVG intégré — aucune requête réseau
 * depuis les réglages, et rien à charger avant l'affichage des cartes.
 *
 * Provenance des tracés, à conserver si l'un d'eux est mis à jour :
 * - OpenAI : simple-icons v13 (CC0 1.0, domaine public).
 * - Groq : son favicon officiel (groq.com/favicon.svg), simplifié en un
 *   glyphe monochrome pour tenir dans la même grille 24×24 que les autres.
 * Les deux sont des marques de leurs propriétaires respectifs, affichées ici
 * pour identifier le service — usage nominatif, aucune affiliation.
 *
 * Les deux derniers (serveur auto-hébergé, personnalisé) ne sont pas des
 * marques : glyphes dessinés ici, dans le même trait que le reste de
 * l'interface. */

import type { ReactElement } from "react";

const VIEW_BOX = "0 0 24 24";

function OpenAiMark() {
  return (
    <svg viewBox={VIEW_BOX} role="presentation" focusable="false" fill="currentColor">
      <path d="M22.2819 9.8211a5.9847 5.9847 0 0 0-.5157-4.9108 6.0462 6.0462 0 0 0-6.5098-2.9A6.0651 6.0651 0 0 0 4.9807 4.1818a5.9847 5.9847 0 0 0-3.9977 2.9 6.0462 6.0462 0 0 0 .7427 7.0966 5.98 5.98 0 0 0 .511 4.9107 6.051 6.051 0 0 0 6.5146 2.9001A5.9847 5.9847 0 0 0 13.2599 24a6.0557 6.0557 0 0 0 5.7718-4.2058 5.9894 5.9894 0 0 0 3.9977-2.9001 6.0557 6.0557 0 0 0-.7475-7.0729zm-9.022 12.6081a4.4755 4.4755 0 0 1-2.8764-1.0408l.1419-.0804 4.7783-2.7582a.7948.7948 0 0 0 .3927-.6813v-6.7369l2.02 1.1686a.071.071 0 0 1 .038.052v5.5826a4.504 4.504 0 0 1-4.4945 4.4944zm-9.6607-4.1254a4.4708 4.4708 0 0 1-.5346-3.0137l.142.0852 4.783 2.7582a.7712.7712 0 0 0 .7806 0l5.8428-3.3685v2.3324a.0804.0804 0 0 1-.0332.0615L9.74 19.9502a4.4992 4.4992 0 0 1-6.1408-1.6464zM2.3408 7.8956a4.485 4.485 0 0 1 2.3655-1.9728V11.6a.7664.7664 0 0 0 .3879.6765l5.8144 3.3543-2.0201 1.1685a.0757.0757 0 0 1-.071 0l-4.8303-2.7865A4.504 4.504 0 0 1 2.3408 7.872zm16.5963 3.8558L13.1038 8.364 15.1192 7.2a.0757.0757 0 0 1 .071 0l4.8303 2.7913a4.4944 4.4944 0 0 1-.6765 8.1042v-5.6772a.79.79 0 0 0-.407-.667zm2.0107-3.0231l-.142-.0852-4.7735-2.7818a.7759.7759 0 0 0-.7854 0L9.409 9.2297V6.8974a.0662.0662 0 0 1 .0284-.0615l4.8303-2.7866a4.4992 4.4992 0 0 1 6.6802 4.66zM8.3065 12.863l-2.02-1.1638a.0804.0804 0 0 1-.038-.0567V6.0742a4.4992 4.4992 0 0 1 7.3757-3.4537l-.142.0805L8.704 5.459a.7948.7948 0 0 0-.3927.6813zm1.0976-2.3654l2.602-1.4998 2.6069 1.4998v2.9994l-2.5974 1.4997-2.6067-1.4997Z" />
    </svg>
  );
}

/** L'éclair du favicon Groq, remis à l'échelle 24×24 depuis son cadre 33×33
 * d'origine (les coordonnées sont celles du fichier officiel, translatées de
 * -0,54/-0,39 puis multipliées par 24/32). */
function GroqMark() {
  return (
    <svg viewBox={VIEW_BOX} role="presentation" focusable="false" fill="currentColor">
      <path d="M13.43 3.01 6.33 13.31l5.5.5-1.26 7.18 7.1-10.3-5.5-.5 1.26-7.18Z" />
    </svg>
  );
}

/** Un serveur : deux baies empilées, chacune avec sa diode. */
function SelfHostedMark() {
  return (
    <svg
      viewBox={VIEW_BOX}
      role="presentation"
      focusable="false"
      fill="none"
      stroke="currentColor"
      strokeWidth="1.6"
      strokeLinecap="round"
    >
      <rect x="3" y="4" width="18" height="6.5" rx="1.6" />
      <rect x="3" y="13.5" width="18" height="6.5" rx="1.6" />
      <path d="M6.5 7.25h.01M6.5 16.75h.01" strokeWidth="2.2" />
      <path d="M10.5 7.25h4M10.5 16.75h4" />
    </svg>
  );
}

/** Un branchement : ce qu'on relie soi-même, à ce qu'on veut. */
function CustomMark() {
  return (
    <svg
      viewBox={VIEW_BOX}
      role="presentation"
      focusable="false"
      fill="none"
      stroke="currentColor"
      strokeWidth="1.6"
      strokeLinecap="round"
      strokeLinejoin="round"
    >
      <path d="M9.5 3v5M14.5 3v5" />
      <path d="M6.5 8h11v3a5.5 5.5 0 0 1-5.5 5.5A5.5 5.5 0 0 1 6.5 11V8Z" />
      <path d="M12 16.5V21" />
    </svg>
  );
}

const MARKS: Record<string, () => ReactElement> = {
  openai: OpenAiMark,
  groq: GroqMark,
  "self-hosted": SelfHostedMark,
  custom: CustomMark,
};

/** Le logo d'un fournisseur, ou le glyphe de branchement pour un
 * identifiant hors catalogue — un fournisseur ajouté côté Rust sans logo
 * ici s'affiche ainsi plutôt que de laisser un trou dans la grille. */
export function ProviderLogo({ id }: { id: string }) {
  const Mark = MARKS[id] ?? CustomMark;
  return (
    <span className={`provider-logo ${id}`}>
      <Mark />
    </span>
  );
}
