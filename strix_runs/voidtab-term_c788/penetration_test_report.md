# Security Penetration Test Report

**Generated:** 2026-12-30 14:32:54 UTC

# Executive Summary

An authorized white-box security assessment of the **voidterm** desktop terminal emulator (Rust, GPUI, libghostty-vt) identified **28 validated vulnerabilities**: **6 High, 14 Medium, 8 Low, and no Critical**. Each finding was validated with source-level dataflow analysis and, where feasible, local component-level dynamic proof (PTY harnesses, headless UI tests, loopback server probes, and CLI reproductions), followed by an explicit counterevidence pass.

**Overall risk posture: Elevated.**

**Key findings**
- **Untrusted repository or Markdown content can execute code.** A repository-supplied `voidterm/` directory is auto-adopted as trusted project data; its `[startup] command` runs on project open, `trusted_layouts` pre-approves repository layouts, and `[startup] env` / restored session environment can override `HOME`, `ZDOTDIR`, and loader variables to execute repository startup files. Separately, opening any Markdown file containing a multi-line `qs` code block writes the block into a live shell, where the embedded newline submits and executes the first line.
- **File handling around untrusted projects is unsafe.** `voidterm export` follows symlinked notes/snippets (arbitrary file read) and writes figures through symlinked output paths (arbitrary overwrite); Markdown image destinations with `..` escape the project root into unbounded reads; media frame/clip export can create a new file at a dangling symlink target; and untrusted `session.toml` restores arbitrary file paths and directory spaces.
- **Terminal/shell integration trusts unauthenticated input.** OSC 133 shell-integration markers are accepted on public static tags, so ordinary `cat` output can forge a command block later executed by "Re-run last command" or the command palette; ungranted OSC 5522 reads return clipboard images; `voidterm run` argument quoting can be broken by terminal control characters; and the `/tmp/voidterm-shell-<pid>` fallback directory enables local rc-file hijacking.
- **Plugin capability and isolation enforcement has gaps.** A plugin can bypass its manifest event whitelist with an empty subscription, cancel another plugin's subscription, bind printable single keys globally, exploit lexical namespace/sidebar merging, enumerate other plugins' listeners and transfers, trigger an unbounded transfer chunk allocation that aborts the app, and receive the user's terminal selection without `terminal.read`.
- **Local check-then-use windows remain.** The control socket is briefly group/other-writable between `bind` and `chmod 0600`, and the HTTP file server reopens a canonicalized path without no-follow/open-at containment (requires a local writer inside the served root).

**Business impact**
Exploitation can lead to arbitrary command execution or file tampering as the desktop user, exfiltration of source code and credentials from opened repositories, clipboard-image disclosure, and loss of plugin isolation guarantees. The highest-impact issues are reachable through routine workflows: cloning and opening an untrusted project, opening a Markdown or media file, or reviewing a plugin package.

**Remediation theme**
The dominant root cause is implicit trust in repository-provided configuration and terminal/shell metadata. Remediation should center on treating project content as untrusted until approved outside the repository, authenticating shell-integration markers per session, filtering environment overrides, completing object-ownership checks in the plugin runtime/UI, and replacing check-then-use path handling with descriptor-based safe opens.

Strong existing controls were confirmed in the FFI/bounds boundary, Kitty graphics limits, plugin approval-fingerprint binding and install-time validation, static HTTP traversal defenses, tool-download hash/HTTPS verification, and dependency/secrets hygiene (no known-CVE dependencies or hardcoded secrets found).

# Methodology

**Engagement type:** White-box source assessment with local dynamic validation. No live remote or deployed network target was in scope.

**Standards referenced:** OWASP WSTG and ASVS principles, PTES assessment phases, and CVSS v3.1 for severity scoring.

**Scope:** The full product codebase — terminal/VT and FFI layers, PTY/session and SSH agent handling, plugin manifest/installation/approval and runtime, HTTP/listener/tool-download services, workspace/filesystem/editor/notes/media/quickshell features, CLI commands, and supporting build/packaging scripts. The in-tree `gpui-base` upstream fork was covered indirectly through the dependency lockfile rather than broad re-scanning.

