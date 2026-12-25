# Architecture

fjodr has two parts: a bar that only draws, and a service that does everything else.

```
Alt+Space -> bar (QML, plugin of the Omarchy shell)
               |  one JSON object per line, Unix socket
             service (Rust, systemd user unit)
               |- fjodr-index   file index and search
               |- fjodr-ai      conversation with Claude or Codex
               `- apps, history, drives, configuration
```

| Folder | Holds |
| --- | --- |
| `crates/fjodr-proto` | the messages between both; the source of truth |
| `crates/fjodr-index` | scanning, the segment file, search |
| `crates/fjodr-ai` | agent processes, confirmations |
| `crates/fjodr` | the `fjodr` command: service and command line |
| `plugin` | the bar, plugin id `asirem.fjodr` |
| `packaging` | systemd unit |

## Rules

- **The bar never blocks the shell.** It runs inside the shell's process, so it does no disk, search or process work.
- **Search never touches the indexed drive.** Names, sizes and dates come from the index, so a sleeping disk stays asleep.
- **Scanning runs in its own short-lived process** (`fjodr scan`), at idle priority. A crash or its memory never reaches the service.
- **exFAT gets one thread and reuses sizes and dates.** Linux finds each name there by reading the folder from the start, under
  one lock for the drive. Names are always read again. Sizes and dates of known files come from the last scan, for 30 days at
  most: until then, only a change made on another computer can leave them wrong.
- **A drive that stayed mounted is not scanned when the service restarts.** The service remembers the mount's unique id.
- **The system never changes without a yes.** The agent runs with the user's own agent settings ignored, because those could allow
  commands in advance. No shell command ever runs without asking, whatever the agent says the command does. Without asking, it only
  reads single files: in its work folder, attached by the user, or in `/usr/share`, `/etc` and the Hyprland and Omarchy settings and
  skills. Places that hold secrets are refused outright, judged on the real path. Anything else, searches included, becomes
  `ai.confirm` with the complete operation. An approval is valid for that operation only. No answer is a no.
- **Search results stay in the bar.** The agent receives only the files the user attaches. The socket refuses the agent and
  everything it starts, so it can neither search nor approve its own requests.
- **Everything shown from outside is plain text**, except the assistant's Markdown, which never loads remote resources.
- **The service picks the model.** A local function classifies each message as light, standard or a project. Auto mode never
  lowers the tier inside one conversation. The light model may answer with a fixed marker; the service then retries once at the
  standard tier and never shows the marker. A usage limit can move the same message to the other agent, unless a step already
  started or files were attached. A project question is not sent until the user chooses **Answer here** or **Open in T3 Code**.
- **One place takes messages from the queue**, and only when nothing else is going on. A stopped turn counts until the agent
  ends it (or 3 seconds pass and the process is replaced). Messages that will not be sent go back to the user with their text.
- **Every question to the user has a random id**, and only an answer that names it counts: confirmations and projects alike.
  Only the bar may start that, with the same peer check as `ai.send`. `t3 thread start` receives the message on stdin, never as
  an argument and never through a shell.

## IDE commands

The service advertises available IDE commands in its greeting. A bare command
asks its adapter for a snapshot of sessions. Adding text after the command
prepares a task and sending it requires an explicit action. Both flows use the
same result rows and keyboard navigation. See the [adapter guide](IDE_INTEGRATIONS.md)
for the protocol and the steps to add another IDE.

## Paths

| What | Where |
| --- | --- |
| Socket (mode 0600) | `$XDG_RUNTIME_DIR/fjodr.sock` |
| Configuration | `~/.config/fjodr/config.toml` |
| Index segments, one per file system | `~/.cache/fjodr/<file system id>.seg` |
| History of opened items | `~/.local/state/fjodr/history` |
| Agent working folder | `~/.local/state/fjodr/agent` |

## Extensions (later)

The first version ships files, apps and the AI. Third-party extensions come later and keep these decisions: each one is a folder with
a manifest that declares what it contributes and what it needs, runs as its own process, speaks JSON lines like the bar does, and is
started only when something it declared is used. It never runs inside the shell or the service.
