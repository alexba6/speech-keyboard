set shell := ["bash", "-uc"]

data_home := env_var_or_default("XDG_DATA_HOME", env_var("HOME") + "/.local/share")
model_dir := data_home + "/speech-keyboard/models"
model_file := model_dir + "/ggml-large-v3-turbo-q5_0.bin"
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
    curl -L --fail -o "{{model_file}}" "{{model_url}}"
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
