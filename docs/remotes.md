# Remotes, remote projects, and `voidterm <path>`

Design spec. Scope: the remotes store, the persistent remote agent, remote projects
(the working tree is on a remote host), remote file trees and editor opens, and the
`voidterm [file]` CLI behaviour inside both local and remote voidterm shells.

## Decisions

The following were chosen up front and shape the rest of this document.

| Area | Decision |
| --- | --- |
| Project state | **Local-only.** `voidterm.toml`, `.voidterm/{spaces.toml,layouts/,vars.toml,session.toml}` live in the local app store keyed by `(remote id, canonical remote root)`. Only working-tree files come from the remote host. |
| Agent lifecycle | **Persistent per-host daemon**, shared by all local windows, reconnectable; a short-lived SSH stdio proxy attaches to it. The daemon owns remote PTYs, file operations, watches, search, git and the remote IPC socket. |
| Remotes store | **SSH only.** Stored remotes define SSH connection fields (host, user, port, identity, ProxyJump, validated extra args) and merge with `~/.ssh/config` hosts. No Docker/WSL transports in this spec. |
| Hiding git remotes | Heuristic on `~/.ssh/config` entries (`User git`, known git provider alias/hostname), plus a "show hidden" toggle and manual hide/unhide. Stored remotes are never auto-hidden. |
| `voidterm [file]` | Code-like: files open as tabs in the window/space that owns the calling shell via a per-shell IPC env hook; `-r/--reuse-window`, `-n/--new-window`, `-g/--goto path:line[:col]`, `-` for stdin; directories keep project/path-space launch behaviour. External terminals use the local control socket. Remote shells get an agent-installed `voidterm` shim on `PATH` talking to the daemon's IPC socket. |
| Remote parity | Notes/Spaces, file tree, editors and media, search and git, terminals/session/layouts, variables and plugins. |

## Prior art

Facts verified from upstream documentation and source, used to pick the shape:

- **VS Code Remote-SSH**: local UI plus a remote server installed and managed by
  the client; the server runs as the SSH user and is not wired into login scripts.
  Remote extensions talk to the workspace directly. The remote `code` CLI is a
  standalone app that connects through a pipe passed in `VSCODE_IPC_HOOK_CLI`
  (created per window/session); the server forwards the request to the local
  window, so `code file` in a remote integrated terminal opens in that window.
  `code` supports `-r/--reuse-window`, `-n/--new-window`, `-g/--goto file:line`,
  `-` stdin and `--wait`.
- **Zed remote development**: local UI and proxies; a remote server owns project
  stores (worktree, LSP, git, terminal, tasks). The server binary is versioned
  per release and either downloaded on the remote or uploaded over SSH; a proxy
  mode starts/reconnects to the daemon so a dropped SSH connection can reattach.
  Local settings/user state stay local; server settings live on the server.
  Zed's docs list "can't open files from the remote terminal by typing `zed`"
  as a known limitation.
- **Our shape**: Zed's persistent daemon/proxy plus VS Code's remote CLI IPC
  shim, with a local mirror of the remote working tree (explicit product
  requirement: remote project files are still stored locally), and local-only
  project metadata.

References: VS Code Remote FAQ (`/docs/remote/faq`), VS Code CLI docs
(`/docs/configure/command-line`), VS Code `src/vs/server/node/server.cli.ts`,
Zed remote development docs (`https://zed.dev/docs/remote-development`).

## Current implementation and gaps

Evidence from the tree:

- `crates/ui/src/ssh.rs` lists only concrete top-level `Host` aliases from
  `~/.ssh/config`; no stored remotes, no host/port fields, no git filtering.
- `crates/ui/src/ssh_agent.rs` and `crates/term/src/agent.rs` implement one
  ephemeral `ssh -T` stdio agent per host per app process. The binary is the
  local `current_exe()` uploaded under an FNV hash; this only works when the
  remote can execute the local build (same OS/arch/libc). The agent's request
  loop is single-threaded: `FS_READ`, recursive `FS_COPY`, `FS_LIST` and a
  `git` subprocess all run inline and stall every PTY on the host. Frames are
  limited to 64 MiB and hold a whole file; requests time out after 5 s.
- `crates/ui/src/remote_fs.rs` is a global `HashMap<PathBuf, Sink>` of
  write-through closures keyed by mirror path. Sinks are registered only in
  `open_remote_file`, never unregistered, and called from the editor's atomic
  write path (`code_view::write_through_temporary` reads the whole file back
  and does a blocking 5 s RPC).
- `crates/ui/src/workspace/remote.rs` owns a single window-global `RemoteTree`
  that follows the first remote terminal's cwd. It has no hidden/ignored
  filters, no git status, no binary marks, no filter mode, no persistence, and
  the tree root moves whenever the shell `cd`s. Files are mirrored under
  `data_dir()/remote/<safehost>-<hash>/tilde|root/...`, opened by downloading
  into the mirror, and edited through the sink. Conflicts compare local mirror
  stamps only, so remote edits are not detected.
- Remote spaces (`SpaceEntry::remote_path`) are terminal-only, are not
  persisted in sessions, and projects cannot be opened on a host.
