//! A window for a [`Ui`]: winit for the window and its events, softbuffer to
//! show the pixels the `Ui` draws with tiny-skia. Everything the `Ui` sees is
//! in CSS pixels; the window's scale factor turns them into device pixels.

use std::num::NonZeroU32;
use std::rc::Rc;

use simplehtml_paint::tiny_skia::{Pixmap, PixmapMut};
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, EventLoop, EventLoopProxy};
use winit::keyboard::{Key as WinitKey, ModifiersState, NamedKey};
use winit::window::{CursorIcon, Window, WindowId};

/// A key the examples act on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Up,
    Down,
    Left,
    Right,
    PageUp,
    PageDown,
    Home,
    End,
    Space,
    Tab,
    Enter,
    Escape,
    Backspace,
    /// A letter or other character, for shortcuts.
    Char(char),
}

/// What happened, in CSS pixels from the window's top left.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// The window is this big now (also the first event).
    Resize { width: f32, height: f32 },
    /// The wheel or trackpad scrolled the page by this much: positive is down.
    Scroll { x: f32, y: f32, dy: f32 },
    /// The pointer moved here.
    Move { x: f32, y: f32 },
    /// The pointer left the window.
    Leave,
    /// A click here.
    Click { x: f32, y: f32 },
    /// A key, with Shift, Command (Control off macOS) and Alt (Option).
    Key { key: Key, shift: bool, command: bool, alt: bool },
    /// Text typed, without Command held.
    Text(String),
    /// [`Waker::wake`] was called, from another thread.
    Wake,
}

/// What the window should do after an event.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Response {
    /// Draw again.
    pub redraw: bool,
    /// Close the window and end the program.
    pub quit: bool,
}

impl Response {
    /// Draw again.
    pub const REDRAW: Response = Response { redraw: true, quit: false };
    /// Nothing to do.
    pub const NOTHING: Response = Response { redraw: false, quit: false };
    /// Close the window.
    pub const QUIT: Response = Response { redraw: false, quit: true };

    /// Draw again if `yes`.
    pub fn redraw_if(yes: bool) -> Response {
        Response { redraw: yes, quit: false }
    }
}

/// A program shown in a window.
pub trait Ui {
    /// The window's title.
    fn title(&self) -> String;
    /// Handles an event.
    fn event(&mut self, event: Event) -> Response;
    /// Draws the whole window into `pixmap`, at `scale` device pixels per
    /// CSS pixel.
    fn draw(&mut self, pixmap: &mut PixmapMut, scale: f32);
    /// Whether the pointer is over something to click, for a hand cursor.
    fn hand(&self) -> bool {
        false
    }
}

/// Wakes the window from another thread: its [`Ui`] gets [`Event::Wake`].
#[derive(Clone)]
pub struct Waker(Option<EventLoopProxy<()>>);

impl Waker {
    /// A waker that wakes nothing, for running a `Ui` without a window.
    pub fn none() -> Waker {
        Waker(None)
    }

    /// Sends [`Event::Wake`] to the window's `Ui`.
    pub fn wake(&self) {
        if let Some(proxy) = &self.0 {
            let _ = proxy.send_event(());
        }
    }
}

/// Opens a window `width` by `height` CSS pixels showing the `Ui` `make`
/// returns, and runs until it's closed.
pub fn run<U: Ui>(width: f32, height: f32, make: impl FnOnce(Waker) -> U) -> Result<(), String> {
    let event_loop = EventLoop::new().map_err(|e| e.to_string())?;
    let ui = make(Waker(Some(event_loop.create_proxy())));
    let mut app = App {
        ui,
        size: (width, height),
        shown: None,
        pixmap: None,
        mods: ModifiersState::empty(),
        at: (0.0, 0.0),
    };
    event_loop.run_app(&mut app).map_err(|e| e.to_string())
}

/// What the `Ui` draws in a window `width` by `height` CSS pixels at
/// `scale`, with no window: for screenshots and tests.
pub fn screenshot(ui: &mut dyn Ui, width: f32, height: f32, scale: f32) -> Option<Pixmap> {
    ui.event(Event::Resize { width, height });
    let mut pixmap = Pixmap::new((width * scale).round() as u32, (height * scale).round() as u32)?;
    ui.draw(&mut pixmap.as_mut(), scale);
    Some(pixmap)
}

type Surface = softbuffer::Surface<Rc<Window>, Rc<Window>>;

struct App<U> {
    ui: U,
    size: (f32, f32),
    shown: Option<(Rc<Window>, Surface)>,
    pixmap: Option<Pixmap>,
    mods: ModifiersState,
    at: (f32, f32),
}

impl<U: Ui> App<U> {
    fn respond(&mut self, event_loop: &ActiveEventLoop, response: Response) {
        if response.quit {
            event_loop.exit();
            return;
        }
        let Some((window, _)) = &self.shown else { return };
        window.set_title(&self.ui.title());
        window.set_cursor(if self.ui.hand() { CursorIcon::Pointer } else { CursorIcon::Default });
        if response.redraw {
            window.request_redraw();
        }
    }