**Activities performed:**
- Architecture, trust-boundary, and attacker-story mapping; threat-model review updated with validated outcomes.
- Source review across all product crates and CLI surfaces, emphasizing attacker-controlled paths, process/FFI boundaries, capability checks, and object ownership.
- Source-aware static triage: rule/taint-based scanning, structural AST call mapping, secret scanning of working tree and packaging scripts, and dependency/advisory review of the locked dependency set.
- Dynamic validation using local test harnesses, real PTY sessions, headless UI test flows, loopback TCP/HTTP servers, and standalone reproductions of CLI and plugin behaviors.
- Independent closure review and counterevidence assessment for every confirmed finding; suspicious candidates were either confirmed with evidence, ruled out against named controls, or explicitly tracked to resolution.

**Coverage summary:** 95 surface/risk assessments were recorded: 32 mapped to confirmed findings, 45 ruled out against named controls, 16 clean after testing, and 2 not applicable. No known-vulnerable dependency versions or hardcoded secrets were identified.

**Constraints:** Some UI-action paths (e.g., clicking a media export button or a palette command) could not be exercised end-to-end in a live graphical session; those findings rely on component-level dynamic validation plus complete source traces and are marked with calibrated confidence. Cross-user race validation was performed at the component level in a single-user sandbox, with remaining environmental preconditions stated explicitly in each finding.

# Technical Analysis

**Severity model:** 6 High, 14 Medium, 8 Low, 0 Critical (CVSS v3.1). Scoring reflects demonstrated impact and realistic preconditions; several high-impact RCE paths were rated High rather than Critical because the victim must open an untrusted project/file and relevant interactions are ordinary but not automatic.

## 1. Repository-supplied project data and automatic execution (High/Medium/Low)

The project store auto-selects `voidterm/` inside a working directory as the project data directory without an opt-in stored outside the repository (`crates/ui/src/project_store.rs`). That directory controls `voidterm.toml` (`[startup] command`, `[startup] env`, `[startup] layout`), `.voidterm/spaces.toml` (`trusted_layouts`), `.voidterm/layouts`, and `.voidterm/session.toml`.

- **Startup command and layout approval bypass (High):** `ProjectStore::data_dir/has_project/claim` accept a repo `voidterm/`; `Project::open` parses the config; `apply_project_startup` writes `startup.command` into a terminal (`crates/ui/src/workspace/layouts.rs`) with no approval prompt. The same data directory supplies `trusted_layouts`, so a repository can pre-approve its own layout startup commands (`crates/ui/src/project/store.rs`, `crates/ui/src/workspace/layouts.rs`).
- **Environment-driven shell startup execution (High):** project `[startup] env` and restored `session.toml` tab `env` reach `spawn_pty` and are applied with `Command::env` after `integration::configure` (`crates/term/src/session.rs`, `crates/ui/src/workspace/window/launch.rs`, `crates/ui/src/workspace/session/restore.rs`). Overriding `HOME`/`ZDOTDIR`/`BASH_ENV`/`PROMPT_COMMAND`/loader variables executes repository-controlled startup files, including when session command execution is disabled.
- **Automatic Markdown `qs` block execution (High):** opening a Markdown file or note syncs every `qs` fence into a live shell and writes the raw block text including newlines to the PTY (`crates/ui/src/workspace/quickshell/host.rs`, `crates/ui/src/terminal_view/quickshell/input.rs`). A two-line block submits and executes its first line on open.
- **File path and symlink issues in project workflows (Medium/Low):**
  - `voidterm export` follows symlinked notes/captures (arbitrary read) and writes figures through symlinks (arbitrary overwrite) in `crates/app/src/export.rs`.
  - Markdown image destinations with relative `..` escape the note root via `root.join` without containment in `crates/ui/src/images.rs`, leading to unbounded `fs::read`.
  - Media frame/clip export chooses output with `Path::exists()` (follows symlinks) and invokes `ffmpeg -y`, allowing a committed dangling symlink to create a file at an outside target (`crates/ui/src/media/video.rs`, `video_ops/`).
  - `session.toml` restores arbitrary `Code` paths and directory spaces outside the project (`crates/ui/src/workspace/session/restore.rs`).
  - Export embeds capture text/`cmd` without Markdown/HTML escaping and accepts unbounded capture `rows`/fence repetition for resource amplification.
