//! Window shell, pure element tree/layout/input and the minimal demo surface.

pub mod anim;
pub mod command;
pub mod command_bar;
pub mod controls;
pub mod demo;
pub mod details;
pub mod geometry;
pub mod input;
pub mod layout;
pub mod pane;
pub mod sidebar;
pub mod strings;
pub mod theme;
pub mod tree;
pub mod views;
pub mod window;
pub mod workspace;

#[cfg(test)]
#[path = "../../oriel-core/tests/support/language.rs"]
mod test_language;
