# Small Window Translator (`swtrans`)

Select text in any app, press a hotkey, get a small popup with translations.

**swtrans** is a Rust desktop translator for **macOS, Windows, and Linux**. It is written from scratch (GPUI, not Electron), and licensed MIT.

<p align="center">
  <img src="resources/icons/128x128.png" width="64" height="64" alt="Small Window Translator icon">
</p>

## Features

- Global hotkey (default **Ctrl+Alt+D**) — capture the current selection and translate
- Floating query window: source text, language bar, stacked provider cards
- Providers (run in parallel): **Youdao Dictionary**, **Apple Dictionary** (macOS), **DeepL**, **OpenAI-compatible**, **LibreTranslate**, unofficial **Google** (off by default)
- Optional **AI translation** (off by default): OpenAI, Gemini, Anthropic, or an OpenAI-compatible endpoint
- Speech-to-text (mic → Whisper `/v1/audio/transcriptions`)
- Text-to-speech (system voice: `say` / SAPI / espeak)
- Save words to a local SQLite list and review them later
- Settings window: hotkey, start at login, languages, keys, AI, IPC port
- Tray menu: Translate selection, Settings, Saved words, Quit
- On macOS, Settings includes **Show in menu bar** to hide or restore the menu-bar item
- Local trigger for Wayland and scripts (`swtrans translate-selection`)

## Install

### From a release

GitHub Actions packages installers when you push a `v*.*.*` tag, or from **Actions → Package**:

| Platform                    | Artifact              |
| --------------------------- | --------------------- |
| macOS Apple Silicon / Intel | `.dmg`                |
| Windows x64 / ARM64         | NSIS `.exe`           |
| Linux x64 / ARM64           | `.AppImage` or `.deb` |

macOS builds are **ad-hoc signed**, not notarized. Apple Silicon otherwise reports the app as **damaged**. After you copy it to `/Applications`:

```bash
xattr -cr "/Applications/Small Window Translator.app"
```

Then open it. Right-click → Open also works once the bundle is ad-hoc signed. Notarization needs an Apple Developer ID.

