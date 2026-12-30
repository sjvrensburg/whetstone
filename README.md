# whetstone-tui

**Website:** https://sjvrensburg.github.io/whetstone/ (source under [`docs/`](docs/))

A friction-first Quarto/Markdown editor for the terminal, written in Rust. It
keeps the writing *yours*: pastes are quarantined and must be rewritten
("claim-to-own") or attributed, the optional AI coach can only ask questions
(structured coaching can't ghostwrite by design; free-text chat replies are
length-capped and screened, with a small residual risk), and an append-only
journal lets you export an honest "how this was written" disclosure.

**Privacy:** Whetstone makes **zero outbound network calls** unless you
configure a coach endpoint. Grammar checking runs locally (via Harper); the
editor itself never phones home.

## Install

Prebuilt binaries for macOS (Intel + Apple Silicon), Linux (x86_64 + aarch64),
and Windows (x86_64) ship with every release.

**Homebrew** (macOS / Linux):

```sh
brew install sjvrensburg/tap/whetstone-tui
```

**Install script** (macOS / Linux):

```sh
curl --proto '=https' --tlsv1.2 -LsSf \
  https://github.com/sjvrensburg/whetstone/releases/latest/download/whetstone-tui-installer.sh | sh
```

**Windows** (PowerShell):

```powershell
irm https://github.com/sjvrensburg/whetstone/releases/latest/download/whetstone-tui-installer.ps1 | iex
```

