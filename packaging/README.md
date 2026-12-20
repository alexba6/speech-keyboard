# Installing on Linux

## Package

Download the `.deb` from the [Releases page](https://github.com/alexba6/speech-keyboard/releases), then:

```bash
sudo apt install ./speech-keyboard_0.1.0_amd64.deb
```

On other distributions, use the AppImage:

```bash
chmod +x speech-keyboard_0.1.0_amd64.AppImage
./speech-keyboard_0.1.0_amd64.AppImage
```

The AppImage does not put `speech-keyboard-cli` on your `PATH`. The keyboard
shortcut needs it: build it with `cargo build --release -p wf-cli` and copy
`target/release/speech-keyboard-cli` to a directory on your `PATH`.

On GNOME, the tray icon requires the
[AppIndicator extension](https://extensions.gnome.org/extension/615/appindicator-support/)
(installed by default on Ubuntu). Without it, the shortcut and the floating bar
still work.

## Start at login

From a clone of the repository:

```bash
mkdir -p ~/.config/systemd/user
cp packaging/speech-keyboard.service ~/.config/systemd/user/
systemctl --user daemon-reload
systemctl --user enable --now speech-keyboard.service
```

Logs: `journalctl --user -u speech-keyboard -f`.
To undo: `systemctl --user disable --now speech-keyboard.service`.

Only one instance runs at a time. Launching the app again opens the settings
window of the running one.

## Where things are stored

| What | Location |
| --- | --- |
| Configuration | `~/.config/speech-keyboard/config.toml` |
| History and recordings | `~/.local/share/speech-keyboard/` |
| Whisper models | `~/.local/share/speech-keyboard/models/` |
| Cloud API keys | System keyring, one entry per provider |

Directories are created with mode `0700`, and the database, configuration and
recordings with mode `0600`.
