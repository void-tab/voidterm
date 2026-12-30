//! The application command registry.
//!
//! Every command the workspace can run — core or plugin — has a stable
//! [`CommandId`], the metadata the palette and menus draw, optional default
//! keybindings, and a handler. The registry owns them by ID and is the one
//! namespace the palette, menu, and keymap read.
//!
//! Handlers take the generic workspace type and run on the foreground thread,
//! so they are held in `Rc`, not `Arc`.
//!
//! The registry is shared the same way: a workspace holds it behind an `Rc`,
//! so a command can run against the whole workspace without the workspace
//! borrowing its own registry. A registration changes the registry through
//! `Rc::make_mut`, which clones it when it is shared, which is why the
//! registry and the commands in it are cloneable.

use std::collections::BTreeMap;
use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::{Context, KeyBinding, SharedString, Window};
use plugin::contribution::{CommandContext, CommandId};

/// A command's handler, run against the workspace it was registered for.
pub type CommandHandler<C> = Rc<dyn Fn(&mut C, CommandInvocation, &mut Window, &mut Context<C>)>;

/// An error from [`CommandRegistry::register`] or [`CommandRegistry::invoke`].
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum CommandError {
    #[error("a command with id `{0}` is already registered")]
    Duplicate(CommandId),
    #[error("no command with id `{0}` is registered")]
    NotFound(CommandId),
}

/// The arguments and context passed when a command runs.
pub struct CommandInvocation {
    /// Command-specific arguments.
    pub args: serde_json::Value,
    /// The surface that ran the command.
    pub context: CommandContext,
}

/// One registered command.
pub struct Command<C: 'static> {
    pub id: CommandId,
    /// The palette title.
    pub title: SharedString,
    /// The palette group; `None` sorts and draws before any named category.
    pub category: Option<SharedString>,
    pub icon: Option<IconName>,
    /// Keybindings the workspace binds when it adopts the registry.
    pub default_keys: Vec<KeyBinding>,
    pub handler: CommandHandler<C>,
}

/// The command registry, keyed by [`CommandId`].
///
/// A workspace shares one behind an `Rc` and changes it through
/// `Rc::make_mut`: the registry is cloned when it is shared, so a change
/// never reaches the copies other holders keep.
pub struct CommandRegistry<C: 'static> {
    commands: BTreeMap<CommandId, Command<C>>,
}

/// A clone shares the handler rather than copying it, and does not need the
/// workspace to be cloneable: the workspace only ever runs a command.
impl<C: 'static> Clone for Command<C> {
    fn clone(&self) -> Self {
        Self {
            id: self.id.clone(),
            title: self.title.clone(),
            category: self.category.clone(),
            icon: self.icon,
            default_keys: self.default_keys.clone(),
            handler: self.handler.clone(),
        }
    }
}

/// A clone copies the commands, so a shared registry can be changed without
/// the change reaching the copies other holders keep.
impl<C: 'static> Clone for CommandRegistry<C> {
    fn clone(&self) -> Self {
        Self {
            commands: self.commands.clone(),
        }
    }
}

impl<C: 'static> CommandRegistry<C> {
    pub fn new() -> Self {
        Self {
            commands: BTreeMap::new(),
        }
    }

    /// Adds a command. An existing command with the same ID is kept.
    pub fn register(&mut self, command: Command<C>) -> Result<(), CommandError> {
        if self.commands.contains_key(&command.id) {
            return Err(CommandError::Duplicate(command.id));
        }
        let id = command.id.clone();
        self.commands.insert(id, command);
        Ok(())
    }

    /// Installs a command, returning the command it replaced.
    pub fn replace(&mut self, command: Command<C>) -> Option<Command<C>> {
        self.commands.insert(command.id.clone(), command)
    }

    pub fn remove(&mut self, id: &CommandId) -> Option<Command<C>> {
        self.commands.remove(id)
    }

    pub fn get(&self, id: &CommandId) -> Option<&Command<C>> {
        self.commands.get(id)
    }

    /// Every command, ordered by category, then title, then ID.
    ///
    /// The order is stable so the palette lists commands the same way on every
    /// load and menus do not reorder as commands are registered.
    pub fn iter(&self) -> impl Iterator<Item = &Command<C>> {
        let mut commands: Vec<&Command<C>> = self.commands.values().collect();
        commands.sort_by(|a, b| {
            a.category
                .as_deref()
                .cmp(&b.category.as_deref())
                .then_with(|| a.title.as_ref().cmp(b.title.as_ref()))
                .then_with(|| a.id.cmp(&b.id))
        });
        commands.into_iter()
    }

    /// Runs the command with this ID against `target`.
    pub fn invoke(
        &self,
        id: &CommandId,
        invocation: CommandInvocation,
        target: &mut C,
        window: &mut Window,
        cx: &mut Context<C>,
    ) -> Result<(), CommandError> {
        let Some(command) = self.commands.get(id) else {
            return Err(CommandError::NotFound(id.clone()));
        };
        (command.handler)(target, invocation, window, cx);
        Ok(())
    }

    pub fn len(&self) -> usize {
        self.commands.len()
    }

    pub fn is_empty(&self) -> bool {
        self.commands.is_empty()
    }

    pub fn contains(&self, id: &CommandId) -> bool {
        self.commands.contains_key(id)
    }
}

