//! The shared store: the variables in memory, their debounced write, and its lock.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, OnceLock},
    time::Duration,
};

use gpui_kit::BackgroundExecutor;
use plugin::variables::{VariableDeclaration, VariableError, VariableKind, VariableValue};
use serde_json::Value as Json;
use tracing::warn;

use super::file::{
    VARIABLES_FILE, exclude_from_repository, read_variables, render, write_variables,
};
use super::model::{Variable, check_value};

/// How long a change waits before the variables are written.
///
/// A test moves its clock in small steps, so the wait is short there: the file is
/// written within the frames the test draws.
const VARIABLES_DEBOUNCE: Duration = if cfg!(test) {
    Duration::from_millis(5)
} else {
    Duration::from_millis(500)
};

/// The project's variables.
///
/// The store is shared: the window reads and writes it on the GPUI thread, and the
/// plugins read and write it from the supervisor's worker threads.
pub struct VariableStore {
    /// The variables, the file they live in, and the write that follows them.
    state: Arc<State>,
}

/// What the store holds: the variables, the file, and the write that follows them.
struct State {
    /// The file the variables are written to, when the window has a project.
    path: Option<PathBuf>,
    /// The variables, and what the file does not have yet.
    variables: Mutex<Variables>,
    /// The executor the write runs on; empty until a window hands one over.
    executor: OnceLock<BackgroundExecutor>,
    /// Keeps two writers off the same file.
    write_lock: Mutex<()>,
}

/// The variables, and what the file does not have yet.
struct Variables {
    /// The variables, by name.
    by_name: BTreeMap<String, Variable>,
    /// The file does not have the last change yet.
    dirty: bool,
    /// A write is waiting for the typing to stop.
    scheduled: bool,
}

impl VariableStore {
    /// Open the store of a project.
    ///
    /// `root` is the project's folder; without one the variables live in memory only. A
    /// file that cannot be read leaves the store empty: a window that cannot open is
    /// worse than a window without the variables it could not read.
    pub fn open(root: Option<&Path>) -> Self {
        let path = root.map(|root| root.join(".voidterm").join(VARIABLES_FILE));
        let by_name = path
            .as_ref()
            .map(|path| read_variables(path))
            .unwrap_or_default();
        Self {
            state: Arc::new(State {
                path,
                variables: Mutex::new(Variables {
                    by_name,
                    dirty: false,
                    scheduled: false,
                }),
                executor: OnceLock::new(),
                write_lock: Mutex::new(()),
            }),
        }
    }

    /// The file the variables are written to, when there is one.
    pub fn path(&self) -> Option<&Path> {
        self.state.path.as_deref()
    }

    /// Every variable, by name.
    pub fn list(&self) -> Vec<Variable> {
        self.lock().by_name.values().cloned().collect()
    }

    /// One variable.
    pub fn get(&self, name: &str) -> Option<Variable> {
        self.lock().by_name.get(name).cloned()
    }

    /// Declare a variable: create it, or say what it is.
    ///
    /// The declaration is what a plugin sends. A variable that already exists keeps its
    /// value while its kind stays the same; a new kind empties it. A value the new
    /// options no longer hold is emptied too.
    pub fn define(
        &self,
        declaration: &VariableDeclaration,
        owner: Option<&str>,
    ) -> Result<Variable, VariableError> {
        declaration.validate()?;
        let mut variables = self.lock();
        let variable = match variables.by_name.get_mut(&declaration.name) {
            Some(variable) => {
                let same_kind = variable.kind == declaration.kind;
                variable.kind = declaration.kind;
                variable.options = declaration.options.clone();
                variable.label = declaration.label.clone();
                variable.description = declaration.description.clone();
                if variable.owner.is_none() {
                    variable.owner = owner.map(str::to_owned);
                }
                let text = variable.value.to_text();
                let keeps_value = same_kind
                    && (text.is_empty()
                        || declaration.options.is_empty()
                        || declaration.options.iter().any(|option| option == &text));
                if !keeps_value {
                    variable.value = declaration.kind.empty_value();
                }
                variable.clone()
            }
            None => {
                let variable = Variable {
                    name: declaration.name.clone(),
                    kind: declaration.kind,
                    options: declaration.options.clone(),
                    owner: owner.map(str::to_owned),
                    label: declaration.label.clone(),
                    description: declaration.description.clone(),
                    value: declaration.kind.empty_value(),
                };
                let name = variable.name.clone();
                variables.by_name.insert(name, variable.clone());
                variable
            }
        };
        drop(variables);
        self.persist()?;
        Ok(variable)
    }

    /// Set the value of a variable that exists.
    pub fn set(&self, name: &str, value: VariableValue) -> Result<(), VariableError> {
        {
            let mut variables = self.lock();
            let variable = variables
                .by_name
                .get_mut(name)
                .ok_or_else(|| VariableError::UnknownVariable(name.to_owned()))?;
            check_value(variable, &value)?;
            variable.value = value;
        }
        self.persist()
    }

