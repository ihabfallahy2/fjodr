# Changelog

## 0.3.2

- `t3 <task>` works in projects without a default model. It uses the model of the last thread
  you started in that project.
- Open the new thread also when the `t3` CLI does not return its link.

## 0.3.1

- `t3` shows up to five active or waiting sessions across all projects in the
  local T3 Code environment. Each row gives the project name.
- Open T3 Code threads whose identifiers include colons.

## 0.3.0

- Type `t3` for up to five T3 Code sessions in the configured project, with sessions
  that need your input first. Select a row to open its thread.
- Type `t3 <task>` to start a thread and go straight to it, including from a closed app.
- A shared bar interface and a guide cover adding commands for other IDEs.

## 0.2.0

- fjodr picks the model for each message: a light one for short questions, a standard one for files
  and changes, a strong one for projects. The bar shows it, and Ctrl+M changes it.
- A request for a new project can open in T3 Code. Set `project_folder` to turn this on.
- When an agent runs out of quota, the message goes to the other one, and the bar says so. Attached
  files never go along.
- A question asked from the search starts a new conversation after 10 minutes without use.
- Stopping an answer really ends it before the next message goes out.
- Writing while a confirmation appears can no longer answer it, not even with the space bar.
- Creating a file in a folder that does not exist yet asks, instead of being refused in silence.
- exFAT drives are read with far less processor time. Drives that stay connected are not read again
  when the service restarts.
- The service uses less memory after it has read many folders.

## 0.1.0

First release.

- Search files on every connected drive, internal or external, with an own index that follows changes.
- Start applications and open results from the bar, in the colours of the current Omarchy theme.
- Talk to Claude or Codex from the bar. Every command and every change asks first.
- Alt+Space opens the bar. `fjodr shortcut` changes the keys.
- `install.sh` restores the earlier version if an update fails. `uninstall.sh` removes everything it added.
