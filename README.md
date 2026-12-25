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
enables them, and starts the service. Codex also needs `bubblewrap`. Re-running it updates the installation. Use
`./install.sh --no-shortcut` to leave the keyboard binding unchanged.

## Keys

- **Alt+Space**: open or close fjodr
- **Up/Down** or **Ctrl+P/Ctrl+N**: move through results
- **Enter**: open the selected result or send an AI message
- **Tab**: switch to AI mode
- **Ctrl+L**: start a new conversation
- **Esc**: clear the search or close fjodr

A question asked from the search continues the last conversation for 10 minutes. After that it
starts a new one.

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

Nothing leaves the computer except what you send to the chosen agent. Search results stay in
the bar: the agent only receives the files you attach.

Claude can read, without asking, files you attach, system documentation, `/etc` and your
Hyprland and Omarchy configuration. Codex asks before every read. Every command and every
change asks first and shows exactly what will run. Secret files are not indexed and cannot be
attached. A command you approve runs as you, so read it: fjodr marks the ones that name a
secret or can destroy data.

## Speed

Measured on a desktop with 8 volumes and 2.2 million files, through the service's socket, while
the computer was busy with other work:

| Search | Median | 95th percentile |
|---|---|---|
| No match | 0.1 ms | 0.4 ms |
| One word | 0.9 ms | 1.4 ms |
| Several words | 11 to 16 ms | 17 ms |

The service uses 10 to 40 MB of memory, most of it to notice changes in every folder, and no
processor time while nothing changes. The first scan took 21 seconds for the system and home
folders and about 9 minutes for everything, on slow NTFS drives.

## Uninstall

```bash
./uninstall.sh
```

This removes the binary, service, plugin, and shortcut binding while keeping configuration
and history. Add `--purge` to remove configuration, index cache, and history.

## Licence

MIT

fjodr · by asirem