Windows SmartScreen or Defender may call the unsigned NSIS installer malware. That is a **false positive**: the build is not signed, and the app uses a global hotkey plus selected-text capture. Allow it with **More info → Run anyway**, or add an exclusion in Windows Security. Submit the file to Microsoft if you want the reputation cleared: [https://www.microsoft.com/wdsi/filesubmission](https://www.microsoft.com/wdsi/filesubmission). A lasting fix is an Authenticode certificate (`package.metadata.packager.windows.certificate-thumbprint`).

### From source

Needs a recent stable Rust (edition 2024).

```bash
git clone https://github.com/<you>/small-window-translator.git
cd small-window-translator
cargo run --release
```

The binary is `swtrans`.

On Linux, install build deps first:

```bash
sudo apt-get install -y build-essential pkg-config clang \
  libx11-dev libxkbcommon-dev libxkbcommon-x11-dev \
  libxcb-shape0-dev libxcb-xfixes0-dev libxdo-dev \
  libasound2-dev libayatana-appindicator3-dev \
  libwayland-dev libfontconfig1-dev
```

On macOS, `gpui` is built with the `macos-blade` backend so you do not need a full Xcode Metal toolchain.

## Usage

1. Start `swtrans`. Settings opens on first launch; the app stays in the tray. Enable **Start at login** in General if you want it after reboot.
2. Youdao is on by default. Add other provider keys, enable unofficial Google, or turn on AI translation in Settings → **AI** if you want them.
3. Select text in another app and press **Ctrl+Alt+D** (or the hotkey you recorded).
4. In the popup: edit the query, pick languages, copy, speak, dictate, or star a word to save it.
5. Review saved words from the popup **📖**, the tray **Saved words** item, or `swtrans words`.

| Control | Action                                                                 |
| ------- | ---------------------------------------------------------------------- |
| **🔊**  | Speak source or a translation                                          |
| **🎤**  | Speech-to-text (needs an OpenAI-compatible key or a local Whisper URL) |
| **☆ / ★** | Save or remove the current word                                      |
| **📖**  | Saved words (list + review)                                            |
| **☰**  | Settings (same window)                                                 |
| **📌**  | Pin — keep the popup open                                              |
| **Esc** | Close (or go back from Settings / Saved words)                         |

### Permissions

- **macOS:** System Settings → Privacy & Security → **Accessibility** (read selection) and **Microphone** (dictation). Enable **swtrans**.
- **Windows:** UI Automation is used when the focused control exposes a text pattern.
- **Linux:** AT-SPI when available. On **Wayland**, in-app global hotkeys do not work — bind a compositor shortcut to `swtrans translate-selection`.

If Accessibility is missing, swtrans falls back to a clipboard snapshot (copy / restore).

## Providers

Enable any combination. Empty keys are skipped.

| Provider            | Notes                                                                                                                 |
| ------------------- | --------------------------------------------------------------------------------------------------------------------- |
| Youdao Dictionary   | Unofficial `dict.youdao.com` lookup. No key. Word entries plus sentence translation.                                  |
| Apple Dictionary    | **macOS only.** Local Dictionary.app data via Dictionary Services. No key. Best for single words.                     |
| DeepL               | API key. Optional Pro endpoint.                                                                                       |
| OpenAI-compatible   | `/v1/chat/completions` for translate; `/v1/audio/transcriptions` for STT. Works with OpenAI, OpenRouter, Ollama, etc. |
| LibreTranslate      | Self-hosted or public instance URL.                                                                                   |
| Google (unofficial) | No key. **Off by default** — can break and may violate Google ToS.                                                    |

## AI translation

Optional extra translator. **Off by default.** Youdao, DeepL, and the other providers keep running.

1. Open Settings → **AI**.
2. Turn on **Use AI translation**. This adds one extra result card.
3. Pick a provider chip: **OpenAI**, **Gemini**, **Anthropic**, or **OpenAI-compatible**.
4. Fill **API key**, **Base URL**, and **Model** for that provider. Click **Save**.

Each provider keeps its own key, Base URL, and Model when you switch chips.

| Provider | Default Base URL | Default Model | API key |
| -------- | ---------------- | ------------- | ------- |
| OpenAI | `https://api.openai.com/v1` | `gpt-6-luna` | Required |
| Gemini | `https://generativelanguage.googleapis.com/v1beta` | `gemini-3.5-flash-lite` | Required |
| Anthropic | `https://api.anthropic.com` | `claude-haiku-5-5` | Required |
| OpenAI-compatible | empty (placeholder `http://localhost:11434/v1`) | empty (placeholder `llama3.2`) | Optional for local servers |

OpenAI-compatible still needs a Base URL and a Model. The card title is **OpenAI**, **Gemini**, **Anthropic**, or **AI**.

**Allow thinking** is off by default. Leave it off unless a model requires reasoning. Off maps to the lowest thinking setting each provider allows.

The prompt is editable. Placeholders: `{text}` `{source_lang}` `{target_lang}` `{source_label}` `{target_label}`. If `{text}` is missing, the source text is appended. **Reset prompt** restores:

```text
Translate the following text from {source_label} to {target_label}.
Return only the translated text. Do not add commentary, labels, quotes, or markdown.

{text}
```

The popup card shows plain text. Surrounding markdown fences and wrapping quotes are stripped. Gemini thought parts and Anthropic thinking blocks are omitted.

If AI translation is on but the selected provider is not ready (missing key, Base URL, or Model), the AI card shows an error. Other translators still run.

This **AI** page is separate from Settings → **Providers** → **OpenAI-compatible**. That legacy card still handles chat translate and Whisper speech-to-text with its own key, Base URL, and models (defaults `https://api.openai.com/v1` / `gpt-4o-mini`). When AI is on, ready, and set to **OpenAI** or **OpenAI-compatible**, the legacy OpenAI-compatible **translate** card is skipped so you do not get two similar results. Speech-to-text still uses the Providers OpenAI-compatible settings. Gemini and Anthropic do not skip the legacy card.

Keys stay in the local `config.toml` (see [Config](#config)). They are masked in Settings, never logged, and must never be committed. Do not paste a real key into issues, screenshots, or the repo.

## Command line

```text
swtrans                      Start the app
swtrans settings             Open Settings on a running instance
swtrans words                Open saved words on a running instance
swtrans translate-selection  Trigger select-translate
swtrans --help
```

The running app listens on `127.0.0.1:18765` (configurable):

```bash
curl http://127.0.0.1:18765/selection_translate
curl http://127.0.0.1:18765/settings
curl http://127.0.0.1:18765/words
```

## Config

Saved as TOML via the `directories` crate (`swtrans/config.toml`):

- macOS: `~/Library/Application Support/dev.swtrans.swtrans/config.toml`
- Linux: `~/.config/swtrans/config.toml`
- Windows: `%APPDATA%\swtrans\swtrans\config.toml`

Saved words live in SQLite next to that directory (`vocab.db` under the app data dir).

If you already used the old `sw-dict` name, the previous config file is still read until you Save (then it writes the new path).

Defaults: hotkey `Ctrl+Alt+D`, source `auto`, target `zh`, IPC port `18765`. AI translation is off until you enable it in Settings → **AI**.

API keys in `config.toml` are stored in plain text on disk. Keep that file private and never commit it.

## Package locally

```bash
cargo install cargo-packager --locked
cargo packager --release --formats app,dmg    # macOS
cargo packager --release --formats nsis       # Windows
cargo packager --release --formats appimage,deb
```

Output: `target/packager/`. Icons: `python3 scripts/gen-icon.py`.

## License

MIT