impl<C: 'static> Default for CommandRegistry<C> {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::{
        AnyWindowHandle, AppContext, Context, Entity, HeadlessAppContext, IntoElement, Render, div,
        px, size,
    };
    use serde_json::{Value, json};

    use super::{Command, CommandError, CommandInvocation, CommandRegistry};
    use plugin::contribution::{CommandContext, CommandId};

    /// The state a test command runs against.
    #[derive(Default)]
    struct TestRoot {
        calls: Vec<CommandId>,
        args: Vec<Value>,
    }

    impl Render for TestRoot {
        fn render(
            &mut self,
            _window: &mut gpui_kit::Window,
            _cx: &mut Context<Self>,
        ) -> impl IntoElement {
            div()
        }
    }

    fn id(value: &str) -> CommandId {
        CommandId::new(value).expect("valid command id")
    }

    fn command(id_value: &str, title: &str, category: Option<&str>) -> Command<TestRoot> {
        let command_id = id(id_value);
        Command {
            id: command_id.clone(),
            title: title.into(),
            category: category.map(Into::into),
            icon: None,
            default_keys: Vec::new(),
            handler: std::rc::Rc::new(
                move |target: &mut TestRoot,
                      invocation: CommandInvocation,
                      _window: &mut gpui_kit::Window,
                      _cx: &mut Context<TestRoot>| {
                    target.calls.push(command_id.clone());
                    target.args.push(invocation.args);
                },
            ),
        }
    }

    fn registering(commands: &[(&str, &str, Option<&str>)]) -> CommandRegistry<TestRoot> {
        let mut registry = CommandRegistry::new();
        for (command_id, title, category) in commands {
            registry
                .register(command(command_id, title, *category))
                .expect("register");
        }
        registry
    }

    #[test]
    fn commands_are_looked_up_and_listed_in_category_title_id_order() {
        let registry = registering(&[
            ("core.zeta", "Zeta", None),
            ("editor.copy", "Copy", Some("Editor")),
            ("core.tab", "Tab", Some("Core")),
            ("core.alpha", "Alpha", None),
            ("editor.bold", "Bold", Some("Editor")),
        ]);

        assert_eq!(registry.len(), 5);
        assert!(!registry.is_empty());
        assert!(registry.contains(&id("core.alpha")));
        assert!(!registry.contains(&id("core.missing")));
        assert_eq!(
            registry
                .get(&id("editor.copy"))
                .map(|command| command.title.as_ref()),
            Some("Copy")
        );
        assert!(registry.get(&id("core.missing")).is_none());

        let ids: Vec<&str> = registry.iter().map(|command| command.id.as_str()).collect();
        assert_eq!(
            ids,
            [
                "core.alpha",
                "core.zeta",
                "core.tab",
                "editor.bold",
                "editor.copy"
            ]
        );
    }

    #[test]
    fn equal_titles_and_categories_order_by_id() {
        let registry = registering(&[("core.beta", "Same", None), ("core.alpha", "Same", None)]);
        let ids: Vec<&str> = registry.iter().map(|command| command.id.as_str()).collect();
        assert_eq!(ids, ["core.alpha", "core.beta"]);
    }

    #[test]
    fn duplicate_ids_are_rejected_and_the_original_is_kept() {
        let mut registry = CommandRegistry::new();
        registry
            .register(command("core.tab", "New tab", None))
            .expect("first registration");

        let error = registry
            .register(command("core.tab", "Replace tab", Some("Core")))
            .expect_err("duplicate rejected");
        assert_eq!(error, CommandError::Duplicate(id("core.tab")));

        let command = registry.get(&id("core.tab")).expect("the original");
        assert_eq!(command.title.as_ref(), "New tab");
        assert!(command.category.is_none());
        assert_eq!(registry.len(), 1);
    }

    #[test]
    fn replace_returns_the_previous_command_and_installs_the_new_one() {
        let mut registry = CommandRegistry::new();
        registry
            .register(command("core.tab", "New tab", None))
            .expect("first registration");

        let previous = registry
            .replace(command("core.tab", "Open tab", Some("Core")))
            .expect("the replaced command");
        assert_eq!(previous.title.as_ref(), "New tab");
        let current = registry.get(&id("core.tab")).expect("the new command");
        assert_eq!(current.title.as_ref(), "Open tab");
        assert_eq!(
            current.category.as_ref().map(|category| category.as_ref()),
            Some("Core")
        );
        assert_eq!(registry.len(), 1);

        assert!(
            registry
                .replace(command("core.other", "Other", None))
                .is_none()
        );
        assert_eq!(registry.len(), 2);
    }

    #[test]
    fn remove_takes_the_command_out_of_the_registry() {
        let mut registry = registering(&[("core.tab", "New tab", None)]);

        let removed = registry
            .remove(&id("core.tab"))
            .expect("the removed command");
        assert_eq!(removed.title.as_ref(), "New tab");
        assert!(registry.get(&id("core.tab")).is_none());
        assert!(registry.is_empty());
        assert!(registry.remove(&id("core.tab")).is_none());
    }

    /// A root view: opening a window is the cheapest way to obtain a GPUI
    /// `Window` and `Context`. The command handlers do not render anything.
    #[test]
    fn invoke_runs_the_handler_and_reports_unknown_ids() {
        let mut registry = CommandRegistry::new();
        registry
            .register(command("core.tab", "New tab", None))
            .expect("register");

        let mut cx =
            HeadlessAppContext::new(gpui_kit::platform::current_platform(true).text_system());
        let root: Entity<TestRoot> = cx.new(|_| TestRoot::default());
        let handle = cx
            .open_window(size(px(640.0), px(400.0)), {
                let root = root.clone();
                move |_window, _cx| root.clone()
            })
            .expect("test window");
        let handle: AnyWindowHandle = handle.into();

        let invocation = CommandInvocation {
            args: json!({ "count": 2 }),
            context: CommandContext::default(),
        };
        let (result, calls, args) = cx
            .update_window(handle, |_view, window, cx| {
                root.update(cx, |view, cx| {
                    let result = registry.invoke(&id("core.tab"), invocation, view, window, cx);
                    (result, view.calls.clone(), view.args.clone())
                })
            })
            .expect("update the test window");
        result.expect("the command runs");
        assert_eq!(calls, [id("core.tab")]);
        assert_eq!(args, [json!({ "count": 2 })]);

        let (result, calls) = cx
            .update_window(handle, |_view, window, cx| {
                root.update(cx, |view, cx| {
                    let result = registry.invoke(
                        &id("core.missing"),
                        CommandInvocation {
                            args: Value::Null,
                            context: CommandContext::default(),
                        },
                        view,
                        window,
                        cx,
                    );
                    (result, view.calls.clone())
                })
            })
            .expect("update the test window");
        assert_eq!(result, Err(CommandError::NotFound(id("core.missing"))));
        assert_eq!(calls, [id("core.tab")]);
    }

    /// A handler that panics must not take the commands with it.
    ///
    /// The workspace holds the registry behind an `Rc` and a command runs
    /// against a clone of that handle, so the panic unwinds past the call and
    /// the commands are still there for the next one.
    #[test]
    fn a_panicking_handler_leaves_the_shared_registry_intact() {
        let mut registry = CommandRegistry::new();
        registry
            .register(command("core.tab", "New tab", None))
            .expect("register");
        registry
            .register(Command {
                id: id("core.boom"),
                title: "Boom".into(),
                category: None,
                icon: None,
                default_keys: Vec::new(),
                handler: std::rc::Rc::new(
                    |_target: &mut TestRoot,
                     _invocation: CommandInvocation,
                     _window: &mut gpui_kit::Window,
                     _cx: &mut Context<TestRoot>| {
                        panic!("the handler fails");
                    },
                ),
            })
            .expect("register");

        // The workspace's handle on the registry, and the handle the call
        // borrows.
        let registry = std::rc::Rc::new(registry);
        let borrowed = registry.clone();

        let mut cx =
            HeadlessAppContext::new(gpui_kit::platform::current_platform(true).text_system());
        let root: Entity<TestRoot> = cx.new(|_| TestRoot::default());
        let handle = cx
            .open_window(size(px(640.0), px(400.0)), {
                let root = root.clone();
                move |_window, _cx| root.clone()
            })
            .expect("test window");
        let handle: AnyWindowHandle = handle.into();

        let outcome = cx
            .update_window(handle, |_view, window, cx| {
                root.update(cx, |view, cx| {
                    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        borrowed.invoke(
                            &id("core.boom"),
                            CommandInvocation {
                                args: Value::Null,
                                context: CommandContext::default(),
                            },
                            view,
                            window,
                            cx,
                        )
                    }))
                })
            })
            .expect("update the test window");
        assert!(outcome.is_err(), "the handler panicked");

        assert_eq!(registry.len(), 2);
        assert!(registry.contains(&id("core.tab")));
    }
}
