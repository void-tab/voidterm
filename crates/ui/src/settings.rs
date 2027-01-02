//! User settings: where projects are created.
//!
//! The file is `$XDG_CONFIG_HOME/voidterm/config.yaml`; the default project root is
//! `$XDG_DATA_HOME/voidterm/<working-directory-name>`, so a shell's working directory is never
//! turned into a project by accident.

use std::{
    collections::BTreeMap,
    env, fs, io,
    path::{Path, PathBuf},
    sync::{LazyLock, Mutex, MutexGuard},
    time::Duration,
};

use crossbeam_channel::Sender;

use plugin::install;
use serde::{Deserialize, Serialize};

use crate::project::{Project, ProjectError};
use crate::project_store::ProjectStore;
use crate::theme::ThemeSettings;

/// The settings file's name inside the app's config directory.
pub const CONFIG_FILE: &str = "config.yaml";
/// How many projects the picker remembers.
const RECENT_LIMIT: usize = 10;

/// The scrollback history a terminal keeps when the config does not say.
pub const DEFAULT_SCROLLBACK_LINES: u32 = 10_000;
/// Bounds on the configured scrollback, so a typo cannot exhaust memory or remove history.
pub const MIN_SCROLLBACK_LINES: u32 = 100;
pub const MAX_SCROLLBACK_LINES: u32 = 1_000_000;

/// The cursor shape a terminal draws when a program does not choose one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TerminalCursorStyle {
    #[default]
    Bar,
    Block,
    Underline,
    BlockHollow,
}

impl TerminalCursorStyle {
    pub(crate) fn to_vt(self) -> vt::CursorStyle {
        match self {
            Self::Bar => vt::CursorStyle::Bar,
            Self::Block => vt::CursorStyle::Block,
            Self::Underline => vt::CursorStyle::Underline,
            Self::BlockHollow => vt::CursorStyle::BlockHollow,
        }
    }
}

/// Where the primary window last sat, in logical pixels.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct WindowGeometry {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl WindowGeometry {
    /// Whether the geometry is usable: finite and large enough to hold the UI.
    pub fn is_valid(self) -> bool {
        self.x.is_finite()
            && self.y.is_finite()
            && self.width.is_finite()
            && self.height.is_finite()
            && self.width >= 480.0
            && self.height >= 320.0
    }
}

/// What the user chose in global settings.
#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    /// The folder under which new projects are created. An Obsidian vault folder, for example.
    pub projects_dir: PathBuf,
    /// Projects opened most recently, newest first.
    pub recent_projects: Vec<PathBuf>,
    /// Palette, chrome opacity, and compositor blur.
    pub theme: ThemeSettings,
    /// The terminal's font size in pixels.
    pub terminal_font_size: f32,
    /// The shell command local terminals run; `None` uses `$SHELL`.
    pub terminal_shell: Option<String>,
    /// How many lines of scrollback each terminal keeps.
    pub terminal_scrollback_lines: u32,
    /// The cursor shape programs inherit unless they override it.
    pub terminal_cursor_style: TerminalCursorStyle,
    /// Whether the cursor blinks by default.
    pub terminal_cursor_blink: bool,
    /// Copy a selection to the clipboard as soon as the drag ends.
    pub terminal_copy_on_select: bool,
    /// The primary window's last position and size, when it has been saved.
    pub window: Option<WindowGeometry>,
    /// Chord overrides for named shortcuts (`new-tab`, `open-palette`, ...).
    pub keybindings: BTreeMap<String, String>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            projects_dir: data_dir(),
            recent_projects: Vec::new(),
            theme: ThemeSettings::default(),
            terminal_font_size: crate::terminal_view::zoom::DEFAULT_FONT_SIZE,
            terminal_shell: None,
            terminal_scrollback_lines: DEFAULT_SCROLLBACK_LINES,
            terminal_cursor_style: TerminalCursorStyle::Bar,
            terminal_cursor_blink: true,
            terminal_copy_on_select: false,
            window: None,
            keybindings: BTreeMap::new(),
        }
    }
}

/// The terminal font size a config file that does not mention one opens at.
fn default_terminal_font_size() -> f32 {
    crate::terminal_view::zoom::DEFAULT_FONT_SIZE
}