- `crates/app/src/main.rs` rejects file paths (`Launch` requires a directory).
  `voidterm file` inside a shell therefore fails; a forwarded launch always
  creates a new window. `term/src/pty.rs` sets only `VOIDTERM=1` and
  `TERM_PROGRAM=voidterm`; there is no per-shell IPC handle.
- Local tree, search and git helpers live directly in
  `crates/ui/src/workspace/{tree/scan.rs,search.rs,git.rs}` and read local
  files; remote parity needs the same logic on the daemon.

## Target architecture

```mermaid
flowchart LR
  subgraph Local["Local voidterm app process"]
    UI["Workspace / windows"]
    CAT["Remote catalog + remotes.toml"]
    SVC["FileService / RemoteSync / mirror"]
    LIPC["Local control socket"]
    CLI["voidterm CLI"]
    AC["Agent client (per-host connection)"]
  end
  subgraph SSH["OpenSSH ControlMaster"]
    MUX["ssh -T proxy streams"]
  end
  subgraph Host["Remote host (same user)"]
    D["voidterm agent daemon"]
    PTY["remote PTYs"]
    FS["fs / watch / search / git"]
    RIPC["remote IPC socket (0600)"]
    SHIM["voidterm shim on PATH"]
  end
  UI --> CAT
  UI --> SVC
  SVC <--> AC
  CLI --> LIPC --> UI
  AC <--> MUX <--> D
  D --> PTY
  D --> FS
  SHIM --> RIPC --> D
  D -->|"IPC_OPEN request/response"| AC
```

New crate `crates/remote` holds the protocol, the client side, the daemon
server and the remote CLI IPC client. `term` keeps PTY spawning/session and
its shell integration; `ui` depends on `remote`. The current
`term::agent` server and `ui::ssh_agent` client move into `crates/remote` so
one type set defines both ends.

Extract the tree walk, ignore matching, binary probe, ripgrep/fallback search
and git status parsing from `crates/ui/src/workspace/{tree/scan.rs,search.rs,
git.rs}` into shared code (e.g. `crates/workspace-fs` or a module in `remote`)
used by both local UI and the daemon. Remote behaviour must not drift from
local behaviour.

## 1. Remotes store and discovery

### 1.1 Model

Replace `RemoteHost { alias }` with:

```rust
pub struct RemoteId(String); // "ssh-config:<alias>" or stored ULID
pub struct Remote {
    pub id: RemoteId,
    pub name: String,
    pub source: RemoteSource,        // SshConfig { alias } | Stored
    pub ssh: SshTarget,              // host, user, port, identity, proxy_jump
    pub ssh_args: Vec<String>,       // validated extra arguments
    pub hidden: Option<bool>,        // manual override
    pub hidden_reason: Option<HiddenReason>, // GitRemote heuristic on ssh-config hosts
}
```

`SshTarget` fields: `host` (required), optional `user`, `port`, `identity_file`,
`proxy_jump`. `ssh` arguments are built as an argv array, never through a local
shell: `ssh [-l user] [-p port] [-i identity] [-J proxy] [-o ...] <ssh_args>
-S <control socket> <host> <remote command>`. Reject host/args starting with
`-`, containing whitespace/control characters, or reserved options that break
the design (`-S`, `-O`, `-T`, `-t`, `-N`, `-o ControlMaster...`). OpenSSH keeps
owning authentication, known hosts, ProxyJump and config lookup for the host.

Control sockets stay per app process, keyed by a hash of `RemoteId` plus pid
so two stored remotes that share a host alias do not collide.

### 1.2 Store file

`data_dir()/remotes.toml`, written atomically with private permissions:

```toml
version = 1

[[remotes]]
id = "01JZ..."                 # ULID, stable local identity
name = "build-box"
host = "build.example.com"
user = "deploy"                # optional
port = 2222                    # optional
identity_file = "~/.ssh/build" # optional
proxy_jump = "bastion"         # optional
ssh_args = []                  # optional; validated
hidden = false                 # optional manual override

[ssh_config]
hidden = ["github.com"]        # manual hide overrides, by alias
shown = ["gitlab-work"]        # manual unhide overriding the heuristic
```

Remote projects are recorded in `data_dir()/remote-projects.toml` (id,
remote id, canonical remote root, display name, last opened) so the folder
picker's recent list works across restarts. Project local data lives under
`data_dir()/remote-projects/<key>/` where `<key>` is a stable hash of
`(remote id, canonical remote root)`; it contains the local-only
`voidterm.toml`, `.voidterm/spaces.toml`, `.voidterm/session.toml`,
`.voidterm/layouts/` and `.voidterm/vars.toml`.

### 1.3 Discovery and merge

- Read top-level `~/.ssh/config` as today, extended to parse each concrete
  `Host` block's `HostName` and `User` for the git heuristic. `Include`, `Match`
  and wildcard entries remain OpenSSH's business; not listed, still usable if a
  stored remote names that alias.
- A stored remote whose `host` equals a config alias and which sets no
  user/port/identity/proxy_jump/ssh_args overrides that discovered entry's
  name and visibility; otherwise both entries are listed.