- **Controls that held:** plugin approval/start gating, project-local plugin state-key isolation, symlink/size checks during plugin install, ffmpeg option injection resistance (absolute canonical paths, fixed argv), and xdg-open scheme allowlisting.

## 2. Terminal output and shell-integration trust (High/Medium)

- **OSC 133 marker forgery (High):** `MarkerGate` (`crates/term/src/marker_gate.rs`) trusts markers on static strings (`;vt=1`, `C;cmdline=`). Untrusted printed data can create `CommandStarted`/`CommandFinished` effects and a `CommandBlock`; "Re-run last command" and palette recent commands write that text plus Enter to the shell. Remote SSH panes also bypass the gate because the local `ssh` process is the session child (`crates/ui/src/terminal_view/`, `crates/vt/src/effects.rs`).
- **Clipboard image disclosure (Medium):** the OSC 5522 clipboard-read handler treats non-text MIME requests as allowed without a user grant and returns staged clipboard image bytes (`crates/vt/src/effects.rs`); the UI stages clipboard images on focus/activation.
- **`voidterm run` quoting bypass (High, Medium confidence):** `shell_quote` (`crates/app/src/control.rs`) does not filter C0 control characters; a `0x15` (Ctrl-U) in an argument is interpreted by the interactive shell line editor before parsing, executing the remainder as a new command. Verified in a real PTY; end-to-end GUI dispatch not exercised.
- **Predictable `/tmp` shell-integration directory (High, Medium confidence):** when `XDG_RUNTIME_DIR` is unset, `runtime_root()` uses `env::temp_dir()/voidterm-shell-<pid>` with unchecked `create_dir_all` and non-atomic content checks (`crates/term/src/integration.rs`), allowing a local attacker who pre-creates that directory to replace sourced rc/script files.
- **Controls that held:** libghostty-vt FFI ABI/constant layout checks, checked-size arithmetic and 64 MiB graphics cap, Kitty PNG decode caps, disabled file/temp/shared-memory graphics mediums, handle lifetime/drop ordering, `guard_ffi` unwind protection, unbounded marker gating for untagged markers, and PTY argv/env construction.

## 3. Plugin capability and isolation enforcement (Medium/Low)

Method→capability mapping in `crates/plugin-host/src/supervisor/services.rs` is complete and grant narrowing/approval fingerprints are sound, but per-object ownership and edge-case scope enforcement are inconsistent:

- Empty `events/subscribe` list skips the per-kind whitelist and leaves `EventFilter::all()` over a process-wide bus (`crates/plugin-host/src/supervisor/ui.rs`, `crates/plugin-runtime/src/events.rs`), delivering `command.submitted` and cross-plugin events.
- `events/unsubscribe` ignores the plugin id and cancels any subscription id (`crates/plugin-runtime/src/events.rs`).
- UI contribution commands accept unvalidated `default_keys`, allowing zero-capability printable-key global bindings that intercept terminal/editor keys (`crates/plugin/src/contribution.rs`, UI workspace key wiring).
- Command namespace ownership is a lexical dot-prefix; `RemovePlugin` deletes commands/views by prefix (`crates/ui/src/workspace/plugins.rs` and command registry).
- Sidebar items are merged by section string and rendered with the section owner's plugin identity (`crates/ui/src/plugin_state.rs`, sidebar rendering).
- Transfers lack per-plugin ownership; `transfer/list` exposes all transfers and `transfer/cancel` stops any, and plugin stop does not cancel transfers (`crates/ui/src/plugin_services.rs`, `plugin_transfers.rs`).
- `listener/list` returns all listeners; `ToolSpec.name` is unvalidated for `tool/list`/`tool/path` (cache escape/existence oracle); `transfer/upload` accepts an unbounded `chunk` that aborts the host via huge `vec!` allocation.
- `command/invoke` context copies the focused terminal selection without requiring `terminal.read`.
- **Controls that held:** SERVICE method capability table, grant narrowing, approval and grant fingerprints, project-local approval state isolation, manifest entrypoint containment, runtime mutation ownership for listeners/connections/HTTP servers/processes, storage isolation, view-tree limits and plain-text rendering, linear-time event regex.

