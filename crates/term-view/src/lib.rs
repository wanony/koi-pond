//! Embedded native VT100 terminal view powered by `alacritty_terminal` and `herdr-core`'s `terminal.attach`.

pub mod colors;
pub mod keys;
pub mod view;

pub use colors::TermTheme;
pub use view::TerminalView;
