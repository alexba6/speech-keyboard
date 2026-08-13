# Installation sur une autre machine Linux

## 1. Installer le paquet

Récupère le `.deb` depuis la [page des Releases](https://github.com/alexba6/speech-keyboard/releases)
(produit automatiquement par `.github/workflows/release.yml` à chaque tag
`vX.Y.Z`), puis :

```bash
sudo apt install ./speech-keyboard_0.1.0_amd64.deb
```

`apt` tire les dépendances déclarées par le paquet : webkit2gtk (le moteur de
rendu de l'interface), GTK, ALSA et `libayatana-appindicator3` pour la
pastille de zone de notification.

> Sur une distribution non-Debian, utilise l'AppImage de la même Release :
> `chmod +x speech-keyboard_0.1.0_amd64.AppImage && ./speech-keyboard_0.1.0_amd64.AppImage`.
> L'autostart systemd décrit plus bas fonctionne aussi, en remplaçant le
> chemin `/usr/bin/speech-keyboard` par celui de l'AppImage.

### GNOME : l'extension AppIndicator

La pastille de zone de notification a besoin de l'extension
[AppIndicator](https://extensions.gnome.org/extension/615/appindicator-support/),
présente par défaut sur Ubuntu mais pas sur un GNOME standard. Sans elle,
l'application démarre quand même : seuls le raccourci clavier et la barre
flottante restent disponibles.

## 2. Démarrage automatique à l'ouverture de session

```bash
mkdir -p ~/.config/systemd/user
cp packaging/speech-keyboard.service ~/.config/systemd/user/
systemctl --user daemon-reload
systemctl --user enable --now speech-keyboard.service
```

Vérifier que tout va bien :

```bash
systemctl --user status speech-keyboard.service
journalctl --user -u speech-keyboard -f
```

Pour désactiver le démarrage automatique :

```bash
systemctl --user disable --now speech-keyboard.service
```

> **Une seule instance à la fois.** L'application refuse de démarrer deux
> fois (elle affiche la fenêtre de réglages de l'instance en place) : lancer
> `speech-keyboard` depuis le menu alors que le service tourne est donc sans danger.
> Sans ce garde-fou, deux daemons se disputeraient le micro.

## 3. Premier lancement

Rien n'est préconfiguré sur une machine neuve — ces trois éléments sont
volontairement locaux et ne voyagent pas avec le paquet :

| Élément | Emplacement | Comment le mettre en place |
| --- | --- | --- |
| Configuration | `~/.config/speech-keyboard/config.toml` | Créée avec les valeurs par défaut au premier démarrage |
| Modèle Whisper local (~1 Go) | `~/.local/share/speech-keyboard/models/` | Réglages → Moteur → **Télécharger** |
| Clé API (moteur cloud) | Trousseau système | Réglages → Moteur → Cloud → **Enregistrer** |

L'historique et les fichiers audio vivent dans `~/.local/share/speech-keyboard/`.

## 4. Raccourci clavier

Réglages → Barre flottante → **Installer** ajoute `Super + Maj + D` aux
raccourcis personnalisés de GNOME. Sur un autre environnement de bureau, il
faut créer le raccourci à la main en lui faisant exécuter :

```
speech-keyboard-cli toggle
```

## Construire soi-même plutôt que d'installer un paquet

```bash
just deps-linux   # dépendances de compilation (Debian/Ubuntu)
just package      # produit le .deb et l'AppImage dans target/release/bundle/
```