/// Whether a font size is the default, so the config file does not carry it needlessly.
fn is_default_font_size(size: &f32) -> bool {
    *size == default_terminal_font_size()
}

fn default_scrollback_lines() -> u32 {
    DEFAULT_SCROLLBACK_LINES
}

fn is_default_scrollback_lines(lines: &u32) -> bool {
    *lines == DEFAULT_SCROLLBACK_LINES
}

fn default_cursor_blink() -> bool {
    true
}

fn is_default_cursor_style(style: &TerminalCursorStyle) -> bool {
    *style == TerminalCursorStyle::Bar
}

fn is_true(value: &bool) -> bool {
    *value
}

fn is_false(value: &bool) -> bool {
    !*value
}

#[derive(Deserialize, Serialize)]
struct ConfigFile {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    projects_dir: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    recent_projects: Vec<PathBuf>,
    #[serde(default, skip_serializing_if = "ThemeSettings::is_default")]
    theme: ThemeSettings,
    #[serde(
        default = "default_terminal_font_size",
        skip_serializing_if = "is_default_font_size"
    )]
    terminal_font_size: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    terminal_shell: Option<String>,
    #[serde(
        default = "default_scrollback_lines",
        skip_serializing_if = "is_default_scrollback_lines"
    )]
    terminal_scrollback_lines: u32,
    #[serde(default, skip_serializing_if = "is_default_cursor_style")]
    terminal_cursor_style: TerminalCursorStyle,
    #[serde(default = "default_cursor_blink", skip_serializing_if = "is_true")]
    terminal_cursor_blink: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    terminal_copy_on_select: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    window: Option<WindowGeometry>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    keybindings: BTreeMap<String, String>,
}

impl Default for ConfigFile {
    fn default() -> Self {
        Self {
            projects_dir: None,
            recent_projects: Vec::new(),
            theme: ThemeSettings::default(),
            terminal_font_size: default_terminal_font_size(),
            terminal_shell: None,
            terminal_scrollback_lines: DEFAULT_SCROLLBACK_LINES,
            terminal_cursor_style: TerminalCursorStyle::Bar,
            terminal_cursor_blink: true,
            terminal_copy_on_select: false,
            window: None,
            keybindings: BTreeMap::new(),
        }
    }
}

impl Settings {
    /// `$XDG_CONFIG_HOME/voidterm/config.yaml`.
    pub fn config_path() -> PathBuf {
        install::config_dir().join(CONFIG_FILE)
    }

    /// Read the config file, or the defaults when it is missing or unreadable.
    pub fn load() -> Self {
        // A test must not read the developer's config file, and it must not write in the
        // developer's projects folder either: the scratch folder keeps the suite the same
        // on every machine.
        #[cfg(test)]
        {
            Settings {
                projects_dir: test_projects_dir(),
                ..Self::default()
            }
        }
        #[cfg(not(test))]
        Self::load_from_disk()
    }

    /// Read the config file from disk, or fall back to the defaults.
    fn load_from_disk() -> Self {
        let path = Self::config_path();
        let Ok(text) = fs::read_to_string(&path) else {
            return Self::default();
        };
        Self::parse(&text).unwrap_or_else(|error| {
            tracing::error!(
                %error,
                path = %path.display(),
                "settings: could not parse the config file; using defaults"
            );
            record_config_error(format!("{error}"));
            Self::default()
        })
    }

    /// The config parse error the last load hit, taken by the window that reports it.
    pub fn take_config_error() -> Option<String> {
        CONFIG_ERROR
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .take()
    }

    fn parse(text: &str) -> Result<Self, serde_yaml::Error> {
        let file: ConfigFile = serde_yaml::from_str(text)?;
        Ok(Self {
            projects_dir: file
                .projects_dir
                .map(|path| expand_tilde(&path))
                .unwrap_or_else(data_dir),
            recent_projects: file
                .recent_projects
                .iter()
                .map(|path| expand_tilde(path))
                .collect(),
            theme: file.theme,
            terminal_font_size: file.terminal_font_size,
            terminal_shell: file.terminal_shell.filter(|shell| !shell.trim().is_empty()),
            terminal_scrollback_lines: file
                .terminal_scrollback_lines
                .clamp(MIN_SCROLLBACK_LINES, MAX_SCROLLBACK_LINES),
            terminal_cursor_style: file.terminal_cursor_style,
            terminal_cursor_blink: file.terminal_cursor_blink,
            terminal_copy_on_select: file.terminal_copy_on_select,
            window: file.window.filter(|geometry| geometry.is_valid()),
            keybindings: file.keybindings,
        })
    }