- `reload_remotes` re-reads both sources. No entry is deleted from
  `~/.ssh/config`.

### 1.4 Git-remote heuristic and hidden state

Computed for discovered `~/.ssh/config` entries only, case-insensitively:

- `User` (from the config block) is `git`; or
- alias or `HostName` equals or is a subdomain of a built-in provider list
  (`github.com`, `gitlab.com`, `bitbucket.org`, `codeberg.org`, `git.sr.ht`,
  and `gitlab.*`/`github.*` hosts). The list is a single constant, easy to
  extend.

Manual overrides in `[ssh_config]` win: `shown` un-hides a heuristic match,
`hidden` hides anything. Stored remotes are never auto-hidden. The effective
hidden flag is `manual.unwrap_or(auto)`. The remotes menu and settings page
show visible entries by default, plus a "Show hidden (N)" toggle that reveals
hidden entries with a reason badge. Hidden entries remain connectable by typing
an alias in the stored-remote form or via the toggle.

### 1.5 UI

- **Remotes menu** (`workspace/overlays.rs`, `sidebar/remotes.rs`): visible
  unconnected remotes; "Show hidden"; "Add remote…" (opens the Remotes settings
  page focused on the new form); "Manage remotes…". Selecting a remote is a
  single **Connect** action: it opens (or jumps to) that host's remote space in
  the current window, with no open-folder/open-terminal choice dialog. It works
  in both project mode and terminal mode; if the sidebar was folded, Connect
  unfolds it and opens the explorer.
- **Settings → Remotes** (`workspace/settings/pages.rs`): list discovered and
  stored remotes with source badge, auto-hidden reason, a **Connect** action,
  hide/unhide toggle, edit/delete for stored entries, and the add form.
  Validation shows connection field errors before saving.
