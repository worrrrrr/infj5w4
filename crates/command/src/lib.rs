//! Command parsing and the shell execution backend.
//!
//! One command language is shared by every WOR interface: the CLI parses
//! process arguments into a [`Command`], the TUI/desktop/web console parse
//! typed lines, and the core executes them against the same [`CommandRunner`].

pub mod automation;
pub mod browser;
mod command;
pub mod document;
pub mod files;
mod runner;
mod shell;

pub use browser::BrowserBackend;
pub use command::{Command, CommandError, parse_input, quote_arg, tokenize_line};
pub use files::FilesBackend;
pub use model::CommandResponse;
pub use runner::{
    CommandContext, CommandExtension, CommandRunner, CommandSpec, execute_argv, execute_line,
    format_help,
};
pub use shell::ShellBackend;

use wor_model as model;