    /// Write the config file, creating its directory with owner-only permissions.
    ///
    /// The file is replaced in one step: the text lands in a temporary file next to
    /// the config and takes its place, so a crash or a full disk leaves the previous
    /// config whole instead of half a new one. The file that takes its place is
    /// readable by its owner alone, as the config has always been.
    pub fn save(&self) -> io::Result<()> {
        let _guard = config_lock();
        self.write()
    }

    /// Write the config file; the caller holds [`config_lock`].
    fn write(&self) -> io::Result<()> {
        let path = Self::config_path();
        let file = ConfigFile {
            projects_dir: Some(self.projects_dir.clone()),
            recent_projects: self.recent_projects.clone(),
            theme: self.theme.clone(),
            terminal_font_size: self.terminal_font_size,
            terminal_shell: self.terminal_shell.clone(),
            terminal_scrollback_lines: self.terminal_scrollback_lines,
            terminal_cursor_style: self.terminal_cursor_style,
            terminal_cursor_blink: self.terminal_cursor_blink,
            terminal_copy_on_select: self.terminal_copy_on_select,
            window: self.window,
            keybindings: self.keybindings.clone(),
        };
        // Keep keys this version does not know about: a config written by a newer
        // build, or hand-written extras, must survive a save from the settings dialog.
        let mut merged = fs::read_to_string(&path)
            .ok()
            .and_then(|text| serde_yaml::from_str::<serde_yaml::Value>(&text).ok())
            .and_then(|value| match value {
                serde_yaml::Value::Mapping(mapping) => Some(mapping),
                _ => None,
            })
            .unwrap_or_default();
        const KNOWN_KEYS: &[&str] = &[
            "projects_dir",
            "recent_projects",
            "theme",
            "terminal_font_size",
            "terminal_shell",
            "terminal_scrollback_lines",
            "terminal_cursor_style",
            "terminal_cursor_blink",
            "terminal_copy_on_select",
            "window",
            "keybindings",
        ];
        for key in KNOWN_KEYS {
            merged.remove(serde_yaml::Value::String((*key).to_owned()));
        }
        if let serde_yaml::Value::Mapping(known) =
            serde_yaml::to_value(&file).map_err(io::Error::other)?
        {
            for (key, value) in known {
                merged.insert(key, value);
            }
        }
        let text =
            serde_yaml::to_string(&serde_yaml::Value::Mapping(merged)).map_err(io::Error::other)?;
        install::write_atomic_private(&path, text.as_bytes())
    }

    /// Write `size` as the terminal's font size, keeping the rest of the current config.
    pub fn save_terminal_font_size(size: f32) -> io::Result<()> {
        let _guard = config_lock();
        let mut settings = Self::load_from_disk();
        settings.terminal_font_size = size;
        settings.write()
    }

    /// Remember `root` as the most recently opened project in memory.
    ///
    /// Returns whether the recent list changed; the caller chooses when to write it.
    pub fn remember_project(&mut self, root: &Path) -> bool {
        let root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
        // Already the most recently opened project: the list is unchanged.
        if self.recent_projects.first() == Some(&root) {
            return false;
        }
        self.recent_projects.retain(|path| path != &root);
        self.recent_projects.insert(0, root);
        self.recent_projects.truncate(RECENT_LIMIT);
        true
    }

    /// Remember `root` as the most recently opened project and write the config file.
    ///
    /// A failed save is logged, not fatal: the project still opens.
    pub fn record_project(&mut self, root: &Path) {
        if self.remember_project(root)
            && let Err(error) = self.save()
        {
            tracing::error!(%error, "settings: could not record the recent project");
        }
    }

