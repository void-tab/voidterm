//! Interaction tests: real mouse and key events dispatched through the window, so tab
//! rename, tab reorder, and split resizing are checked through the same handlers the
//! user reaches. Positions are in logical pixels of the 1280×800 test window.

use std::{
    cell::{Cell, RefCell},
    fs,
    rc::Rc,
};

use gpui_kit::assets::IconName;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    AnyWindowHandle, AppContext, Axis, Context, Entity, Focusable, InteractiveElement, IntoElement,
    MouseButton, ParentElement, Render, SharedString, StatefulInteractiveElement, Styled, Window,
    div, point, px, size,
};

use super::{DropMark, Pane, PaneNode, Tab, Workspace, bind_keys};
use crate::context_menu::MenuItem;
use crate::drag::DropSlot;
use crate::theme::{self, color};

mod context_menu;
mod helpers;
mod insertion;
mod pane_drag;
mod selection;
mod splits;
mod tab_strip;