- **Remote space**: Connect adds a remote terminal space named `host: ~`
  (following the shell's remote cwd) and activates it. The Files explorer shows
  the remote directory at `host: /resolved/path`, unfolded by default, with a
  "Loading files…" row while the shell authenticates and the daemon scan is in
  flight. The explorer keeps polling while a remote space is active, so a slow
  interactive SSH login does not exhaust retries; transient agent start errors
  surface a banner and retry after a few seconds. There is no Open Folder button
  in the Files header: `Open Folder` lives in the command palette and the tree's
  directory context menu.
- **Creating a remote project**: two routes.
  1. **New project…** modal: pick a remote host chip under **Location** (or
     keep **Local**), enter an absolute path or `~/path`, and Create. Missing
     remote folders are created, SSH auth runs if needed, and the window becomes
     the remote project once its mirror is synced.
  2. With a remote space active, use **Open Folder** from the command palette or
     a directory's tree context menu; the picker lists recent host folders above
     the remote directory browser.
  Either route turns the current window into a remote project over the local
  mirror in place, with its note spaces and the remote project root unfolded in
  the explorer.
 - **Remote project window**: looks like a local project window. Spaces section
   contains its note spaces; the sidebar shows `host: /remote/root`; the file
   tree root is the remote project root. The title is prefixed `[SSH: host]`.
   Remote projects are listed in the workspace switcher's Projects list with a
   server icon instead of a folder icon; clicking one reconnects and opens it.
   Right-clicking one offers **Delete**: it forgets the local record, removes
   the local mirror and notes data, and never touches the remote folder.
   A remote project's first terminal opens on the remote host, not as a local
   shell in the mirror directory.

## 2. Persistent remote agent

### 2.1 Deployment and lifecycle

- Agent binaries are shipped per remote target as static builds (at minimum
  Linux x86_64 and aarch64, e.g. musl) or downloaded/uploaded from a trusted
  release source; the current "upload local exe" path is usable only when a
  probe (`uname -s -m`, libc) matches. The bootstrap script probes target
  info, checks `~/.cache/voidterm/agents/agent-<hash>` (dir 0700, file 0700)
  and uploads if missing, existing READY/UPLOAD handshake style. If no agent
  binary is available for the target, terminal-only SSH still works; remote
  projects report "remote host does not support the voidterm agent".
- Daemon socket: `$XDG_RUNTIME_DIR/voidterm/agent-v<major>.sock` (fallback
  `$HOME/.cache/voidterm/run/` with 0700 dir) created 0600. The socket name
  includes the protocol major; a newer major runs alongside an old daemon.
  `HELLO` carries protocol major/minor, capability bits, platform, uid, pid,
  and binary hash. The client refuses incompatible majors, checks capabilities
  before using optional requests, and reuses a same-major daemon.
- A short-lived remote process `voidterm agent connect --socket <sock>` acts as
  a stdio proxy: it connects to the daemon, spawns it detached (`setsid`,
  stdio to `$XDG_STATE_HOME/voidterm/agent.log`, mode 0600) if missing, then
  bridges bytes. The local app spawns it with
  `ssh -T -S <control socket> -o ControlMaster=no ... <host> "<binary> agent connect ..."`.
  SSH still uses the per-host OpenSSH ControlMaster for authentication and
  multiplexing; the daemon itself is not tied to one SSH channel.
- Because a remote project can be opened without first opening a terminal, a
  missing ControlMaster is established by a temporary in-window terminal
  overlay running `ssh -tt -S <sock> -o ControlMaster=auto -o ControlPersist=600 ... <host>`.
  The user answers host-key/password/2FA prompts there; once the control
  socket exists the overlay closes (or stays with the error and Retry on
  failure). No prompts are ever printed into a background log.
- Lifecycle: daemon keeps PTYs running across connection drops. Policy:
  sessions survive with no attached client for a reconnect grace window
  (default 120 s); daemon exits when it has no clients and no sessions for 60 s.
  On clean app quit (last window), the app sends `shutdown` to daemons it
  started so remote shells do not outlive the app; a crashed app leaves the
  daemon to idle-exit. Timeouts are constants, env-overridable for tests.
  App restart creates fresh shells (session restore), not reattached old PTYs.
- Multiple local windows share one daemon connection per host in the app
  process. Multiple app processes (unusual, different users impossible on the
  same control socket) may attach; daemon routes IPC by terminal origin token
  to the owning client, falling back to the most recently attached client.

### 2.2 Concurrency and limits

- The daemon runs PTY pumping on its own loop and executes FS/search/git/tree
  work on a bounded worker pool (e.g. 4-8 threads) with a per-connection
  in-flight limit. Nothing blocking (`fs::read`, recursive copy, git
  subprocess) runs on the PTY loop. Long operations support cancellation
  (connection drop or explicit cancel), and results are dropped for cancelled
  ids. Watchers and searches have per-connection quotas.
- Stdin/stdout of the daemon's proxy connection carry frames with backpressure;
  file transfers are chunked (≤ 1 MiB per frame, bounded in-flight, checksum or
  ETag verified at commit) instead of whole-file 64 MiB frames. Frame length
  guard stays (smaller cap, e.g. 8 MiB).
- Request ids are per connection; responses are keyed by id. All mutations
  carry an operation id so a request whose response was lost in a reconnect can
  be deduplicated within the reattach window; reads are safe to retry.

### 2.3 Protocol v2

Keep the compact framed envelope shape (`kind: u8`, `id: u32`, `length: u32`,
payload) with protocol major in the socket/HELLO rather than the header. Add
capability bits and these message families (names indicative; exact byte
layout lives in `crates/remote/src/protocol.rs` with round-trip tests):

- Session/health: `HELLO`, `PING`, `PONG`, `SHUTDOWN`, `ERROR`.
- PTY: `OPEN` (rows, cols, cwd, env, `origin_token`), `OPENED` (stable PTY
  session id), `INPUT`, `RESIZE`, `CLOSE`, `DATA`, `CLOSED`;
  `ATTACH {sessions: [(stable_id, last_seq)]}` returns per-session replay from
  a bounded per-PTY output ring buffer (e.g. last 4 MiB) or marks a gap; live
  `DATA` continues with monotonic sequence numbers. The shell gets
  `VOIDTERM=1`, `TERM_PROGRAM=voidterm`, `VOIDTERM_IPC=<daemon ipc socket>`,
  `VOIDTERM_TARGET=<origin_token>`, `PATH=<agent bin dir>:$PATH`.
- FS queries: `STAT(path)` (type, size, mtime_ns, ctime_ns, inode, etag,
  symlink target), `LIST_DIR(path, include_hidden)` (entries), `TREE_SCAN(...)`
  (same parameters/rows/git changes/binary marks as local tree scan),
  `READ` (chunked; returns etag and size), `SEARCH` (streaming results, cancel
  id, ripgrep when present else shared fallback walk).
- FS mutations: `WRITE_BEGIN(path, base_etag, create_only, preserve_mode)`,
  `WRITE_CHUNK(transfer, offset, bytes)`, `WRITE_COMMIT`, `WRITE_ABORT`;
  `MKDIR`, `RENAME` (no overwrite), `COPY` (recursive, no overwrite),
  `REMOVE` (recursive for dirs). Writes use a temp file beside the destination
  then atomic rename, preserving permissions; commit fails with `CONFLICT` and
  the current etag when `base_etag` does not match. A `None` base with
  `create_only` fails if the target exists. All mutations return the new
  etag/version when applicable.
- Watches: `WATCH(path, recursive?, watch_id)`, `UNWATCH`, and async
  `FS_CHANGED` events. The daemon uses inotify (`notify`, same crate as the app)
  with overflow fallback to full rescan; events are coalesced/debounced.
- Git: `GIT_INFO(root)` (branch + optional working-tree changes using the
  shared `git status --porcelain=v1 -z --untracked-files=all --no-optional-locks`
  parser), cached with invalidation on watch events/focus and a small TTL for
  polling callers.
- Remote CLI IPC: daemon listens on a 0600 Unix socket with peer-credential
  check and forwards bounded newline-JSON requests as
  `IPC_REQUEST {ipc_id, target_token, payload}`; the local client answers
  `IPC_RESPONSE {ipc_id, ok, error}`. If the origin token's client is not
  attached, route to the most recently attached local client; if none, reply
  `no voidterm window attached`.

### 2.4 Remote CLI shim

On daemon startup, the daemon writes a launcher atomically into
`~/.cache/voidterm/bin/voidterm` (0700 script or symlink) that executes the
uploaded agent binary's hidden IPC entry point (`<agent> ipc "$@"`). PTYs
spawned by the daemon prepend that bin dir to `PATH` and set
`VOIDTERM_IPC`/`VOIDTERM_TARGET`. No shell rc files or system paths are
modified. The shim:

- reads `VOIDTERM_IPC` if set, otherwise tries the daemon's default per-user
  socket path;
- sends `{"method":"open","args":[...],"cwd":"<remote cwd>"}` as one JSON line;
- prints errors and returns non-zero if no daemon/window answers;
- resolves relative paths against its own process cwd (the shell's remote cwd)
  and forwards absolute remote paths; the daemon validates size and forwards to
  the local app. A missing IPC socket reports `voidterm: no running voidterm
  session on this host`.

## 3. `voidterm [path]` CLI and local IPC

### 3.1 Local shell hook

Every local PTY (including quickshells where it makes sense) gets
`VOIDTERM_IPC=<local control socket path>` and
`VOIDTERM_TARGET=<terminal session id>` (`term-<ulid>`), in addition to the
existing environment. `crates/app/src/main.rs` parses CLI arguments before
choosing a launch:

- If `VOIDTERM_IPC` is set (inside a voidterm shell), or if no env hook but the
  local control socket answers, send a control request instead of creating a
  window.
- New control method `open.paths`:
  ```json
  {
    "paths": [{"path": "/abs/local/path.rs", "line": 12, "column": 3}],
    "target": "term-...",       // optional origin token
    "reuse": "auto",            // auto | reuse | new
    "create": true              // CLI may create a missing file
  }
  ```
  The app registers windows in focus order (update on window activation;
  existing `WORKSPACES` list extended). `target` resolves to the window and
  space owning that terminal; otherwise the most recently focused/opened
  window is used. Paths are opened in the target space: if already open, focus
  and reveal line/column; otherwise open a code/Markdown/media tab. Directory
  arguments are not sent through `open.paths`; they use the existing launch
  path (see table). `open.paths` rejects paths that resolve inside a remote
  mirror root? No: a local path inside a remote mirror is mapped back to its
  remote project file and opened through the remote pipeline (so mirror paths
  never become editable as local files behind the sync layer).
- Missing files: CLI opens create an empty file (creating parent directories is
  refused with a clear error); non-CLI UI opens keep failing on missing files.
- `-` reads stdin to a private temp file under the app data/cache dir
  (`ipc-stdin/<ulid>`, 0600), then opens that path. Old stdin temp files are
  pruned at startup/tab close. Remote shim writes its stdin temp on the remote
  cache dir and opens it as a remote path; daemon cleans old remote stdin
  files.
- `-g/--goto` parses `file:line[:col]` (literal paths containing `:` can be
  passed as separate args without `-g` or with `--`). `-r/--reuse-window` and
  `-n/--new-window` select the target window. `-w/--wait` is not part of this
  spec.

### 3.2 CLI behaviour table

| Invocation / context | App running | Result |
| --- | --- | --- |
| `voidterm FILE...` inside a voidterm shell (local or remote) | yes | Open tabs in the window/space owning that shell; `-n` forces a new window; `-r` is the default. |
| `voidterm FILE...` from an external terminal | yes | Default reuse most recently focused window; `-r` same; `-n` opens a new window. |
| `voidterm FILE...` | no | Launch app; choose the current directory as project if it is a project, else the file's parent as a terminal-mode path space; open the file tabs. Add a serializable `Launch::Files { cwd, paths }` shape. |
| `voidterm DIR` | yes | Existing launch semantics: forward a `Launch` (project/path space) as today; `-r` reuses the focused window, `-n` new window. |
| `voidterm DIR` | no | Existing launch behaviour. |
| `voidterm` (no path) | either | Existing behaviour (project picker / current directory terminal). |
| `voidterm FILE` in a remote shell | yes | Shim -> daemon IPC -> owning local window/space -> remote open pipeline. `-g` passes line/column; relative paths resolve on the remote host. |

The CLI remains usable with no display when it takes an IPC path; the GUI
launch path is only reached when the request needs a new window/process.

### 3.3 Remote IPC flow

1. Remote shell runs `voidterm file` -> shim -> daemon Unix socket.
2. Daemon validates the JSON line (bounded, e.g. ≤ 64 KiB, max paths, UTF-8),
   resolves `target_token = VOIDTERM_TARGET` from the caller's environment (or
   request), and forwards `IPC_REQUEST` over the attached proxy connection that
   owns that PTY session. If multiple clients, ownership map decides.
3. Local app maps `target_token` (a local `term-<ulid>`) to its window, space
   and (if present) remote project. It replies `IPC_RESPONSE` accepted/error.
4. The local app opens the remote paths asynchronously (mirror fetch, tab
   open). If no matching window/space exists, it falls back to the most recent
   window; if no window is attached, the daemon replies with an error so the
   CLI exits non-zero.
5. Paths are tagged as remote paths at the protocol boundary; a remote IPC
   request can never name a local path, and a local control request cannot
   silently target the wrong host.

## 4. Remote projects

### 4.1 Model

`Project` gains an origin and a file service:

```rust
enum ProjectOrigin {
    Local,
    Remote {
        remote: RemoteId,
        remote_root: RemotePath, // canonical absolute path on the host
        mirror_root: PathBuf,    // local cache root (Project.root)
    },
}
```

- For a remote project, `Project.root` remains the local mirror root so
  existing note/space scanning and editor code that reads `root` continues to
  work. The project's `data_dir` is the local-only remote-project data dir
  described in 1.2. `Project` never writes to or reads project metadata from
  the remote host.
- Canonicalization: on open, ask the daemon for the canonical remote root
  (`STAT`/realpath) and require a directory. Map the mirror root to
  `data_dir()/remote/<remote-key>/fs/<encoded absolute remote path>` so the
  same file has one mirror path whether opened from the project tree, a
  terminal path, search or the CLI. Encode every path component (reject `..`,
  `.`, NUL, control and non-UTF-8 components) so two distinct remote paths can
  never collide locally; refuse anything that would escape the mirror root.
- Mirror root and local data dirs are private (0700), created before use.
- `Launch` gains `RemoteProject { remote: RemoteId, root: String }` (and a
  layout variant) so a forwarded launch or the folder picker opens a window in
  remote project mode. Bare Connect is a remote space in the current window and
  needs no launch variant.

### 4.2 FileService and sync semantics

Replace the global `remote_fs` sink map and ad-hoc download helper with a
`FileService` owned by the window/workspace (or app) and passed to editors:

- Each open file has a `FileLocation`:
  `Local(PathBuf)` or
  `Remote { remote: RemoteId, remote_path: RemotePath, mirror: PathBuf, base_etag: Option<Etag> }`.
  `CodeView`, `MarkdownView` and `MediaView` keep their local-path buffer
  mechanics but save/conflict operations call the `FileService`, not
  `std::fs` directly. For local files the service is a thin wrapper; for remote
  files it performs the daemon round trip. The page's title/tooltip shows the
  remote path; internal keys stay mirror paths.
- **Open**: `FileService::open(remote, path, ...)` asks the daemon for current
  stat/etag; if a tab already exists in the target space, focus/reveal it
  instead of refetching. Otherwise fetch bytes in chunks into the mirror
  (creating parents), record `base_etag`, then open the local mirror path in
  the existing code/Markdown/media view. Large files: use the daemon's size
  with `LARGE_FILE_BYTES` prompt before downloading; refuse beyond a hard cap
  for text (configurable) and stream media as today.
- **Save**: write bytes to the daemon with `base_etag` (conditional commit,
  atomic temp+rename on the host, preserve permissions). On success, atomically
  replace the local mirror and record the new etag; return success to the
  editor. On `CONFLICT` (remote file changed since open), do not overwrite;
  keep the buffer dirty and surface the existing conflict/reload UI with a
  remote-specific message. If the connection is down, fail the save with a
  clear disconnected error; never mark the buffer clean or update the mirror as
  if saved. This removes the current `write_through_temporary` read-back and 5 s
  RPC from the save path.
- **Remote change events**: daemon `FS_CHANGED` events invalidate mirror
  entries and trigger: tree refresh (debounced), note rescan, git info refresh,
  and open-file checks. A clean open view whose remote etag changed reloads;
  a dirty view is flagged with the conflict/reload affordance and never
  overwritten. Self-induced events are deduplicated by etag.
- **Create/rename/delete**: all working-tree mutations from the tree, prompts,
  note rename/delete/create, clipboard and drag/drop go through the daemon
  (`WRITE_BEGIN create_only`, `MKDIR`, `RENAME`, `COPY`, `REMOVE`) and then
  update the mirror: relocate mirror subtrees, rekey `FileLocation`s/open tabs
  (including directory prefixes), mark affected open views deleted, remove
  sinks/records. Copy/move between different hosts or local↔remote is refused
  with a clear error in v1; same-host operations follow the new-name and
  no-overwrite rules already implemented for the tree.
- **Offline/cached**: the mirror is a cache of the remote truth, not a second
  editable copy. While disconnected, cached files can be viewed (read-only
  saves fail), tree/notes show last known state with a disconnected badge;
  reconnect re-subscribes watches, revalidates etags, refreshes tree/search/git
  and re-enables saves. Mirror pruning (size/age cap) must never evict an open
  tab's file.

### 4.3 Notes and spaces

- A remote project's root-level Markdown notes and subnote directories are
  working-tree files. On open, sync the root listing plus root `.md` files and
  subnote directory Markdown files (bounded, off the UI thread), then construct
  the `Project` over the mirror root with local data dir. Existing space
  scanning, headings, naming, subnotes and wikilinks work unchanged.
- Note create/rename/delete/save use the same remote mutations and mirror
  updates. Remote fs events on notes trigger mirror updates and the existing
  project rescan; the local metadata (`spaces.toml` ids/ui) and vars/layouts/
  session stay local as decided.
- Note spaces in a remote project are normal `SpaceKind::Topical` spaces with
  a remote project origin; their terminals start in the remote project root,
  not a local path. Ad-hoc remote terminal spaces remain `RemoteLink` spaces.

### 4.4 File tree

Both a remote project tree (pinned at the remote project root) and an ad-hoc
remote terminal space's tree (following its shell cwd, as today) use the
shared daemon `TREE_SCAN`:

- Same row semantics as local: lazy traversal over the expanded set, hidden
  toggle, gitignored toggle, filter query with bounded visited/rows, binary
  marks, git working-tree change annotations rolled up to directories, depth
  cap.
- Selection, cursor, clipboard (cut/copy/paste), drag/drop within the host,
  new file/folder prompt, rename prompt, delete confirmation, reveal active
  file, and active-file highlighting all work through the remote mutation API.
- Expanded directory state for a remote project is persisted in the local
  project UI state (mirror paths); ad-hoc remote spaces do not persist it.
- Root label shows `host: /remote/path`; selecting a remote project's space
  always roots the tree at the project root, never the terminal cwd.
- Refresh on fs watch events; while disconnected show the last loaded rows
  with a stale indication.

### 4.5 Editor, media, search and git

- Code/Markdown editor and image/audio/video media views open mirror paths
  through `FileService`; save/conflict/large-file handling is as in 4.2.
  Media `expected_stamp` conflict checks become remote etag checks; the image
  save goes through the same conditional write.
- Workspace search calls the daemon `SEARCH` over the remote project root (or
  ad-hoc remote space cwd): `rg` when installed, shared ignore-aware fallback
  otherwise, 120 ms debounce, cancellation of stale queries, 200-hit limit.
  Results carry remote paths mapped to mirror paths for opening; display shows
  remote paths.
- Git: branch labels and working-tree status for remote roots come from
  `GIT_INFO` / `GIT_STATUS` on the daemon (never from the local mirror's
  `.git`). Tree annotations and pane-header branch labels use that cache;
  invalidation on watch events and focus, with a small TTL so a command-line
  checkout outside the app is noticed without polling every frame.
- File prompt (`Ctrl+Shift+F`) in a remote project lists remote directories via
  the daemon and opens selected files through `FileService`; it never walks a
  partial mirror as if it were the project.

### 4.6 Terminals, layouts, sessions

- All terminals in a remote project space run as daemon PTYs, with `OPEN`
  carrying the remote cwd (space root/project root or saved cwd) and env.
  Shell integration, OSC 7 cwd tracking, titles, branch labels and broadcast
  behave as locally; cwd values are remote paths and never become local
  path-space roots.
- Session snapshot includes remote project spaces/tabs, remote terminal cwds
  and open file locations (mirror paths + remote mapping). Restore: open the
  window with cached UI, establish connection (auth overlay if needed), then
  recreate terminals in saved remote cwds and open file tabs through
  `FileService`. Layouts and `[startup]` commands for remote projects live in
  the local data dir; layout commands run in remote terminals, and layout
  approval is stored locally.
- Ad-hoc remote terminal spaces stay runtime-only, as today, unless attached
  to a remote project. Closing a window closes the remote sessions it created;
  clean app quit shuts down daemons as in 2.1.

### 4.7 Variables and plugins

- Variables (`vars.toml`) are local project data for a remote project; the
  Variables page and plugin variable APIs work unchanged. Values are
  per-machine, not shared with a voidterm installed on the remote host.
- Plugin host runs locally as today. For a remote project:
  - Project-local plugin packages live in the local remote-project data dir, not
    in the mirror tree (so plugin installs never write to the remote working
    tree).
  - Plugin project context keeps two roots: the **working root** (`${project}`
    scope) is the local mirror root; the **data dir** is the local project data
    dir. Plugin declarations/events still see the project name/root metadata.
  - Workspace services used by plugins (notes, terminals, UI, variables) are
    remote-aware. Direct plugin file access to `${project}` touches the mirror;
    the mirror watcher uploads those local edits through `FileService` with
    base-etag conflict handling. Best-effort: plugins should use workspace APIs
    for writes.
  - Plugin-spawned processes and HTTP servers run on the local machine;
    `${project}` roots serve the mirror. Running the plugin host on the remote
    host (true remote process execution) is out of scope for this spec and is
    called out as a limitation; the terminal/notes/variables/UI plugin services
    still behave as expected for remote projects.

## 5. Security and failure handling

- All sockets are Unix domain sockets in owner-only directories, mode 0600,
  with peer-credential checks on both the local control socket and the remote
  IPC/agent sockets. The daemon never listens on TCP. No root privileges;
  everything runs as the SSH user.
- Remote commands are passed as argv to `ssh` (`ssh` turns the remote command
  into one shell string, as today); stored host/user/identity/proxy fields are
  validated against leading `-`, whitespace and control characters; extra
  `ssh_args` are validated to not override the control socket/master flags. No
  local shell interpolates a path.
- Protocol frames are length-checked before allocation; chunked transfers have
  bounded buffers and cancellation; JSON IPC lines are bounded; remote paths
  are validated UTF-8, no NUL/control, and mirror mapping is injective and
  confined. Remote path inputs are typed separately from local paths so a
  remote request cannot open an arbitrary local file, and vice versa.
- Failure states to implement and test: missing ssh binary; ControlMaster auth
  failure/cancel; daemon binary upload failure/wrong architecture; protocol
  major mismatch; stale daemon socket; daemon crash mid-read/write/search
  (pending requests error, UI retries reads and surfaces mutation failures);
  connection drop with in-flight save (no silent overwrite; retry/conflict
  on reconnect); watch overflow (rescan); remote file deleted/changed while
  open; disk full/permission denied; read-only remote directory; path with
  spaces/Unicode; symlink loops/escape; huge directory/file; two windows saving
  the same remote file (etag conflict).
- Cleanup obligations: remove old static `remote_fs` sinks, old single
  window-global remote tree hacks and `term::agent`/`ui::ssh_agent` duplicates
  once migrated; unregister watchers/sinks on tab close and delete; clean stdin
  temp files and daemon logs; do not leave control masters on window close.

## 6. Testing

- `crates/remote`: protocol encode/decode and size guards; chunked transfer
  round-trip; conditional write conflict/success; recursive copy/rename/remove
  no-overwrite; watch events and overflow; search/fallback and git parsing;
  daemon spawn/proxy/reconnect/session replay; multi-client routing and IPC
  ownership; idle/shutdown policy.
- `crates/ui`: remotes store parse/merge/validation; git heuristic fixtures;
  SSH argv construction (including stored fields); mirror path encoding and
  confinement; remote project open (fake ssh + real daemon over socket pair /
  local temp host); note scan/save/rename/delete; tree operations; editor open,
  save, conflict, remote-change reload; search/git labels; session snapshot and
  restore; disconnect/reconnect and offline save rejection; CLI `open.paths`
  target routing across windows/spaces and args (`-g`, `-n`, `-r`, `-`, missing
  file); remote shim -> IPC -> owning window flow with a fake local client.
- UI headless tests: Remotes menu hides heuristic git entries, show-hidden
  toggle, add/edit stored remote form, Connect opening a remote space in the
  current window with an unfolded explorer and no header Open Folder button,
  remote project creation from the New project modal (including creating a
  missing remote folder), remote project open/sync, auth overlay failure/retry.
- Edge cases explicitly tested: paths with spaces/Unicode, symlinks, large
  files, non-UTF8 skipped paths, path traversal attempts, two windows writing
  one file, reconnect during a save, protocol mismatch, stale remote daemon.

## 7. Implementation order

1. **Remote crate + daemon/proxy**: extract `term::agent` + `ssh_agent` into
   `crates/remote`; add framed v2 protocol, worker pool, chunked FS, watch,
   search, git, persistent daemon socket and auto-start proxy, reconnect and
   capabilities. Ship/select static agent binaries per supported target. Keep
   the current terminal path working through the new client (fallback to direct
   SSH when no agent is available). Tests for the crate.
2. **Remotes catalog and UI**: `remotes.toml`, stored SSH remotes, config
   parsing incl. HostName/User, git heuristic and hidden state, settings page,
   remotes menu/direct Connect, remote spaces in project and terminal mode,
   auth overlay, `RemoteId` plumbing.
3. **Remote projects and FileService**: local project data mapping, mirror path
   scheme, `Launch::RemoteProject`, remote project open/sync, `FileService`
   replacing `remote_fs`, notes/spaces, remote project tree, code/Markdown/
   media open/save/conflict, watchers, search/git, ad-hoc remote spaces on the
   shared tree/file services. Remove old remote tree/sink code.
4. **CLI/IPC**: local `VOIDTERM_IPC`/`VOIDTERM_TARGET` env, `open.paths`
   control method with window/space routing, CLI flags and launch-file shape,
   remote shim + daemon IPC bridge, stdin/temp cleanup.
5. **Parity completion**: remote sessions/layouts restore, variables/plugins,
   offline/reconnecting UX, cache pruning, docs (README and command line),
   full edge-case tests; delete obsolete paths.

## 8. Assumptions to confirm

These follow from the chosen answers but are not worth blocking on unless
wrong:

- CLI file opens create a missing file (no automatic parent directories);
  directories keep the launch table above; `--wait` is omitted for now.
- Cross-host and local↔remote tree copy/move is out of scope in v1.
- Remote paths are UTF-8; non-UTF-8 entries are skipped in trees/prompts rather
  than mirrored with an escape scheme.
- Plugin host executes locally (processes/HTTP local; `${project}` is the
  mirror); true remote plugin execution is a later extension.
- Supported remote agent targets are static Linux x86_64/aarch64; other hosts
  keep direct SSH terminal support but cannot open remote projects until an
  agent target exists.
- Default daemon reconnect grace 120 s and idle exit 60 s (constants).