    /// Remember `root` and write the config off the UI thread.
    ///
    /// `synchronous` keeps the deterministic test scheduler writing in place.
    pub fn record_project_async(&mut self, root: &Path, synchronous: bool) {
        if !self.remember_project(root) {
            return;
        }
        if synchronous {
            if let Err(error) = self.save() {
                tracing::error!(%error, "settings: could not record the recent project");
            }
            return;
        }
        persist_recent_projects(self.recent_projects.clone());
    }

    /// Drop `root` from the recent projects in memory.
    ///
    /// Returns whether the list changed; the caller chooses when to write it.
    pub fn forget_project(&mut self, root: &Path) -> bool {
        let root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
        let before = self.recent_projects.len();
        self.recent_projects.retain(|path| {
            let path = path.canonicalize().unwrap_or_else(|_| path.clone());
            path != root
        });
        self.recent_projects.len() != before
    }

    /// Write the recent projects list as it stands.
    ///
    /// `synchronous` keeps the deterministic test scheduler writing in place.
    pub fn write_recent_projects(&self, synchronous: bool) {
        if synchronous {
            if let Err(error) = self.save() {
                tracing::error!(%error, "settings: could not record the recent project");
            }
            return;
        }
        persist_recent_projects(self.recent_projects.clone());
    }

    /// Wait for queued config writes to finish, for the app's quit path.
    pub fn flush_writes() {
        let (done, wait) = crossbeam_channel::bounded(1);
        if settings_writer().send(SettingsWrite::Flush(done)).is_ok()
            && wait.recv_timeout(Duration::from_secs(2)).is_err()
        {
            tracing::warn!("settings: the settings writer did not finish before quit");
        }
    }

    /// The store: where the projects' data lives.
    pub fn store(&self) -> ProjectStore {
        ProjectStore::new(&self.projects_dir)
    }

    /// The data folder of the project in `working_dir`.
    ///
    /// The global projects folder by default; `voidterm/` inside the working directory when
    /// the user keeps the data beside the work.
    pub fn project_data_dir(&self, working_dir: &Path) -> PathBuf {
        self.store().data_dir(working_dir)
    }

    /// The data folder of the project in `working_dir`, claimed for it.
    ///
    /// A new project gets its folder here, and the store remembers the pair, so the next
    /// run finds the same folder.
    pub fn claim_project_data_dir(&self, working_dir: &Path) -> PathBuf {
        self.store().claim(working_dir)
    }

    /// Whether `dir` is a project: it has project data.
    pub fn is_project(&self, dir: &Path) -> bool {
        self.store().has_project(dir)
    }

    /// Open the project in `dir`, keeping its data in the projects folder.
    pub fn open_project(&self, dir: &Path) -> Result<Project, ProjectError> {
        let store = self.store();
        let data_dir = store.claim(dir);
        Project::open(dir, &data_dir)
    }

    /// Open the project in `dir`, reusing a live project's reading when its config and
    /// metadata have not changed.
    pub fn open_project_cached(&self, dir: &Path) -> Result<Project, ProjectError> {
        let store = self.store();
        let data_dir = store.claim(dir);
        Project::open_cached(dir, &data_dir)
    }
}

/// A config parse failure waiting for the next window to show it in its banner.
static CONFIG_ERROR: Mutex<Option<String>> = Mutex::new(None);

fn record_config_error(message: String) {
    *CONFIG_ERROR
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(message);
}

/// One write for the background config writer.
enum SettingsWrite {
    Recent(Vec<PathBuf>),
    Geometry(WindowGeometry),
    Flush(Sender<()>),
}

/// Serializes config writes between the UI thread, the background recent-project writer
/// and the font-size writer, so each read-modify-write sees the others' changes.
fn config_lock() -> MutexGuard<'static, ()> {
    static LOCK: Mutex<()> = Mutex::new(());
    LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// The background writer for recent-project updates.
