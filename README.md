# Clip

**[⬇ Télécharger Clip.exe / Download Clip.exe](https://github.com/Desarrh/clip/releases/latest/download/Clip.exe)**

Formerly Mémoire (anciennement Mémoire).

Part of [Copper](https://github.com/Desarrh/copper), a set of small Windows apps · [Clip page with screenshots](https://github.com/Desarrh/copper/blob/main/docs/memoire.md)

<p align="center"><img src="docs/capture.png" width="800" alt="Clip"><br><sub>Wallpaper: David Revoy, CC BY 4.0, peppercarrot.com</sub></p>

A long-memory clipboard and screenshot tool for Windows, written in Rust. It is a single portable exe, it runs without admin rights, and everything stays local.

- **Clipboard history kept for months**: text, images and copied files (by path). Search covers the text and the text recognised in images. A text is kept up to 1 MB (Clip tells you when it cuts one), and its first 256 KB are searched. A deleted entry can be brought back for 10 seconds (Ctrl+Z). You can pin entries, filter links, multi-select (Ctrl/Shift+click) and copy the lot, and press Alt+1…9 to paste one of the first nine.
- **On a card**: right-click for the main actions. **Ctrl+Enter** opens a link in your browser or a copied file with its program (a program file is only shown in its folder), **F2** lets you edit a text before pasting it (the original stays), **Ctrl+S** saves an image as PNG. *Never keep from this app* stops recording the app an item came from; Settings list those apps, and how long texts and images are kept.
- **Paste where you were**: **Enter** (or Alt+1…9) pastes the item straight into the window you came from; Ctrl+C or a double-click only copies. If that app runs as administrator, Windows blocks the keystroke: Clip says so and the item stays copied. A masked secret is never pasted this way until you reveal it. A setting brings back copy only.
- **Paste queue** (Ctrl+Q): copy several things in a row, then paste them one by one, in order, with Ctrl+Alt+V.
- **Quick window** (Alt+Shift+V): a small list over the app you are in, which keeps its focus. Type to search, Enter pastes, Esc closes. Snippets whose name matches come first.
- **Pin to screen** (Ctrl+Shift+P, or P while annotating): an image or a text stays on top as a small card. Drag to move, mouse wheel to zoom, double-click to close.
- **Drag and drop** any entry into another app (Explorer, Discord, a browser…): text as text, images as PNG files, files as their paths. The window stays open after a copy (option to close it), and can be kept on top (Ctrl+T).
- **Screenshots** with **Ctrl+Shift+S**: drag a region, click a window, press E for a whole screen, or D for the same area as last time. The clock button takes it 3 seconds later, so you can open a menu first (a small countdown shows, never in the picture; press again to cancel). Multi-monitor and DPI aware. You can annotate with an arrow, a box, an ellipse, a highlighter, text, step numbers or blur (its squares carry nothing of what they cover), in four colors and any thickness (mouse wheel), then pick any mark again (V) to move or delete it. **Enter** copies, **Ctrl+S** saves a PNG to the `Captures` folder of your Windows Pictures folder, **Esc** just keeps it in the history, **Shift+Esc** discards it.
- **Local OCR** (`Windows.Media.Ocr`, French and English) runs in the background at low priority on every capture and copied image.
- **Paste as** pretty or compact JSON, UPPER/lower/Title case, Windows ↔ Unix paths, trimmed or one-line text. Text copied back from the history is always plain.
- **Privacy**:
  - Detected secrets (tokens, keys, passwords, card numbers) are kept masked (••••) until you reveal them. They are excluded from search and stats, and wiped from the Windows clipboard after 30 s, or when you quit. A secret recognised in an image keeps that image out of search.
  - Password managers (`ExcludeClipboardContentFromMonitorProcessing`) and private browsing windows are never recorded.
  - Clip's windows are left out of screen sharing, recordings and remote control (on by default; turn it off in Settings or from the tray menu if you use your PC through a remote desktop app such as Parsec).
  - Storage is encrypted: the key is protected by DPAPI and each entry is encrypted with ChaCha20-Poly1305. If the history is damaged or its key is missing, Clip says so, keeps a copy, and never overwrites it.
- The window opens where you left it, on each screen.
- **Alt+V** opens the history (fallback: Ctrl+Shift+V). Win+V and Print Screen are left to Windows.
- **Today at a glance**: the history opens on today's items, shown as cards by type (link, command, image with its recognized text, hidden secret, JSON, file, text). ← → or the recent-day row go back in time; search covers the whole history, best match first (whole words before parts of words, pinned and recent items first), and tolerates a typo when nothing matches exactly. One click on the **eye** of a card (or **Space**) opens it large: the full text, selectable and scrollable, or the image fitted to the window (mouse wheel to zoom, drag to move, double-click to fit again), with Copy, Copy as…, Annotate, Pin. ← → switch to the previous / next item, **Esc** closes.
- **Whiteboards** (Ctrl+B, or the grid button in the header): a plain surface where you paste with **Ctrl+V** (text or images, at the pointer) and drop items from your history, then move, resize and delete them. Pen with color and size, eraser, text, undo / redo, zoom (mouse wheel) and pan (middle button, or Space + drag). Several named boards, saved automatically and encrypted like the history. Boards are never purged with the history, and an item on a board survives its deletion from the history. Save the board as a PNG or copy it as an image. Nothing is loaded until you open a board.
- **Snippets** (Ctrl+J, or the star in the header): named texts you paste like a history item (search, ↑ ↓, Enter; double-click copies), created from scratch or from any text in the history. Variables: `{date}`, `{heure}`, `{demain}`, `{hier}` with an offset and a format (`{date+7j:%d/%m/%Y}`), `{presse-papiers}` (the text on the clipboard) and `{champ:Name}` (asked when you paste). An unknown variable is left as is and flagged in the editor. Stored encrypted like the history and never purged with it; you can import the snippets of Launcher (nothing is removed there).
- **QR codes**: read the QR codes of an image in the history or of a capture (eye icon, Read QR code), locally and off the interface thread. The content is shown in clear with the full address of a link; Copy, and Open for http/https links only (never opened automatically). Wi-Fi and otpauth codes contain a secret and are hidden until you reveal them.
- **Updates**: built in. A badge in the header (and an *Update* entry in the tray menu) appears when a newer version is published; one click downloads it, checks its SHA-256 and restarts. Settings show the version and a once-a-day check you can turn off. The new version is tried first, and the previous one is put back if it fails to start. Copper's *Update all* is supported.
- **Appearance**: plain beige background by default; dark, light or same as Windows (followed live); an optional background image (Windows wallpaper, Spotlight, your own image or folder) from the Appearance panel or Ctrl+K.

## Language

The interface is available in **English** and **French**. It follows your Windows regional format; to switch, press **Ctrl+K** and choose *Language*.

## Command line

`Clip.exe --chercher <query> --json [--max 20]` searches the history without opening a window (secrets are never listed), and `Clip.exe --copier <id>` puts a result back on the clipboard. `Clip.exe --snippets --json` lists snippet names (never their text) and `Clip.exe --snippet <name> [--champ Field=value]…` copies the filled-in text.

`Clip.exe --stats-semaine --json [--semaine YYYY-MM-DD]` prints weekly counts (no content), for example `{"v":1,"debut":"2026-11-23","copies":12,"captures":3,"par_jour":[…]}`.

Build: `cargo build --release`. GPL-3.0-or-later license.