    /// Set a value that arrives as JSON, creating the variable when it is new.
    ///
    /// A variable that exists keeps its kind: a whole number written to a float variable
    /// is read as a float, and text written to an integer variable is refused.
    pub fn set_json(
        &self,
        name: &str,
        value: &Json,
        owner: Option<&str>,
    ) -> Result<Variable, VariableError> {
        let kind = {
            let variables = self.lock();
            match variables.by_name.get(name) {
                Some(variable) => variable.kind,
                None => VariableValue::kind_of_json(value).ok_or_else(|| {
                    VariableError::TypeMismatch {
                        expected: VariableKind::String,
                        given: VariableValue::kind_name(value),
                    }
                })?,
            }
        };
        let value = VariableValue::from_json(kind, value)?;
        {
            let mut variables = self.lock();
            let variable = variables
                .by_name
                .entry(name.to_owned())
                .or_insert_with(|| Variable {
                    name: name.to_owned(),
                    kind,
                    options: Vec::new(),
                    owner: owner.map(str::to_owned),
                    label: None,
                    description: None,
                    value: kind.empty_value(),
                });
            check_value(variable, &value)?;
            variable.value = value;
        }
        self.persist()?;
        self.get(name)
            .ok_or_else(|| VariableError::UnknownVariable(name.to_owned()))
    }

    /// Remove a variable. The value goes with it.
    pub fn remove(&self, name: &str) -> bool {
        let removed = {
            let mut variables = self.lock();
            variables.by_name.remove(name).is_some()
        };
        if removed && let Err(error) = self.persist() {
            warn!(%error, "variables: could not write the file");
        }
        removed
    }

    /// Let the write run off the window's thread.
    ///
    /// The write waits for the typing to stop and then runs on the executor, so a value
    /// that takes a moment to write does not freeze the window.
    ///
    /// It answers whether the store had no executor yet: the first window to hand one
    /// over is the one that watches for the app quitting.
    pub fn attach_executor(&self, executor: BackgroundExecutor) -> bool {
        self.state.executor.set(executor).is_ok()
    }

    /// Write the variables now, whatever the timer was going to do.
    pub fn flush(&self) -> Result<(), VariableError> {
        self.state.write()
    }

    /// Write the file, when there is one.
    ///
    /// The write is debounced and runs off the window's thread: a burst of edits is one
    /// write, and the window does not wait for the disk.
    fn persist(&self) -> Result<(), VariableError> {
        if self.state.path.is_none() {
            return Ok(());
        }
        // The file is in the change's debt until the write lands.
        {
            let mut variables = self.lock();
            variables.dirty = true;
        }
        match self.executor() {
            Some(executor) => {
                schedule(self.state.clone(), executor);
                Ok(())
            }
            // Without a window there is no other thread to write on.
            None => self.state.write(),
        }
    }

    /// The executor the write runs on, when a window handed one over.
    fn executor(&self) -> Option<BackgroundExecutor> {
        self.state.executor.get().cloned()
    }

    fn lock(&self) -> MutexGuard<'_, Variables> {
        self.state.lock()
    }
}

impl State {
    /// The variables, and what the file does not have yet.
    fn lock(&self) -> MutexGuard<'_, Variables> {
        self.variables
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// The timer that waits for the typing to stop is done.
    fn settled(&self) {
        let mut variables = self.lock();
        variables.scheduled = false;
    }

    /// The file does not have the last change yet.
    fn dirty(&self) -> bool {
        self.lock().dirty
    }

    /// Write the file with the variables as they are now.
    ///
    /// The file is written through a temporary one and renamed over the old copy, so a
    /// reader never sees half of it.
    fn write(&self) -> Result<(), VariableError> {
        let Some(path) = self.path.clone() else {
            return Ok(());
        };
        // Two writers would fight over the file: one of them waits.
        let _writing = self
            .write_lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let text = {
            let mut variables = self.lock();
            if !variables.dirty {
                return Ok(());
            }
            // The file is brought up to date with what is rendered here.
            variables.dirty = false;
            render(&variables.by_name)
        };
        if let Err(error) = write_variables(&path, &text) {
            self.dirty_again();
            return Err(error);
        }
        if let Err(error) = exclude_from_repository(&path) {
            self.dirty_again();
            return Err(error);
        }
        Ok(())
    }

    /// The file still has the old copy: the change is written again.
    fn dirty_again(&self) {
        let mut variables = self.lock();
        variables.dirty = true;
    }
}

/// Write the file at most [`VARIABLES_DEBOUNCE`] after the change that marked it dirty.
///
/// One timer waits for all of them: a burst of edits is one write, not one write per
/// keystroke.
fn schedule(state: Arc<State>, executor: BackgroundExecutor) {
    {
        let mut variables = state.lock();
        if variables.scheduled {
            // A write is already waiting: it carries this change too.
            return;
        }
        variables.scheduled = true;
    }
    let timer = executor.clone();
    executor
        .spawn(async move {
            timer.timer(VARIABLES_DEBOUNCE).await;
            state.settled();
            if let Err(error) = state.write() {
                // The file is still owed: the next change writes it.
                tracing::error!(%error, "variables: could not write the file");
                return;
            }
            // A change that came while the file was written is written next.
            if state.dirty() {
                schedule(state, timer);
            }
        })
        .detach();
}
