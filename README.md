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
- **Ctrl+M**: cycle Auto, Light, Standard, Strong
- **Esc**: clear the search or close fjodr

A question asked from the search continues the last conversation for 10 minutes. After that it
starts a new one.

Run `fjodr shortcut` to set or change the shortcut. The default is `ALT + SPACE`.

## T3 Code from the bar

With the T3 Code desktop app, its `t3` CLI and `curl` installed, type `t3`
in the search field to see up to five sessions across all projects in the
local T3 Code environment. Sessions waiting for your input come first.
Each row shows the project and status. Select a row and press Enter to open it.

Type `t3 <task>` and press Enter to start a new thread with that task and open
it in T3 Code. Fjodr launches the desktop app when its local server is offline.
`project_folder` is only needed for sending tasks. Set it to a directory in a
project registered with T3 Code. If that project has no default model, the task
uses the model of the last thread you started there. Questions without a command still use the
bar's normal AI flow.

See [IDE integrations](docs/IDE_INTEGRATIONS.md) to add another command.

## Configuration

User settings live in `~/.config/fjodr/config.toml`. Index data is kept in
`~/.cache/fjodr/`, and history is kept in `~/.local/state/fjodr/history`.

In AI mode the bar picks a light, standard or strong model for each message.
A short factual question uses the light model. Files, commands, code or a long
message use the standard model. A request to create software is treated as a
project: you can answer it here with the strong model, or open it in T3 Code
when `project_folder` is set and `t3` is installed.

```toml
[models.claude]
light = "haiku"
standard = "sonnet"
strong = "opus"

[models.codex]
light = "gpt-6-luna"
standard = "gpt-6.1-terra"
strong = "gpt-6.3-astra"

# project_folder = "/home/you/Projects/my-project"
```

The older form `[models] claude = "opus"` still works and always uses that model.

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
folders and about 9 minutes for everything, on slow NTFS drives. A large exFAT drive is the slow
case: 740,000 files took 10 minutes the first time and 2 minutes on later scans.

## Uninstall

```bash
./uninstall.sh
```

This removes the binary, service, plugin, and shortcut binding while keeping configuration
and history. Add `--purge` to remove configuration, index cache, and history.

## Licence

MIT

fjodr · by asirem