    fn redraw(&mut self) {
        let Some((window, surface)) = &mut self.shown else { return };
        let size = window.inner_size();
        let (Some(w), Some(h)) = (NonZeroU32::new(size.width), NonZeroU32::new(size.height)) else { return };
        let scale = window.scale_factor() as f32;
        let pixmap = match self.pixmap.take() {
            Some(p) if p.width() == size.width && p.height() == size.height => p,
            _ => match Pixmap::new(size.width, size.height) {
                Some(p) => p,
                None => return,
            },
        };
        let mut pixmap = pixmap;
        self.ui.draw(&mut pixmap.as_mut(), scale);
        if surface.resize(w, h).is_ok()
            && let Ok(mut buffer) = surface.buffer_mut()
        {
            // Opaque pixels, so premultiplied is the same as straight.
            for (out, px) in buffer.iter_mut().zip(pixmap.pixels()) {
                *out = (u32::from(px.red()) << 16) | (u32::from(px.green()) << 8) | u32::from(px.blue());
            }
            let _ = buffer.present();
        }
        self.pixmap = Some(pixmap);
    }
}

impl<U: Ui> ApplicationHandler for App<U> {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.shown.is_some() {
            return;
        }
        let attributes = Window::default_attributes()
            .with_title(self.ui.title())
            .with_inner_size(LogicalSize::new(self.size.0, self.size.1));
        let window = match event_loop.create_window(attributes) {
            Ok(w) => Rc::new(w),
            Err(e) => {
                eprintln!("no window: {e}");
                event_loop.exit();
                return;
            }
        };
        let surface = softbuffer::Context::new(window.clone())
            .and_then(|context| softbuffer::Surface::new(&context, window.clone()));
        match surface {
            Ok(surface) => self.shown = Some((window, surface)),
            Err(e) => {
                eprintln!("nothing to draw in: {e}");
                event_loop.exit();
            }
        }
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, (): ()) {
        let response = self.ui.event(Event::Wake);
        self.respond(event_loop, response);
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        let scale = self.shown.as_ref().map_or(1.0, |(w, _)| w.scale_factor() as f32);
        let ours = match event {
            WindowEvent::CloseRequested => {
                event_loop.exit();
                return;
            }
            WindowEvent::RedrawRequested => {
                self.redraw();
                return;
            }
            WindowEvent::Resized(size) => {
                Event::Resize { width: size.width as f32 / scale, height: size.height as f32 / scale }
            }
            WindowEvent::ScaleFactorChanged { .. } => {
                let Some((window, _)) = &self.shown else { return };
                let size = window.inner_size();
                Event::Resize { width: size.width as f32 / scale, height: size.height as f32 / scale }
            }
            WindowEvent::ModifiersChanged(mods) => {
                self.mods = mods.state();
                return;
            }
            WindowEvent::CursorMoved { position, .. } => {
                self.at = (position.x as f32 / scale, position.y as f32 / scale);
                Event::Move { x: self.at.0, y: self.at.1 }
            }
            WindowEvent::CursorLeft { .. } => Event::Leave,
            WindowEvent::MouseInput { state: ElementState::Pressed, button: MouseButton::Left, .. } => {
                Event::Click { x: self.at.0, y: self.at.1 }
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let dy = match delta {
                    MouseScrollDelta::LineDelta(_, y) => -y * 40.0,
                    MouseScrollDelta::PixelDelta(p) => -(p.y as f32) / scale,
                };
                Event::Scroll { x: self.at.0, y: self.at.1, dy }
            }
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => {
                let command =
                    if cfg!(target_os = "macos") { self.mods.super_key() } else { self.mods.control_key() };
                let (shift, alt) = (self.mods.shift_key(), self.mods.alt_key());
                let key = match &event.logical_key {
                    WinitKey::Named(named) => match named {
                        NamedKey::ArrowUp => Some(Key::Up),
                        NamedKey::ArrowDown => Some(Key::Down),
                        NamedKey::ArrowLeft => Some(Key::Left),
                        NamedKey::ArrowRight => Some(Key::Right),
                        NamedKey::PageUp => Some(Key::PageUp),
                        NamedKey::PageDown => Some(Key::PageDown),
                        NamedKey::Home => Some(Key::Home),
                        NamedKey::End => Some(Key::End),
                        NamedKey::Space => Some(Key::Space),
                        NamedKey::Tab => Some(Key::Tab),
                        NamedKey::Enter => Some(Key::Enter),
                        NamedKey::Escape => Some(Key::Escape),
                        NamedKey::Backspace => Some(Key::Backspace),
                        _ => None,
                    },
                    WinitKey::Character(c) if command || alt => {
                        c.chars().next().map(|c| Key::Char(c.to_ascii_lowercase()))
                    }
                    _ => None,
                };
                let mut response = Response::NOTHING;
                if let Some(key) = key {
                    // Space is text too; the Ui decides which it means.
                    response = self.ui.event(Event::Key { key, shift, command, alt });
                }
                if !command
                    && key.is_none_or(|k| k == Key::Space)
                    && let Some(text) = event.text.as_ref().filter(|t| t.chars().all(|c| !c.is_control()))
                {
                    let r = self.ui.event(Event::Text(text.to_string()));
                    response =
                        Response { redraw: response.redraw || r.redraw, quit: response.quit || r.quit };
                }
                self.respond(event_loop, response);
                return;
            }
            _ => return,
        };
        let response = self.ui.event(ours);
        self.respond(event_loop, response);
    }
}
