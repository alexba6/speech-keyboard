# Speech Keyboard

Voice dictation for Linux: press a shortcut, speak, paste.

Speech Keyboard transcribes your voice with [Whisper](https://github.com/ggerganov/whisper.cpp), on your own machine by default, and puts the text in your clipboard. A small floating bar shows the microphone level and the text as you speak.

![Statistics dashboard, with demo data](docs/screenshot.png)

## Features

- **Local by default.** whisper.cpp runs on the CPU, with a choice of seven models (31 MB to 1.6 GB).
- **Cloud if you want it.** OpenAI, Groq, or any server with an OpenAI-compatible API.
- **Transcribed as you speak.** Audio is cut at pauses, and each segment is transcribed while you keep talking.
- **History** with audio playback, configurable retention, and usage statistics.
- **Engine hot-swap.** Switch model or provider without restarting.

The interface is currently in French only.

## Install

Download the `.deb` or the AppImage from the [Releases page](https://github.com/alexba6/speech-keyboard/releases):

```bash
sudo apt install ./speech-keyboard_0.1.0_amd64.deb
```

Then, in the settings window:

1. **Moteur**: download a model, or pick a cloud provider and enter your API key.
2. **Barre flottante**: install the GNOME shortcut (`Super+Shift+D`).

Press the shortcut to start, press it again to stop, then paste with `Ctrl+V`.

Autostart, AppImage and file locations are covered in [packaging/README.md](packaging/README.md).

## How it works

```
microphone (cpal)
  → mono, 16 kHz, 30 ms frames
  → voice activity detection, cut at silences
  → speech-to-text (whisper.cpp or cloud API)
  → event bus
      ├→ floating bar
      ├→ clipboard
      └→ SQLite history + WAV
```

The core is a Rust workspace, and the interface is built with Tauri v2, React and TypeScript.

| Crate | Role |
| --- | --- |
| `wf-core` | Configuration, events, paths, keyring |
| `wf-audio` | Capture, resampling, voice detection, segmentation |
| `wf-stt` | Local and cloud transcription engines, behind one trait |
| `wf-post` | Text post-processing hook (pass-through for now) |
| `wf-store` | SQLite history and statistics |
| `wf-ipc` | JSON protocol over a Unix socket |
| `wf-daemon` | Session state machine and pipeline |
| `wf-cli` | `speech-keyboard-cli`, called by the keyboard shortcut |
| `apps/wf-app` | Floating bar, settings window and tray icon |

Some design choices:

- **The app never reads your keyboard.** The desktop owns the shortcut and runs `speech-keyboard-cli toggle`, which talks to the app over a Unix socket. No extra permission is needed.
- **Text goes to the clipboard, not to a virtual keyboard.** Simulating keystrokes on Wayland would require access to `/dev/uinput`.
- **The floating bar runs through XWayland.** GNOME does not support the protocol that lets a native Wayland window stay on top and place itself.

## Privacy and security

- With a local model, audio never leaves your machine. With a cloud provider, it is sent to that provider.
- API keys are stored in the system keyring, one per provider, never in the configuration file.
- History and recordings are readable only by your user. They are not encrypted.
- Catalog models are checked against a pinned SHA-256 after download.

## Build from source

You need [Rust](https://rustup.rs), [Node.js](https://nodejs.org) 22, [pnpm](https://pnpm.io) and [just](https://github.com/casey/just), on Debian or Ubuntu:

```bash
just deps-linux   # system libraries
just dev          # run in development
just package      # build the .deb and the AppImage
cargo test --workspace
```

Packages are written to `target/release/bundle/`.

## Limitations

- The shortcut installer supports GNOME only. On other desktops, bind a key to `speech-keyboard-cli toggle` yourself.
- No GPU acceleration.

## License

[MIT](LICENSE)
