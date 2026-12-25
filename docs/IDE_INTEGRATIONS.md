# Adding an IDE integration

An IDE integration adds a command to Fjodr's search field. The bare command
shows sessions that can be resumed. The command followed by text starts a new
session when the user presses Enter or clicks the action. Commands match a full
first word and are case-insensitive. Questions and searches use the regular
bar when their first word has no registered command.

## Adapter contract

Implement `Ide` in [the service's integration module](../crates/fjodr/src/integrations/mod.rs)
and register it in `ADAPTERS`. [The T3 Code adapter](../crates/fjodr/src/integrations/t3.rs)
is a complete example.

1. Choose a unique lowercase command using letters, digits or hyphens, beginning
   with a letter. Supply the IDE's display name. Fjodr advertises the command
   only if `available` finds the local integration.
2. Implement `sessions` with the IDE's read-only API or CLI. Return up to five
   actionable sessions, with those waiting for the user first and the most
   recent first within each state. Return a short title, a standard state and
   an opaque target. Keep this operation bounded and leave the IDE closed if
   it was closed. An empty list, an offline IDE and a missing project setting
   have distinct responses.
3. Implement `open` to navigate the desktop app to the exact session. Validate
   the target against the IDE's link format before using the OS opener.
4. Implement `start` to submit the exact task and open the resulting session.
   Use the configured project or document any IDE-specific setting. Pass text
   on standard input or through a structured API. If the IDE needs to start,
   wait for readiness with a deadline. Retry submission only when the IDE has
   explicitly reported that it could not accept it. When creation succeeded
   and navigation failed, return the created session's identifier in the error.

The service owns the targets. The bar sends a query ID and row number to open
a session and can reference only the last snapshot on its current connection.
The existing trusted-bar check applies to all IDE requests. Approval requests
stay in the IDE. New integrations share the existing layout with a title and
one line for the optional project name and the session status.

Test a closed IDE, a session waiting for input, a successful handoff, a failed
navigation after creation and an ordinary question in the bar. Stub the IDE
for automated tests so they never start real agent tasks.

## T3 Code session list

The T3 adapter discovers the local server from T3 Code's runtime metadata,
checks its V2 environment descriptor and reads the [shell snapshot](https://github.com/pingdotgg/t3code/issues/10929).
It uses the CLI to issue a short-lived `orchestration:read` session, sends the
bearer over loopback and revokes it after the request. The service keeps only
the top five summaries and desktop targets for that query. The send path still
uses the configured project and the CLI's thread creation command.
