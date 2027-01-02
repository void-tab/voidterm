//! Workspace context menus and the core commands they run: menu construction, command
//! registration, menu entry helpers, and invocation context helpers.

mod build;
mod entry;
mod invoke;
mod register;
mod register_space;

pub(super) use entry::{
    ADD_REMOTE, CONFIGURE, NO_HOSTS, SHOW_HIDDEN, core_category, core_id, floating_menu,
};