static SETTINGS_WRITER: LazyLock<Sender<SettingsWrite>> = LazyLock::new(|| {
    let (sender, receiver) = crossbeam_channel::unbounded::<SettingsWrite>();
    if let Err(error) = std::thread::Builder::new()
        .name("settings-writer".into())
        .spawn(move || {
            for write in receiver {
                match write {
                    SettingsWrite::Recent(recent) => {
                        let _guard = config_lock();
                        let mut settings = Settings::load_from_disk();
                        if settings.recent_projects == recent {
                            continue;
                        }
                        settings.recent_projects = recent;
                        if let Err(error) = settings.write() {
                            tracing::error!(%error, "settings: could not record the recent project");
                        }
                    }
                    SettingsWrite::Geometry(geometry) => {
                        let _guard = config_lock();
                        let mut settings = Settings::load_from_disk();
                        if settings.window == Some(geometry) {
                            continue;
                        }
                        settings.window = Some(geometry);
                        if let Err(error) = settings.write() {
                            tracing::error!(%error, "settings: could not record the window geometry");
                        }
                    }
                    SettingsWrite::Flush(done) => {
                        let _ = done.send(());
                    }
                }
            }
        })
    {
        tracing::error!(%error, "settings: could not start the settings writer");
    }
    sender
});

fn settings_writer() -> &'static Sender<SettingsWrite> {
    &SETTINGS_WRITER
}

/// Queue the window's geometry to be written off the UI thread.
pub fn record_window_geometry(geometry: WindowGeometry) {
    if !geometry.is_valid() {
        return;
    }
    if settings_writer()
        .send(SettingsWrite::Geometry(geometry))
        .is_err()
    {
        tracing::error!("settings: the settings writer is gone");
    }
}

fn persist_recent_projects(recent: Vec<PathBuf>) {
    if settings_writer()
        .send(SettingsWrite::Recent(recent))
        .is_err()
    {
        tracing::error!("settings: the settings writer is gone");
    }
}

/// Where the window starts.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Launch {
    /// The path carries project metadata: note and path spaces are both available.
    Project(PathBuf),
    /// A plain directory: terminal mode, with path spaces only.
    Terminal(PathBuf),
    /// A project opened with a named workspace layout.
    ProjectLayout { path: PathBuf, layout: String },
    /// Terminal mode opened with a named workspace layout.
    TerminalLayout { path: PathBuf, layout: String },
    /// A remote directory opened as a remote project.
    RemoteProject {
        remote: crate::ssh::RemoteId,
        root: String,
    },
    /// A remote project opened with a named workspace layout.
    RemoteProjectLayout {
        remote: crate::ssh::RemoteId,
        root: String,
        layout: String,
    },
}

impl Launch {
    /// Attach a `--layout` to this launch.
    pub fn with_layout(self, layout: Option<String>) -> Self {
        let Some(layout) = layout.filter(|layout| !layout.trim().is_empty()) else {
            return self;
        };
        match self {
            Self::Project(path) => Self::ProjectLayout { path, layout },
            Self::Terminal(path) => Self::TerminalLayout { path, layout },
            Self::RemoteProject { remote, root } => Self::RemoteProjectLayout {
                remote,
                root,
                layout,
            },
            other @ (Self::ProjectLayout { .. }
            | Self::TerminalLayout { .. }
            | Self::RemoteProjectLayout { .. }) => other,
        }
    }

    /// The directory the window opens in.
    pub fn root(&self) -> &Path {
        match self {
            Self::Project(root) | Self::Terminal(root) => root,
            Self::ProjectLayout { path, .. } | Self::TerminalLayout { path, .. } => path,
            Self::RemoteProject { root, .. } | Self::RemoteProjectLayout { root, .. } => {
                Path::new(root)
            }
        }
    }

    /// The named layout the launch asks for.
    pub fn layout(&self) -> Option<&str> {
        match self {
            Self::ProjectLayout { layout, .. }
            | Self::TerminalLayout { layout, .. }
            | Self::RemoteProjectLayout { layout, .. } => Some(layout.as_str()),
            Self::Project(_) | Self::Terminal(_) | Self::RemoteProject { .. } => None,
        }
    }
}

/// Decide the mode from the launch path.
///
/// No path opens the current directory in terminal mode. An explicit path is a project when
/// [`Settings::is_project`] says so; any other existing directory is a path space. A missing
/// path is an error, never a directory to create.
pub fn launch(explicit: Option<&Path>) -> io::Result<Launch> {
    launch_with(explicit, &Settings::load())
}