## 4. Local check-then-use and concurrency (Medium)

- **Control-socket bind/chmod window:** `instance.rs::bind` creates/listens with the process umask and only then `chmod 0600`; there is no `SO_PEERCRED` check. Under a traversable socket parent and permissive umask, a cross-UID client can connect during the window; standard 0700 `XDG_RUNTIME_DIR` plus umask 022 block it.
- **HTTP file-server TOCTOU:** `resolve_path` canonicalizes and containment-checks, then `serve_request` reopens by name without `O_NOFOLLOW`/openat; a local writer able to swap entries inside the served root can serve outside-root files. Static traversal and token/route checks held, so this is not network-only reachable.
- **Media output symlink (Low):** dangling-symlink creation via `exists()` + `ffmpeg -y` (also under project/file handling above).

## 5. Supply chain and dependency hygiene (no findings)

No hardcoded secrets were found in product crates, scripts, or packaging. The locked dependency set contained no known CVEs reported by the advisory scan; only unmaintained-crate notices without CVE identifiers. Tool downloads are HTTPS-only before and after redirects, bounded in size, and SHA-256 pinned; build-time fetch scripts verify pinned artifacts.

## Attack-chain assessment

The repository-open path is the highest-impact cluster: repository `voidterm/` auto-trust chains into startup-command execution, layout pre-approval, environment-driven shell startup, session path control, and Markdown `qs` auto-execution, yielding command execution and file manipulation from a cloned project. Other findings do not compose into a zero-interaction remote compromise: plugin issues require user approval of a plugin, marker/OSC issues require terminal output plus a normal UI action, and the HTTP/socket races require local-host preconditions. No chain was found that elevates a confirmed issue to Critical; the highest confirmed severity remains High. All confirmed findings are documented in individual reports with reproduction code and root-cause locations.

# Recommendations

## Immediate (highest impact, low-to-medium effort)

1. **Stop trusting repository-provided project data.** Do not auto-adopt `voidterm/` from a working tree without an explicit user opt-in stored outside the repository; reject symlinked data directories; never auto-run `[startup] command`; require external, content-bound approval for layouts instead of honoring `trusted_layouts` from repository metadata. (`crates/ui/src/project_store.rs`, `crates/ui/src/workspace/layouts.rs`, `crates/ui/src/project/store.rs`)
2. **Disable automatic execution of Markdown `qs` blocks.** Create quickshells only on explicit user Run, or seed a single sanitized line with CR/LF and control characters stripped from both block text and expanded variables. (`crates/ui/src/workspace/quickshell/host.rs`, `crates/ui/src/terminal_view/quickshell/input.rs`)
3. **Filter environment overrides.** Reject or strip startup/loader keys (`HOME`, `ZDOTDIR`, `BASH_ENV`, `ENV`, `PROMPT_COMMAND`, `PS1`, `SHELLOPTS`, `LD_PRELOAD`, `LD_LIBRARY_PATH`, `LD_AUDIT`) from project and restored-session env; do not apply session env when command restoration is disabled; apply integration-owned env last. (`crates/term/src/session.rs`, `crates/ui/src/workspace/window/launch.rs`, `crates/ui/src/workspace/session/restore.rs`)
4. **Authenticate shell-integration markers.** Replace static `;vt=1` / `C;cmdline=` trust with a per-session unguessable nonce injected into the integration script; drop marker-supplied command text/exit-status on untrusted paths; keep marker-sourced commands out of Re-run/palette execution, and require the nonce for remote panes. (`crates/term/src/marker_gate.rs`, `crates/ui/src/terminal_view/input/command.rs`)
5. **Fix control-socket and shell-integration runtime directories.** Create the socket under a 0700 runtime directory or wrap bind in `umask 0077`, set permissions before accepting clients, and verify peer credentials (`SO_PEERCRED`); for shell integration, use a private unpredictable directory with owner/mode/symlink checks or refuse the `/tmp` fallback. (`crates/ui/src/workspace/instance.rs`, `crates/term/src/integration.rs`)
6. **Require a user grant for all clipboard content reads.** Allow only empty-MIME target listings without prompting; return `EPERM` for ungranted text and image types; stage clipboard contents only for an active user paste. (`crates/vt/src/effects.rs`, `crates/ui/src/terminal_view/input/clipboard.rs`)

