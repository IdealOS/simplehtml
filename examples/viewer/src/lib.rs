//! What the windowed simplehtml examples (the help viewer, the browser and
//! the Markdown preview) share:
//!
//! - [`Pane`]: one page in a rectangle, scrolled, with its links (hover,
//!   focus, Tab), `<details>` that open and close, `#anchor` jumps, find in
//!   page and dark mode;
//! - [`run`]: a winit window drawn with softbuffer, which hands an [`Ui`]
//!   plain events and shows the pixmap it draws; and [`screenshot`], the same
//!   drawing to a PNG with no window, for tests and documentation;
//! - [`markdown`]: Markdown to HTML, with a small stylesheet.

mod markdown;
mod pane;
mod window;

pub use markdown::markdown;
pub use pane::{Hit, Pane};
pub use window::{Event, Key, Response, Ui, Waker, run, screenshot};

/// HTML text, escaped to put in a page.
pub fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}
