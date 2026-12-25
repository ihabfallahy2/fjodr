# fjodr

A Spotlight-like search bar for Omarchy on Arch Linux and Hyprland. fjodr finds files on
connected drives and can talk to Claude or Codex.

![fjodr search results](plugin/tests/shots/dark_long_list.png)

## Install

From the repository:

```bash
./install.sh
```

The installer builds the Rust binary, installs the systemd user unit and Omarchy plugin,
enables them, and starts the service. Re-running it updates the installation. Use
`./install.sh --no-shortcut` to leave the keyboard binding unchanged.

## Keys

- **Alt+Space**: open or close fjodr
- **Up/Down** or **Ctrl+P/Ctrl+N**: move through results
- **Enter**: open the selected result or send an AI message
- **Tab**: switch to AI mode
- **Esc**: clear the search or close fjodr

Run `fjodr shortcut` to set or change the shortcut. The default is `ALT + SPACE`.

## Configuration

User settings live in `~/.config/fjodr/config.toml`. Index data is kept in
`~/.cache/fjodr/`, and history is kept in `~/.local/state/fjodr/history`.

Useful commands:

```bash
fjodr status
fjodr rescan
fjodr doctor
```

## Privacy

Nothing leaves the computer except what you send to the chosen agent. By itself, the agent
only reads files you attach, system documentation, `/etc` and your Hyprland and Omarchy
configuration; anything else asks you first, and secret files are refused. Secret folders are
not indexed. Every change asks for confirmation
first.

## Uninstall

```bash
./uninstall.sh
```

This removes the binary, service, plugin, and shortcut binding while keeping configuration
and history. Add `--purge` to remove configuration, index cache, and history.

## Licence

MIT

fjodr · by asirem
