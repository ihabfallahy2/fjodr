# fjodr (`asirem.fjodr`)

Spotlight-like search and AI overlay plugin for the Omarchy shell.

## Keyboard Shortcuts

### Global
- **Alt+Space** (Hyprland `GlobalShortcut` `fjodr:toggle`): Open or close fjodr.

### Search Mode
- **Up / Down**, **Ctrl+P / Ctrl+N**: Move selection up or down.
- **PageUp / PageDown**: Move selection by 5 rows.
- **Enter**: Run the selected row's primary action (or ask the AI if the Ask row is selected).
- **Ctrl+Enter**: Reveal the selected item in the file manager.
- **Ctrl+C**: Copy the selected item's path (when no text is selected in the search input).
- **Ctrl+Shift+C**: Copy the selected file itself.
- **Ctrl+T**: Open a terminal in the selected item's folder.
- **Tab**: Switch to AI mode with the typed text (attaches the selected file/folder as context only if you explicitly moved selection onto it; or opens a pending confirmation if one is waiting).
- **Esc**: Clear search text, or close fjodr if empty.

### AI Mode
- **Enter**: Send message.
- **Shift+Enter**: Insert a new line.
- **Ctrl+Tab**: Switch between available AI agents (`claude` / `codex`).
- **Ctrl+.**: Stop the current AI turn.
- **Ctrl+L**: Start a new conversation.
- **Ctrl+M** or a click on the model choice: Cycle Auto → Light → Standard → Strong → Auto. A model fixed in the configuration cannot be cycled.
- **Esc**: Return to Search mode without stopping the AI turn.

### Project Panel
- **Left / Right** or **Tab**: Switch focus between **Answer here** and **Open in T3 Code**.
- **Enter**: Activate the focused button after the 500 ms safety guard. The focused button shows a bar underneath.
- **Esc**: Return to the message, which is kept.

### Confirmation Panel
- **Left / Right** or **Tab**: Switch focus between **No** and **Yes**.
- **Up / Down** or **PageUp / PageDown**: Scroll the action details.
- **Enter**: Activate the focused button (after the 500 ms safety guard and once scrolled to the end for **Yes**).
- **Esc**: Deny (**No**).
