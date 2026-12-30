# voidterm

A GPU terminal emulator with some neat tricks. Built with the [GPUI Kit](https://gpui-kit.com) and [libghostty-vt](https://lib.ghostty.org/vt). Local shells and SSH in tabs and split panes, with Markdown notes, a file tree, an editor and media viewers alongside.

## Status

Beta (`0.10.0`). Linux is the supported host. Windows is an experimental target and doesn't build yet. Release packages are built and published from version tags; see [Releases](#releases). Plugins are a work in progress.

## Motivation

VS Code is nice, but it's an editor first and the terminal feels off in it. Voidterm is a terminal emulator first, with notes and a basic editor.

## Features

- **Terminal.** libghostty-vt under the hood: VT parsing, scrollback, reflow, Kitty graphics, selection and input encoding. Local shells and SSH run in tabs and split panes, and `Ctrl`+click opens links, printed URLs and `path:line` references.
- **Notes.** WYSIWYG Markdown in the same window, with source mode in the same tab. Copy terminal output into a note and it stays a coloured code block; `Ctrl+Shift+E` inserts the selection, or the last command and its output when nothing is selected. Quickshells run a live shell inside a note and settle into a code block when they exit or are dismissed.
- **Workspace.** Projects and spaces in the sidebar, a git-aware file tree, ripgrep-backed workspace search, tabs and splits, and multiple windows sharing the same tabs and live shells. Right-click a tab to opt into a desktop notification when its commands finish. Layouts and session restore bring the window back how you left it.
- **SSH remotes.** Hosts from `~/.ssh/config` become spaces. The remote file tree and editor save changes back over one reused OpenSSH connection.
- **Files and media.** Code editor with syntax highlighting, folding and find/replace; an image editor; audio and video playback with frame capture and clip export. External changes on disk are never overwritten silently.

## Install

Fedora

```shell
# import the signing key
sudo rpm --import https://voidtab.com/voidtab.asc
# install the package
sudo rpm -i voidtab.rpm
```

Debian

```sh
curl -fsSL https://voidtab.com/voidtab.asc | sudo gpg --dearmor -o /etc/apt/keyrings/voidtab.gpg
sudo dpkg -i voidtab.deb
```

Manual Verification

```sh
curl https://voidtab.com/voidtab.asc  | gpg --import
gpg --verify SHA256SUMS.asc SHA256SUMS
sha256sum -c SHA256SUMS
```

## Command line

```sh
voidterm [PATH]                    # open a project, a path space, or terminal mode
voidterm --layout NAME             # open with a saved layout
voidterm sessions [--json]         # list running terminal sessions
voidterm run [--session ID] CMD... # run a command line in a session
voidterm last [--session ID] [--json]
voidterm note [--space NAME] [--json] TEXT...
voidterm export --project DIR --out FILE
voidterm plugin list|validate|install|remove
voidterm vt render FILE [--cols N] [--rows N] [--format text|vt|html]
```

## Build

Linux with Vulkan (X11 or Wayland), Rust 1.100.1 (pinned in `rust-toolchain.toml`), and development headers for fontconfig, FreeType, XCB, xkbcommon and xkbcommon-x11:

- Fedora: `fontconfig-devel freetype-devel libxcb-devel libxkbcommon-devel libxkbcommon-x11-devel`
- Debian/Ubuntu: `libfontconfig1-dev libfreetype-dev libxcb1-dev libxkbcommon-dev libxkbcommon-x11-dev` (`libfreetype6-dev` on Ubuntu 22.04)

Zig 0.17.x builds the pinned libghostty-vt. `cargo xtask fetch-ghostty` downloads and verifies the source tarballs and fetches a pinned Zig when there isn't a suitable one on `PATH`.

```sh
cargo xtask fetch-ghostty
cargo build --release
./target/release/voidterm
```

No system Ghostty or GPUI installation is required; their dependencies are built from pinned crates and source. Optional tools, used when present: `openssh-clients` for SSH remotes, `ffmpeg`/`ffprobe`/`ffplay` for media and clip export, `xdg-utils` for opening links, and `libnotify` for desktop notifications.

### Packaging

```sh
cargo xtask package-rpm            # Fedora 44 RPM (needs rpmbuild)
cargo xtask package-deb            # Debian/Ubuntu DEB (needs dpkg-deb)
APPIMAGETOOL=/path/to/appimagetool cargo xtask package-appimage
scripts/release-install.sh         # bump the patch version, build, and install the RPM
```

The packaging commands take `--binary PATH` to use an existing release binary instead of calling `cargo build --release`. `package-appimage` looks for `appimagetool` on `PATH` or in `APPIMAGETOOL`.

`scripts/release-install.sh` is a local test helper: it bumps the patch version (`0.10.0` → `0.10.1`), builds, and installs the RPM. It takes `BUMP=patch|none` and `SKIP_INSTALL=1`.

## Development

```sh
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo deny check
cargo run -p ui --example primitives                   # interactive UI showcase
cargo run -p xtask --features bindgen -- gen-bindings  # regenerate FFI bindings (needs libclang)
```

Handy when something is slow or misbehaving:

| Variable | Effect |
| --- | --- |
| `VOIDTERM_STARTUP_PROBE=1` | print startup phase timings and exit once the window is up |
| `VOIDTERM_STATS=1` | report terminal pump, rebuild, and paint timings every two seconds |
| `VOIDTERM_NOTIFY=0` | disable desktop notifications |
| `VOIDTERM_CACHE_DIR` | cache root, default `<workspace>/.cache` |

For deeper digging, a release build with frame profiling (`--features profiling`, or `--profile profiling` for flamegraphs) turns on GPUI's frame profiler.

## Repository map

| Path | Contents |
| --- | --- |
| `crates/app` | the `voidterm` binary and CLI commands |
| `crates/ui` | GPUI window, workspace, terminal, note and media panes, settings, plugin UI |
| `crates/term` | PTY sessions, streams, capture, and the SSH agent |
| `crates/vt`, `crates/vtsys` | safe libghostty-vt facade and its generated FFI bindings |
| `crates/plugin`, `crates/plugin-host`, `crates/plugin-runtime` | plugin protocol and manifest, host supervision, runtime adapters |
| `crates/net`, `crates/auto`, `crates/fsutil` | transports and HTTP, automation events, atomic file helpers |
| `crates/gpui-base`, `crates/markdown-editor` | in-tree forks; see each crate's `FORK.md` |
| `xtask`, `packaging`, `scripts` | libghostty-vt fetch/build, bindings, RPM packaging, release helpers |

## Default shortcuts

| Keys | Action |
| --- | --- |
| `Ctrl+Shift+T` | new tab in the active space |
| `Ctrl+Shift+N` | new quickshell |
| `Ctrl+Shift+W` | close the active tab |
| `Ctrl+Shift+D` | show or hide the space's document tab |
| `Ctrl+Shift+\` / `Ctrl+Shift+-` | split the focused pane right or down |
| `Ctrl+Shift+X` | close the focused pane |
| `Ctrl+Shift+F` | open a file in the active space |
| `Ctrl+Shift+L` | focus the file tree |
| `Ctrl+Shift+R` | search the text of every file in the workspace |
| `Ctrl+Shift+E` | insert the terminal selection into the note, or the last command and its output if nothing is selected |
| `Ctrl+Shift+S` | search the terminal scrollback |
| `Ctrl+F` / `Ctrl+H` | find / find and replace in the focused pane |
| `Ctrl+S` | save the focused code file |
| `Ctrl+/` | toggle comments in the code editor |
| `Ctrl+=` / `Ctrl+-` / `Ctrl+0` | zoom the terminal text in, out, or reset |
| `Ctrl+Shift+1` ... `Ctrl+Shift+0` | activate the tab in that position |
| `Ctrl+Tab` / `Ctrl+Shift+Tab` | activate the next or previous tab |
| `Ctrl+Shift+F6` | focus the tab strip |
| `Ctrl+Shift+Arrow` | focus the pane in that direction |
| `F2` / `Shift+F2` | rename the active tab / space |
| `Ctrl+Shift+B` | fold or unfold the sidebar |
| `Ctrl+Shift+A` | jump to the next finished or failed command |
| `Ctrl+Shift+Space` | open the workspace switcher |
| `Ctrl+Shift+P` | open the command palette |
| `Ctrl+Shift+Q` | quit |

The command palette (`Ctrl+Shift+P`) lists every core command and the commands contributed by plugins. Right-click menus on tabs, spaces, panes and editor selections expose the same actions.

## License

GNU General Public License v3.0 or later (`GPL-3.0-or-later`). See [LICENSE](LICENSE).