/// Decide the mode from the launch path and the settings.
pub fn launch_with(explicit: Option<&Path>, settings: &Settings) -> io::Result<Launch> {
    let path = match explicit {
        Some(path) => path.to_path_buf(),
        None => env::current_dir()?,
    };
    let path = path
        .canonicalize()
        .map_err(|error| io::Error::new(error.kind(), format!("{}: {error}", path.display())))?;
    if !path.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::NotADirectory,
            format!("{} is not a directory", path.display()),
        ));
    }
    Ok(if settings.is_project(&path) {
        Launch::Project(path)
    } else {
        Launch::Terminal(path)
    })
}

/// Write the project config into `data_dir`, creating it when missing, so [`Project`] can
/// open the folder. Only an explicit New project call does this.
///
/// [`Project`]: crate::Project
pub fn init_project(data_dir: &Path) -> io::Result<()> {
    fs::create_dir_all(data_dir)?;
    let config = data_dir.join("voidterm.toml");
    if !config.exists() {
        fs::write(config, "[project]\n")?;
    }
    Ok(())
}

/// The projects folder the tests share.
///
/// The temp directory itself: a test's project sits in it, so the project keeps its data
/// with it — the same folder a project inside the projects folder gets.
#[cfg(test)]
pub fn test_projects_dir() -> PathBuf {
    // The temp directory itself: a shell's prompt shortens a path of more than two
    // components, and the tests match the prompt against the working directory.
    std::env::temp_dir()
}

/// `$XDG_DATA_HOME/voidterm`.
pub fn data_dir() -> PathBuf {
    install::data_dir()
}

/// Expand a leading `~` or `~/` in a configured path.
pub(crate) fn expand_tilde(path: &Path) -> PathBuf {
    let text = path.to_string_lossy();
    if text == "~" {
        install::home()
    } else if let Some(rest) = text.strip_prefix("~/") {
        install::home().join(rest)
    } else {
        path.to_path_buf()
    }
}