Or grab an archive from the [latest release](https://github.com/sjvrensburg/whetstone/releases/latest).

**crates.io** (any platform with a Rust 1.89+ toolchain):

```sh
cargo install whetstone-tui
```

From source, see **Build & run** below.

## Build & run

```sh
cargo run -- path/to/file.qmd      # opens (creates if missing)
cargo run                          # opens a fresh, untitled buffer
cargo build --release              # ./target/release/whetstone-tui
```

Launched with no file, Whetstone opens an empty, untitled buffer; `Ctrl+S`
prompts for a name (autosave and the per-document coach history stay off until
it is saved).

The UI is mouse- and keyboard-driven (Fresh/Micro-style: familiar, no modes
beyond transient menus/dialogs). Press **F1** for the keybinding cheat-sheet or
**F10** for the menu bar.

## Shell completions

Generated bash/zsh/fish/PowerShell completions ship under
[`docs/completions/`](docs/completions/). Install them per shell:

```sh
# bash
sudo cp docs/completions/whetstone-tui.bash /etc/bash_completion.d/
# zsh
cp docs/completions/_whetstone-tui "$(brew --prefix)/share/zsh/site-functions/"
# fish
cp docs/completions/whetstone-tui.fish ~/.config/fish/completions/
```

To regenerate after a subcommand change: `cargo run --example gen_completions`.

## Keybindings

| Key | Action |
| --- | --- |
| `Ctrl+S` / `Ctrl+O` | Save · open file (Save as via File menu); autosaves when idle |
| `Ctrl+Z` / `Ctrl+Y` | Undo / redo (`Ctrl+Shift+Z` also redoes) |
| `Ctrl+F` / `Ctrl+H` / `Ctrl+G` | Find · replace · go to line |
| `Shift+arrows` | Select; `Ctrl+A` select all; `Ctrl+←/→` move by word |
| `Ctrl+C` / `Ctrl+X` | Copy / cut selection (system clipboard via OSC 52) |
| `Ctrl+K` | State / edit your claim |
| `Ctrl+M` | Mark the pasted region under the cursor as a quotation |
| `Ctrl+B` | Outline — list headings and jump to one |
| `Ctrl+R` | Render the document with Quarto (saves first) |
| `Ctrl+Shift+E` / `Ctrl+Shift+X` | Export the document as HTML / plain text (no Quarto needed) |
| `Ctrl+L` | Move focus to the bottom-right pane (Coach or Suggestions tab); `Tab` switches the tab; `Ctrl+J` coaches the current selection |
| `Ctrl+E` | AI settings (provider, endpoint, API key, model, + optional judge) |
| `Ctrl+P` | Process / journal view |
| `Ctrl+T` | Theme picker (live preview) |
| `Ctrl+D` | Export the disclosure document (File ▸ Preview to view in-app) |
| `Ctrl+Q` | Quit (asks if there are unsaved changes) |
| `F10` / `F1` | Menu bar / help (the help cheat-sheet scrolls with ↑/↓/wheel) |

Mouse: click to place the cursor, click-drag to select, double-click a word,
triple-click a line, wheel to scroll, and click menu titles / dialog rows.
Typing coalesces into single undo steps. When the caret sits on (or just after)
a `()`, `[]`, or `{}` bracket, it and its matching partner are highlighted.

## Accessibility

Every action has a keyboard shortcut — there are no mouse-only flows. Two
non-color cues are layered on top of the theme colors so colorblind users can
distinguish states without relying on hue: quarantined pastes are underlined
(not just amber), and grammar issues use underline for errors/warnings versus
dim for style suggestions. Screen-reader users can drive every check headlessly
via the subcommands (`lint`, `coach`, `guard`, `ownership`, `disclosure`,
`export`, `words`) — see **Headless / agentic use** below.

## AI coach (optional)

The coach speaks two protocols so you are **not locked to one vendor**:
OpenAI-compatible Chat Completions (Ollama, LM Studio, OpenAI, OpenRouter, …)
and **Anthropic** Messages. The provider is chosen in the settings dialog
(Auto-detect / OpenAI-compatible / Anthropic); *Auto-detect* infers Anthropic
from an `api.anthropic.com` base URL and OpenAI-compatible otherwise. Configure
it in-app via **Coach ▸ AI settings** (`Ctrl+E`) — provider, endpoint, API key,
and model — applied immediately and saved to `~/.config/whetstone/coach.json`
(`0600`).

### Optional LLM judge

The same dialog can enable a **response judge**: a second model that re-screens
each coach reply and can only ever *withhold* it (never rewrite or add to it).
It runs *after* the always-on deterministic guard, so it is defence-in-depth,
not a replacement. The judge has its own model, and optionally its own provider
/ endpoint / key — blank fields inherit the coach's — so you can pair a large
local coach with a small remote judge, or vice versa. If the judge can't be
reached the coach **fails open** (the deterministic guard already passed) and
the status bar says so.

Inside that dialog, `Ctrl+T` runs a **connection test**: it fetches the
endpoint's `/models` list, so you get an immediate ✓/✗ on whether the URL and
key are right instead of finding out the first time you ask the coach. On
success the discovered models are listed — cycle through them with
`Ctrl+N` / `Ctrl+P` or click one to fill the Model field.

Any field in the dialog also accepts an **environment-variable reference** —
`env:NAME` or `${NAME}` — instead of a literal value. Only the reference is
written to `coach.json`; the value is read from the environment at request
time, so a secret key need never be stored on disk. For example, set the API
key field to `env:OPENAI_API_KEY` and export that variable in your shell.

Environment variables still work and override the saved file at startup:

| Variable | Meaning |
| --- | --- |
| `WHETSTONE_BASE_URL` | e.g. `http://localhost:11434/v1` (no trailing slash) |
| `WHETSTONE_API_KEY` | bearer token (optional for local servers) |
| `WHETSTONE_MODEL` | e.g. `llama3.1`, `gpt-oss:latest` (default `gpt-oss:latest`) |
| `WHETSTONE_PROVIDER` | `openai` or `anthropic` (omit to auto-detect from the URL) |
| `WHETSTONE_JUDGE` | `1`/`true` to enable the LLM judge |
| `WHETSTONE_JUDGE_MODEL` | judge model (blank inherits the coach model) |
| `WHETSTONE_JUDGE_BASE_URL` / `WHETSTONE_JUDGE_API_KEY` / `WHETSTONE_JUDGE_PROVIDER` | judge endpoint overrides (blank inherits the coach's) |

Every coach reply is screened before it is shown (length cap, rewrite/dictation
patterns, n-gram overlap with the draft, and the forbidden-label guard) — and,
if the judge is enabled, by the LLM judge on top of that. The draft and your
message (plus each prior chat turn on replay) pass a best-effort injection
screen before egress — defense-in-depth on top of the untrusted-channel wrapping
and the reply guard, not a guarantee against a determined bypass.

## Preferences

| Variable | Meaning |
| --- | --- |
| `WHETSTONE_THEME` | theme name, e.g. `Fresh Dark` (see the theme picker) |
| `WHETSTONE_FRICTION` | friction level `0`–`3` (Quiet / Coach / Engaged / Deep Work) |

The theme and friction level chosen in-app persist to
`~/.config/whetstone/ui.json`; the env vars override them at startup. The
friction level drives the paste-quarantine threshold, the claim-to-own floor,
the teach-back cadence, and — at "Engaged"/"Deep Work" — proactive
push-cadence coaching that reviews each finished paragraph.

### Per-instrument friction overrides

The four dial-able instruments can each be pinned to their own level,
independent of the global preset. Open the **View** menu and click a
row to cycle it: *off* (follow the preset) → Quiet → Coach → Engaged → Deep
Work → *off*. A checked row is currently overridden. This lets you, say, keep
the global preset at "Coach" but turn the paste quarantine up to "Deep Work",
or switch on proactive push-cadence coaching without raising everything else.

| Instrument | What it tunes |
| --- | --- |
| Paste quarantine | the paste size that triggers quarantine |
| Claim-to-own | how much rewriting clears a paste mark |
| Teach-back | the per-paragraph teach-back cadence |
| Push cadence | proactive coaching cadence (off below "Engaged") |

Overrides persist to `ui.json` alongside the preset. They can also be set at
startup via `WHETSTONE_FRICTION_<INSTRUMENT>` (`PASTE`, `CLAIM`, `TEACHBACK`,
`PUSH`) — a level `0`–`3`, or `off`/`none`/`preset` to clear a saved override.
An institutional floor (when set) still applies to every instrument: an
override can raise an instrument or lower it, but never below the floor.

## Diagnostic log

Coach and judge errors are clamped to one status-bar line and scrubbed of
secrets before they're shown, and a panic kills the process before its message
can appear — neither leaves enough to debug from. Whetstone writes the full
(still secret-scrubbed) text of those failures, plus a backtrace on a crash, to
a diagnostic log:

- Default location: `$XDG_STATE_HOME/whetstone/whetstone.log` (falls back to
  `~/.local/state/whetstone/whetstone.log`; `%LOCALAPPDATA%\whetstone` on
  Windows — Local, not Roaming, so the log doesn't follow you across machines).
- Override with `--log-file <path>`, or `WHETSTONE_LOG_FILE`. The path is shown
  at the bottom of the in-app help (`F1`).
- Verbosity: `--log-level` / `WHETSTONE_LOG_LEVEL` — `off`, `error`, `warn`, or
  `info` (default `info`).
- Disable entirely with `--log-file off`. The log rotates to `.log.old` past
  256 KiB, keeping one generation of history.

## Coach-conversation persistence

The coach chat is mirrored to disk per document, so reopening a file restores
its coaching thread. History lives under
`$XDG_CONFIG_HOME/whetstone/coach-history/` (falling back to
`$HOME/.config/...`), keyed by the document's absolute path, `0600` on Unix
since the writer's own messages may quote draft prose. Resetting the
conversation (Coach ▸ Reset conversation) clears the saved copy. New/unsaved buffers keep no
history (there's no stable key until the file has a path). Only the chat is
stored — the process journal stays metadata-only and the draft is never written
here.

## Journal & paste marks across sessions

The process journal is saved beside the document, as
`<document>.journal.jsonl` (`essay.qmd` → `essay.qmd.journal.jsonl`), so the
disclosure covers every session and not just the current one. It holds metadata
only: event types, times, sizes, locations, and your own stated claim. Keep it
with the document when you move or rename it. It appears once you have saved
something you wrote; just viewing a file never creates one.

The disclosure also says what the journal can't cover: text that was there
before the journal began, a document whose length changed between sessions, and
journal entries that could not be read. A damaged journal is renamed to
`….bak`, never deleted. *Save as* takes a copy of the journal to the new file.

Unresolved paste marks survive closing the editor too. Measuring how much you
have rewritten needs the original pasted text, which is not metadata, so it is
kept apart from the journal: under `$XDG_STATE_HOME/whetstone/paste-marks/`
(falling back to `~/.local/state/...`; `%LOCALAPPDATA%` on Windows), `0600` on
Unix, and deleted once every paste in the document is resolved. Those files
don't travel with the document, so on another computer earlier pastes stay
listed as unresolved.

## Outline & navigation

Press **Ctrl+B** (or **View ▸ Outline…**) to open a document outline: every
Markdown heading, indented by level. Move the selection with ↑/↓ (or the wheel)
and press **Enter** to jump the cursor to that section; **Esc** closes it. The
heading the cursor is currently in is pre-selected when the outline opens.

## Render with Quarto

Press **Ctrl+R** (or **File ▸ Render (Quarto)**) to render the current document.
Whetstone saves first, then runs `quarto render <file>` in the background so the
editor stays responsive. On success the status bar confirms it; if the render
fails (or Quarto isn't installed), the captured output opens in a scrollable
overlay so you can read the error. Requires [Quarto](https://quarto.org) on your
`PATH`.

## Export (HTML / plain text)

For when you want a readable artifact without installing Quarto, press
**Ctrl+Shift+E** (**File ▸ Export HTML**) for a standalone HTML document or
**Ctrl+Shift+X** (**File ▸ Export text**) for the rendered preview as plain
text. Both write next to the source (`<name>.html` / `<name>.txt`), use the same
markdown parser as the preview pane, and pass the forbidden-label guard so an
export can't carry proof-of-personhood language. The headless `export`
subcommand does the same for scripts and CI.

## Grammar & suggestions (Harper)

Grammar/spell checking is local (via `harper-core`, no external calls). Issues
are underlined in the editor and also collected in a **Suggestions** tab in the
bottom-right pane — switch to it from the **View ▸ Suggestions** menu, by
clicking the tab header, or with `Ctrl+L` then `Tab`. In the list, `↑`/`↓`
select (scrolling the editor to the issue) and **Enter** applies the suggested
fix as a single undoable edit (number keys `1`–`9` pick among multiple
suggestions). Applying a fix is a normal local edit — it is *not* journaled as
AI assistance.

Open **View ▸ Grammar (spelling)…** to choose the **dialect** (American,
British, Canadian, Australian, Indian) and to toggle individual lint rules on or
off; choices persist to `ui.json`. `WHETSTONE_DIALECT` overrides the dialect at
startup.

## Headless / agentic use

Besides the editor, `whetstone-tui` exposes non-interactive subcommands that
print JSON, so an agent, script, or CI step can drive the same core logic. A
bare file path still opens the editor.

```sh
whetstone-tui lint file.qmd                       # Harper diagnostics + fixes
whetstone-tui lint file.qmd --strict              # exit non-zero if issues found (CI)
whetstone-tui coach file.qmd --message "…"        # one guarded (+ judged) coach turn
whetstone-tui coach file.qmd --message "…" --journal file.qmd.journal.jsonl   # also journal the consult
whetstone-tui guard --reply "…" --draft file.qmd  # screen an arbitrary reply
whetstone-tui ownership --original a.txt --current b.txt   # claim-to-own survival
whetstone-tui disclosure --journal essay.qmd.journal.jsonl --doc-id essay.qmd
whetstone-tui export file.qmd --format html       # standalone HTML (no Quarto)
whetstone-tui export file.qmd --format text       # rendered plain text
whetstone-tui words file.qmd                      # word/char/line counts (JSON)
```

## Screenshots

PNG screenshots of the TUI are rendered in-process (no external tools) from the
same headless harness the tests use:

```sh
cargo run --features screenshots --example screenshots   # → docs/screenshots/
```

## Not yet implemented

By design, Whetstone focuses on writing one piece well. The following are
deliberately out of scope (single-document / single-buffer) or not yet built:

- **Multiple files / tabs** — the editor is single-document by design, to keep
  you focused on one piece.
- **PDF export** — HTML and plain-text export ship now (see Export above); PDF
  via a headless browser or system toolchain is a planned follow-up.
- **Keybinding customization** — shortcuts are fixed; there is no keymap config
  file yet.
- **Project-wide search** — find/replace is in-document only.

If you need any of these today, the headless subcommands let you script around
the gaps (e.g. `export` to HTML, then a separate tool for PDF).

## License

Released under the [MIT License](LICENSE).
