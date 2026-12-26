# Dépendances modifiées

## arboard

Copie d'`arboard` 3.7.0 (crates.io, MIT OU Apache-2.0), branchée par
`[patch.crates-io]` dans le `Cargo.toml` racine.

Seule modification du code : dans `src/platform/linux/x11.rs`,
`handle_selection_request` sert aussi le texte sous `text/plain;charset=utf-8`
et `text/plain;charset=UTF-8`, que la version publiée annonce dans `TARGETS`
mais refuse ensuite. C'est le correctif de
<https://github.com/1Password/arboard/pull/261> (issue #260).

Quand une version publiée le contient : supprimer `vendor/arboard`, la section
`[patch.crates-io]` et la ligne `exclude`, puis `cargo update -p arboard`.
Vérifier avec un serveur X :

    cargo test -p wf-daemon --test clipboard_targets -- --ignored
