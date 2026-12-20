set shell := ["bash", "-uc"]

data_home := env_var_or_default("XDG_DATA_HOME", env_var("HOME") + "/.local/share")
model_dir := data_home + "/speech-keyboard/models"
model_file := model_dir + "/ggml-large-v3-turbo-q5_0.bin"
model_sha256 := "394221709cd5ad1f40c46e6031ca61bce88931e6e088c188294c6d5a55ffa7e2"
model_url := "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-large-v3-turbo-q5_0.bin"

# Installe les dépendances système nécessaires à la compilation sous Linux :
# libasound2-dev pour cpal, cmake/clang pour whisper-rs, libc6-dev-i386 pour
# contourner un bug connu de bindgen sur Ubuntu (recherche de headers multilib
# absents : 'gnu/stubs-32.h'), et les bibliothèques de développement Tauri v2
# pour apps/wf-app.
deps-linux:
    sudo apt-get update
    sudo apt-get install -y libasound2-dev pkg-config build-essential \
        cmake clang libclang-dev libc6-dev-i386 \
        libwebkit2gtk-4.1-dev libjavascriptcoregtk-4.1-dev \
        libayatana-appindicator3-dev librsvg2-dev patchelf

# Télécharge le modèle Whisper par défaut (large-v3-turbo quantifié Q5_0) dans
# le répertoire de données XDG utilisé par wf-core::paths::models_dir.
fetch-model:
    mkdir -p "{{model_dir}}"
    curl -L --fail -o "{{model_file}}.part" "{{model_url}}"
    echo "{{model_sha256}}  {{model_file}}.part" | sha256sum --check
    mv "{{model_file}}.part" "{{model_file}}"
    @echo "Modèle téléchargé dans {{model_file}}"

# Lance l'application complète en mode développement (shell Tauri + daemon
# embarqué).
dev:
    cd apps/wf-app && pnpm install && pnpm tauri dev

# Bascule l'enregistrement via wf-cli.
toggle:
    cargo run --quiet -p wf-cli -- toggle

# Vérifie que tout le workspace compile.
check:
    cargo check --workspace --all-targets

# Construit les paquets distribuables (.deb et AppImage) dans
# target/release/bundle/. `wf-cli` est construit d'abord : le raccourci
# clavier GNOME l'exécute, et `tauri build` ne construit que l'application —
# il est récupéré dans le .deb via `bundle.linux.deb.files`.
package:
    cargo build --release -p wf-cli
    cd apps/wf-app && pnpm install && pnpm tauri build --bundles deb,appimage
    @echo
    @echo "Paquets produits :"
    @ls -1 target/release/bundle/deb/*.deb target/release/bundle/appimage/*.AppImage 2>/dev/null

# Installe le service utilisateur systemd qui lance l'application à l'ouverture de
# session (voir packaging/README.md). À faire après avoir installé le .deb.
install-service:
    mkdir -p ~/.config/systemd/user
    cp packaging/speech-keyboard.service ~/.config/systemd/user/
    systemctl --user daemon-reload
    systemctl --user enable --now speech-keyboard.service
    @echo "Service activé. Journal : journalctl --user -u speech-keyboard -f"