## Short-term

7. **Harden export and media output.** Reject symlinked notes/snippets/figures or prove containment after `realpath`; write figures/media via exclusive temp-file creation + atomic rename with `O_NOFOLLOW`; escape capture text and `cmd` in Markdown/HTML; cap capture rows and fence replay. (`crates/app/src/export.rs`, `crates/ui/src/media/video.rs`, `video_ops/`)
8. **Contain Markdown image paths.** Canonicalize and require image destinations to remain inside the project/note root; reject non-regular files and cap file size before `fs::read`; apply the same checks in clipboard image handling. (`crates/ui/src/images.rs`)
9. **Complete plugin ownership and scope enforcement.**
   - Reject empty `events/subscribe` lists and make `events/unsubscribe` verify subscription ownership.
   - Validate command `default_keys` (require a non-printing modified chord) and track commands/views by `(PluginId, Id)` rather than string prefixes.
   - Scope sidebar items by owning plugin; scope `listener/list` and transfer list/cancel by owner; cancel a plugin's transfers on stop.
   - Validate `ToolSpec.name` as a single path component at manifest parse time and use it in `tool/list`/`tool/path`.
   - Bound `transfer/upload` `chunk` and ensure worker allocation failures return RPC errors rather than aborting the host.
   - Strip `CommandContext.terminal.selection` unless the target plugin's grant includes `terminal.read`.
   (`crates/plugin-host/src/supervisor/ui.rs`, `crates/plugin-runtime/src/events.rs`, `crates/ui/src/plugin_services.rs`, `crates/ui/src/plugin_transfers.rs`, `crates/ui/src/workspace/plugins.rs`, `crates/net/src/tools.rs`, `crates/ui/src/workspace/plugins/commands.rs`)
10. **Validate restored session paths.** Require restored `Code` paths and path spaces to resolve inside the project (or an explicitly user-approved location) before opening them.

## Medium-term

11. **Make HTTP file serving descriptor-based.** Open the canonicalized root once and serve files through `openat`/`openat2` with `O_NOFOLLOW`/`RESOLVE_BENEATH`, streaming from the opened descriptor to close the canonicalize-then-open window. (`crates/net/src/http/request.rs`)
12. **Bound remote agent allocations.** Validate the remote entry count against remaining payload length before `Vec::with_capacity`, and cap protocol collection sizes. (`crates/ui/src/ssh_agent.rs`, `crates/term/src/agent.rs`)
13. **Harden `voidterm run` input.** Reject control/escape characters in argv or transmit the command via a bracketed-paste/non-submitting mechanism instead of raw keystrokes. (`crates/app/src/control.rs`, `crates/ui/src/terminal_view/input/command.rs`)
14. **Add regression tests and fuzzing.** Add invariant tests for every confirmed class (repo-data trust, startup/env gating, marker nonce rejection, clipboard grant matrix, symlink exports, plugin ownership/path validation, socket permissions) and fuzz the VT parser/serialization and plugin RPC boundary.

## Retest and validation guidance

- Re-test the Immediate items first: opening a malicious repository containing `voidterm/voidterm.toml`/`spaces.toml`/`session.toml`, a two-line `qs` Markdown note, `cat` of forged OSC 133 content, an ungranted OSC 5522 image read, and `voidterm run` with control characters.
- Then re-test the file/media symlink cases and each plugin ownership/scope scenario with two approved plugins.
- Confirm fixes hold both at the component level (unit/integration harnesses) and in a real graphical session using a disposable user environment; repeat the HTTP symlink-swap and control-socket permission races under realistic runtime-directory settings.