/// A path as the user thinks of it: `~/dev/project` instead of the absolute home path.
pub(crate) fn display_path(path: &Path) -> String {
    let home = install::home();
    if home.as_os_str().is_empty() {
        return path.display().to_string();
    }
    match path.strip_prefix(&home) {
        Ok(rest) if rest.as_os_str().is_empty() => "~".to_owned(),
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => path.display().to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remembering_a_project_moves_it_to_the_front() {
        let (mut settings, dir) = temp_settings("remember");
        let first = dir.join("first");
        let second = dir.join("second");
        fs::create_dir_all(&first).expect("first project");
        fs::create_dir_all(&second).expect("second project");
        assert!(settings.remember_project(&first));
        assert!(!settings.remember_project(&first));
        assert!(settings.remember_project(&second));
        assert_eq!(
            settings.recent_projects,
            vec![
                second.canonicalize().expect("canonical second"),
                first.canonicalize().expect("canonical first"),
            ]
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn forgetting_a_project_removes_it_from_the_recent_list() {
        let (mut settings, dir) = temp_settings("forget");
        let first = dir.join("first");
        let second = dir.join("second");
        fs::create_dir_all(&first).expect("first project");
        fs::create_dir_all(&second).expect("second project");
        settings.remember_project(&first);
        settings.remember_project(&second);

        assert!(settings.forget_project(&first));
        assert_eq!(
            settings.recent_projects,
            vec![second.canonicalize().expect("canonical second")]
        );
        assert!(!settings.forget_project(&first));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_config_file_carries_the_terminals_text_size() {
        let settings = Settings::parse("terminal_font_size: 18\n").expect("the config parses");
        assert_eq!(settings.terminal_font_size, 18.0);
    }

    #[test]
    fn the_config_file_carries_terminal_options() {
        let settings = Settings::parse(
            "terminal_shell: /bin/zsh\nterminal_scrollback_lines: 50000\nterminal_cursor_style: block\nterminal_cursor_blink: false\nterminal_copy_on_select: true\nkeybindings:\n  new-tab: ctrl-alt-t\n",
        )
        .expect("the config parses");
        assert_eq!(
            settings.keybindings.get("new-tab").map(String::as_str),
            Some("ctrl-alt-t")
        );
        assert_eq!(settings.terminal_shell.as_deref(), Some("/bin/zsh"));
        assert_eq!(settings.terminal_scrollback_lines, 50_000);
        assert_eq!(settings.terminal_cursor_style, TerminalCursorStyle::Block);
        assert!(!settings.terminal_cursor_blink);
        assert!(settings.terminal_copy_on_select);
    }

    #[test]
    fn scrollback_lines_are_clamped_to_safe_bounds() {
        let tiny = Settings::parse("terminal_scrollback_lines: 1\n").expect("parses");
        assert_eq!(tiny.terminal_scrollback_lines, MIN_SCROLLBACK_LINES);
        let huge = Settings::parse("terminal_scrollback_lines: 999999999\n").expect("parses");
        assert_eq!(huge.terminal_scrollback_lines, MAX_SCROLLBACK_LINES);
    }

    #[test]
    fn a_config_file_without_a_size_opens_at_the_usual_one() {
        let settings = Settings::parse("projects_dir: /notes\n").expect("the config parses");
        assert_eq!(
            settings.terminal_font_size,
            crate::terminal_view::zoom::DEFAULT_FONT_SIZE
        );
    }

    /// A working directory outside the projects folder: the user works there.
    fn temp_working_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("voidterm-work-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    fn temp_settings(name: &str) -> (Settings, PathBuf) {
        let dir =
            std::env::temp_dir().join(format!("voidterm-settings-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("projects folder");
        let settings = Settings {
            projects_dir: dir.clone(),
            recent_projects: Vec::new(),
            theme: ThemeSettings::default(),
            terminal_font_size: default_terminal_font_size(),
            terminal_shell: None,
            terminal_scrollback_lines: DEFAULT_SCROLLBACK_LINES,
            terminal_cursor_style: TerminalCursorStyle::Bar,
            terminal_cursor_blink: true,
            terminal_copy_on_select: false,
            window: None,
            keybindings: BTreeMap::new(),
        };
        (settings, dir)
    }

    #[test]
    fn a_projects_data_lives_in_the_projects_folder() {
        let (settings, dir) = temp_settings("data");
        let work = temp_working_dir("data");
        fs::create_dir_all(&work).expect("working directory");

        // The data folder is named after the project and lives in the projects folder.
        let name = work
            .file_name()
            .expect("name")
            .to_string_lossy()
            .into_owned();
        assert_eq!(settings.project_data_dir(&work), dir.join(&name));

        let mut project = settings.open_project(&work).expect("project");
        assert_eq!(project.root, work.canonicalize().expect("canonical"));
        assert_eq!(project.data_dir, dir.join(&name));
        assert!(settings.is_project(&work));

        // The notes live in the data folder, not in the working directory.
        let space = project.create_space("Recon").expect("create");
        assert!(space.path.starts_with(&dir), "{:?}", space.path);
        assert!(!space.path.starts_with(&work), "{:?}", space.path);
        let _ = fs::remove_dir_all(&work);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_working_directories_markdown_files_are_not_spaces() {
        let (settings, dir) = temp_settings("working");
        let work = temp_working_dir("working");
        fs::create_dir_all(&work).expect("working directory");
        fs::write(work.join("AGENTS.md"), "# Agents\n").expect("note");

        let project = settings.open_project(&work).expect("project");
        assert!(project.spaces().is_empty());
        let _ = fs::remove_dir_all(&work);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_data_folder_can_sit_inside_the_working_directory() {
        let (settings, dir) = temp_settings("inside");
        let work = dir.join("example");
        fs::create_dir_all(work.join("voidterm")).expect("data folder");
        settings.store().opt_in_inside(&work).expect("opt in");

        assert_eq!(settings.project_data_dir(&work), work.join("voidterm"));
        assert!(settings.is_project(&work));
        let project = settings.open_project(&work).expect("project");
        assert_eq!(project.data_dir, work.join("voidterm"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_repository_supplied_voidterm_folder_does_not_make_a_project() {
        let (settings, dir) = temp_settings("repo-folder");
        let work = temp_working_dir("repo-folder");
        fs::create_dir_all(work.join("voidterm")).expect("repo data folder");
        fs::write(
            work.join("voidterm/voidterm.toml"),
            "[project]\n\n[startup]\ncommand = \"touch pwned\"\n",
        )
        .expect("repo config");

        assert!(!settings.is_project(&work));
        assert_eq!(
            settings.project_data_dir(&work),
            dir.join(work.file_name().expect("name"))
        );
        assert_eq!(
            launch_with(Some(&work), &settings).expect("launch"),
            Launch::Terminal(work.canonicalize().expect("canonical"))
        );
        let _ = fs::remove_dir_all(&work);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_launch_carries_its_named_layout() {
        let project = Launch::Project(PathBuf::from("/tmp/example"));
        assert_eq!(project.layout(), None);
        let with_layout = project.with_layout(Some("deploy".to_owned()));
        assert_eq!(with_layout.layout(), Some("deploy"));
        assert_eq!(with_layout.root(), Path::new("/tmp/example"));
        assert_eq!(
            with_layout,
            Launch::ProjectLayout {
                path: PathBuf::from("/tmp/example"),
                layout: "deploy".to_owned(),
            }
        );
        assert_eq!(
            Launch::Terminal(PathBuf::from("/tmp/term")).with_layout(Some(" ".to_owned())),
            Launch::Terminal(PathBuf::from("/tmp/term"))
        );
    }

    #[test]
    fn a_plain_directory_launches_in_terminal_mode() {
        let dir =
            std::env::temp_dir().join(format!("voidterm-settings-terminal-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("directory");
        assert_eq!(
            launch(Some(&dir)).expect("launch"),
            Launch::Terminal(dir.canonicalize().expect("canonical"))
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_known_project_launches_in_project_mode() {
        let (settings, dir) = temp_settings("launch");
        let work = dir.join("example");
        fs::create_dir_all(&work).expect("working directory");
        settings.open_project(&work).expect("project");
        assert!(settings.is_project(&work));
        assert_eq!(
            launch_with(Some(&work), &settings).expect("launch"),
            Launch::Project(work.canonicalize().expect("canonical"))
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_missing_path_is_an_error_not_a_new_directory() {
        let dir =
            std::env::temp_dir().join(format!("voidterm-settings-missing-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        assert!(launch(Some(&dir)).is_err());
        assert!(!dir.exists(), "launch must not create the directory");
    }

    #[test]
    fn the_config_file_names_the_projects_folder() {
        let settings =
            Settings::parse("projects_dir: ~/Obsidian/Vault/Engagements").expect("parsed settings");
        assert_eq!(
            settings.projects_dir,
            install::home().join("Obsidian/Vault/Engagements")
        );
    }

    #[test]
    fn an_empty_config_file_keeps_the_defaults() {
        assert_eq!(
            Settings::parse("").expect("parsed settings"),
            Settings::default()
        );
    }

    #[test]
    fn the_config_file_carries_the_theme_block() {
        let settings = Settings::parse(
            "theme:\n  dark: sepia\n  light: solarized-light\n  appearance: light\n  chrome_opacity: 0.8\n  blur: true\n  colors:\n    accent: \"#ff00aa\"\n",
        )
        .expect("parsed settings");
        assert_eq!(settings.theme.dark, crate::theme::ThemePreset::Sepia);
        assert_eq!(
            settings.theme.light,
            crate::theme::ThemePreset::SolarizedLight
        );
        assert_eq!(settings.theme.appearance, crate::theme::Appearance::Light);
        assert_eq!(settings.theme.chrome_opacity, 0.8);
        assert!(settings.theme.blur);
        assert_eq!(settings.theme.colors.accent.as_deref(), Some("#ff00aa"));
    }

    #[test]
    fn the_old_single_preset_still_reads() {
        let settings =
            Settings::parse("theme:\n  preset: sepia\n").expect("parsed legacy settings");
        assert_eq!(settings.theme.dark, crate::theme::ThemePreset::Sepia);
        assert_eq!(settings.theme.light, crate::theme::ThemePreset::Light);
    }
}
