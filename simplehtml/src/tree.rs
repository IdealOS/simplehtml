//! The simple HTML tree: what normalizing writes and layout reads.
//!
//! Nodes sit in one `Vec`, the root first, and a node's children always come
//! after it, so the tree can't loop. Each node names a style set: one computed
//! style per width band, since `@media` rules make a message's styles depend on
//! the width it is shown at. Styles and sets are shared, so a newsletter's
//! thousand cells with the same look cost one style.
//!
//! Whoever receives a tree from another process checks it with
//! [`Doc::validate`] before laying it out.

#[cfg(feature = "serde")]
use serde::{Deserialize, Serialize};

use crate::style::Style;

/// Bumped when the format changes, so stored trees are normalized again.
pub const VERSION: u32 = 1;

/// Bounds on one tree. Normalizing stays within them; [`Doc::validate`]
/// refuses a tree that doesn't.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    /// The most nodes.
    pub nodes: usize,
    /// The deepest a node may be, the root at depth 0.
    pub depth: usize,
    /// The most table cells.
    pub cells: usize,
    /// The largest `colspan`, `rowspan` or column `span`.
    pub span: u16,
    /// The most bytes of text, in text nodes and placeholders together.
    pub text_bytes: usize,
    /// The most distinct links.
    pub links: usize,
    /// The most distinct styles.
    pub styles: usize,
    /// The most width bands.
    pub bands: usize,
    /// The schemes, besides the web's, a first-party page's own links may use
    /// (see [`crate::scheme_link`]), each with its colon and in lower case:
    /// an embedder's `app:` to open an app, say. None by default; untrusted
    /// content never gets them.
    pub link_schemes: &'static [&'static str],
    /// The same for a first-party page's own pictures (an embedder's
    /// `blob:<hash>`, say): such a source is kept as an
    /// [`ImageSrc::Relative`] one, for the embedder to find.
    pub image_schemes: &'static [&'static str],
    /// The widest a picture is shown, in CSS pixels: what a `srcset` or
    /// `<picture>` source is chosen for, and the viewport width a
    /// `<source media>` is matched against. 800 by default.
    pub picture_width: u32,
    /// Device pixels per CSS pixel, for choosing a `srcset` candidate: 2 by
    /// default, so pictures stay sharp on a high-density screen.
    pub picture_scale: f32,
    /// The most bytes of drawings in the page (`<svg>`) kept as markup for
    /// the embedder to draw ([`ImageSrc::Svg`]), in a page that isn't
    /// untrusted. None by default: a drawing is then shown as its label.
    pub inline_svg: usize,
}

/// Whose content a document is, which decides what normalizing keeps and the
/// limits it stays within. The embedder chooses it from where the HTML came
/// from, never from the HTML.
///
/// A first-party page comes with the code that shows it (an app's help, the
/// system's docs), so what it may do is bounded by what that code can do
/// anyway: features that reach outside the page (opening apps and settings,
/// sending commands to the app) are for the embedder to grant. Everything
/// else, mail and feed items above all, is untrusted: today's whitelist and
/// limits.
///
/// A web page is untrusted content that has the whole view to itself, as in a
/// browser. It's laid out with the CSS a first-party page gets, and gets
/// nothing else of it: the limits are the untrusted ones but for more width
/// bands, and it has no
/// commands, forms, dialogs, host elements, `:hover` styles or links in the
/// embedder's schemes.
///
/// A first-party page can hold untrusted content (an app store listing's
/// description, say) in an element with the `data-untrusted` attribute: that
/// subtree is normalized as untrusted, its nodes are marked
/// ([`Node::untrusted`]), and `<style>` elements in it are ignored, so it
/// can't restyle the page around it. Untrusted content can't mark anything
/// first-party: in an untrusted document the attribute means nothing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub enum Profile {
    /// Mail, feed items, and anything else not first-party.
    #[default]
    Untrusted,
    /// An app's or the system's own page, shown by the code that comes with it.
    FirstParty,
    /// A page from the web, shown as a page of its own.
    Web,
}

impl Profile {
    /// Whether its pages are laid out with flexbox, grid, positioning and the
    /// rest of what [`Style::first_party_only`] names.
    pub(crate) fn page_styles(self) -> bool {
        self != Profile::Untrusted
    }

    #[cfg(feature = "serde")]
    fn is_untrusted(&self) -> bool {
        *self == Profile::Untrusted
    }
}

impl Limits {
    /// The limits for a document of `profile`.
    pub fn of(profile: Profile) -> Limits {
        match profile {
            Profile::Untrusted => Limits::default(),
            // Web pages change with the width in more places than mail does:
            // Hacker News in 12.
            Profile::Web => Limits { bands: 16, ..Limits::default() },
            // Bigger documents, as docs can be long references. Not deeper and
            // no more bands: those bound layout's recursion and its work per
            // resize whatever the content.
            Profile::FirstParty => Limits {
                nodes: 50_000,
                cells: 20_000,
                text_bytes: 2 * 1024 * 1024,
                links: 5_000,
                styles: 8_000,
                ..Limits::default()
            },
        }
    }
}

impl Default for Limits {
    fn default() -> Limits {
        Limits {
            nodes: 20_000,
            depth: 64,
            cells: 10_000,
            span: 100,
            text_bytes: 512 * 1024,
            links: 2_000,
            styles: 4_000,
            bands: 4,
            link_schemes: &[],
            image_schemes: &[],
            picture_width: 800,
            picture_scale: 2.0,
            inline_svg: 0,
        }
    }
}

/// A normalized document: its nodes, the styles they use, and their links.
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub struct Doc {
    /// The format's version: [`VERSION`] when it was made.
    pub version: u32,
    /// Whose content this is: see [`Profile`]. Only a first-party tree says
    /// so, so untrusted trees are as they were before profiles. A receiver
    /// takes a first-party tree as one only from an embedder that asked for
    /// it ([`Doc::demote`]).
    #[cfg_attr(feature = "serde", serde(default, skip_serializing_if = "Profile::is_untrusted"))]
    pub profile: Profile,
    /// The page's `<title>`, if it has a non-empty one.
    #[cfg_attr(feature = "serde", serde(default, skip_serializing_if = "Option::is_none"))]
    pub title: Option<String>,
    /// The `lang` of the `<html>` element, if it has one.
    pub lang: Option<String>,
    /// Where each width band starts, in CSS pixels, ascending; the first is 0.
    /// Band `i` covers widths from `bands[i]` up to the next band's start.
    pub bands: Vec<u32>,
    /// The distinct computed styles, which style sets point into.
    pub styles: Vec<Style>,
    /// Style sets: for each band, an index into `styles`.
    pub sets: Vec<Vec<u16>>,
    /// The nodes, the root first; a node's children come after it.
    pub nodes: Vec<Node>,
    /// The distinct link targets, which [`Node::link`] points into.
    pub links: Vec<String>,
    /// First-party pages' buttons' custom commands (`command="--copy"`), by
    /// button, in node order: choosing one sends its command to the app.
    /// Ignored outside first-party content. Kept apart from the nodes, so
    /// pages without any (every untrusted one) pay nothing for them.
    #[cfg_attr(feature = "serde", serde(default, skip_serializing_if = "Vec::is_empty"))]
    pub commands: Vec<(NodeId, Command)>,
    /// First-party pages' `:hover` and `:focus` styles: what changes with
    /// the pointer over an element, or with it focused, in node order. See
    /// [`Doc::set_state`].
    #[cfg_attr(feature = "serde", serde(default, skip_serializing_if = "Vec::is_empty"))]
    pub states: Vec<StateStyle>,
    /// Something was left out to stay within the limits.
    pub truncated: bool,
    /// Where the host shows the page: the top of what's in view and its
    /// height, in CSS pixels from the page's top. An open modal dialog or
    /// popover is laid out in the middle of it (see [`Doc::run_command`]).
    /// The host sets it on its copy before laying the page out.
    #[cfg_attr(feature = "serde", serde(default, skip_serializing_if = "Option::is_none"))]
    pub viewport: Option<[f32; 2]>,
    /// A first-party page's host elements (`data-host="NAME"`), in node
    /// order: boxes the page lays out like any other, which its host may
    /// draw a widget of its own in (an Install button, a rating). What's
    /// inside one is its fallback. Untrusted pages have none.
    #[cfg_attr(feature = "serde", serde(default, skip_serializing_if = "Vec::is_empty"))]
    pub hosts: Vec<Host>,
    /// The hosts the embedder draws its own widgets in, sorted: their
    /// fallback still sizes their boxes, but isn't drawn and has no links.
    /// The host sets it on its copy ([`Doc::set_hosted`]) before laying the
    /// page out.
    #[cfg_attr(feature = "serde", serde(default, skip_serializing_if = "Vec::is_empty"))]
    pub hosted: Vec<NodeId>,
    /// The page's forms, in node order. A first-party page's
    /// (`<form action="--name">`) are sent to the app, never to an address;
    /// a web page's ([`Profile::Web`]) name the `http:` or `https:` address
    /// they'd be sent to, for the embedder to send or not. Untrusted pages
    /// have none.
    #[cfg_attr(feature = "serde", serde(default, skip_serializing_if = "Vec::is_empty"))]
    pub forms: Vec<Form>,
    /// Their controls, in node order. Each but a first-party page's submit
    /// button is a host element ([`Doc::hosts`]) named for its kind, for the
    /// embedder to draw as a native widget; what's here is how the markup
    /// starts it.
    #[cfg_attr(feature = "serde", serde(default, skip_serializing_if = "Vec::is_empty"))]
    pub controls: Vec<Control>,
}

/// How a web page's form is sent (its `method`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize), serde(rename_all = "snake_case"))]
pub enum FormMethod {
    /// Its values go in the address's query.
    #[default]
    Get,
    /// Its values go in the request's body.
    Post,
}

#[cfg(feature = "serde")]
impl FormMethod {
    fn is_get(&self) -> bool {
        *self == FormMethod::Get
    }
}

/// A form (see [`Doc::forms`]).
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub struct Form {
    /// The `<form>` element.
    pub node: NodeId,
    /// Its `action`. In a first-party page, a custom command (`--save`),
    /// which its submit buttons send. In a web page, the absolute `http:` or
    /// `https:` address it's sent to: the page's own when it names none.
    pub action: String,
    /// How a web page's form is sent.
    #[cfg_attr(feature = "serde", serde(default, skip_serializing_if = "FormMethod::is_get"))]
    pub method: FormMethod,
    /// Its hidden inputs' names and values, which have no box.
    #[cfg_attr(feature = "serde", serde(default, skip_serializing_if = "Vec::is_empty"))]
    pub hidden: Vec<(String, String)>,
}

/// What kind of control a form's element is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize), serde(rename_all = "snake_case"))]
pub enum ControlKind {
    /// `<input type="text">` (and a missing type).
    Text,
    /// `<input type="search">`.
    Search,
    /// `<input type="email">`.
    Email,
    /// `<input type="number">`.
    Number,
    /// `<input type="checkbox">`.
    Checkbox,
    /// `<input type="radio">`.
    Radio,
    /// `<textarea>`.
    TextArea,
    /// `<select>`.
    Select,
    /// A first-party page's `<button>` that sends its form: not a host,
    /// drawn by the page.
    Submit,
    /// A web page's submit button (`<button>`, `<input type="submit">`): a
    /// host, drawn by the embedder, which sends the form when it's chosen.
    /// Its [`Control::placeholder`] is what it says.
    Button,
}

impl ControlKind {
    /// Its host's name ([`Host::name`]), for all but [`ControlKind::Submit`].
    pub fn host_name(self) -> Option<&'static str> {
        Some(match self {
            ControlKind::Text => "text",
            ControlKind::Search => "search",
            ControlKind::Email => "email",
            ControlKind::Number => "number",
            ControlKind::Checkbox => "checkbox",
            ControlKind::Radio => "radio",
            ControlKind::TextArea => "textarea",
            ControlKind::Select => "select",
            ControlKind::Button => "submit",
            ControlKind::Submit => return None,
        })
    }
}

/// A form's control (see [`Doc::controls`]), as its markup starts it.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub struct Control {
    /// The element.
    pub node: NodeId,
    /// Its form's element ([`Form::node`]).
    pub form: NodeId,
    /// What kind it is.
    pub kind: ControlKind,
    /// What it's sent as (`name`); one without isn't sent.
    #[cfg_attr(feature = "serde", serde(default))]
    pub name: String,
    /// A text field's text, or what a checked box or radio sends (`on` if
    /// the markup gives none).
    #[cfg_attr(feature = "serde", serde(default))]
    pub value: String,
    /// A checkbox or radio that starts checked.
    #[cfg_attr(feature = "serde", serde(default))]
    pub checked: bool,
    /// A text field's `placeholder`, or what a [`ControlKind::Button`] says.
    #[cfg_attr(feature = "serde", serde(default, skip_serializing_if = "Option::is_none"))]
    pub placeholder: Option<String>,
    /// A select's options.
    #[cfg_attr(feature = "serde", serde(default, skip_serializing_if = "Vec::is_empty"))]
    pub options: Vec<SelectOption>,
    /// A select that takes more than one.
    #[cfg_attr(feature = "serde", serde(default))]
    pub multiple: bool,
}

/// One of a select's choices.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub struct SelectOption {
    /// What it sends.
    pub value: String,
    /// What it shows.
    pub label: String,
    /// Whether it starts chosen.
    pub selected: bool,
}

impl Form {
    /// The longest address a web page's form may name, in bytes.
    pub const MAX_ACTION: usize = 2048;
}

impl Control {
    /// The longest name, value, label or placeholder kept, in bytes.
    pub const MAX_TEXT: usize = 4096;
    /// The most options a select keeps, and hidden inputs a form keeps.
    pub const MAX_OPTIONS: usize = 256;

    /// What the form sends for it as the markup starts it: its name and
    /// each value (none for an unchecked box, one per selected option).
    pub fn initial(&self) -> Vec<(&str, &str)> {
        if self.name.is_empty() {
            return Vec::new();
        }
        match self.kind {
            // A submit button is sent only when it's the one chosen.
            ControlKind::Submit | ControlKind::Button => Vec::new(),
            ControlKind::Checkbox | ControlKind::Radio if !self.checked => Vec::new(),
            ControlKind::Select => {
                let mut chosen: Vec<&SelectOption> = self.options.iter().filter(|o| o.selected).collect();
                if chosen.is_empty() && !self.multiple {
                    chosen.extend(self.options.first());
                }
                chosen.into_iter().map(|o| (self.name.as_str(), o.value.as_str())).collect()
            }
            _ => vec![(self.name.as_str(), self.value.as_str())],
        }
    }
}

/// An element a first-party page leaves for its host to draw
/// (`data-host="NAME"`): see [`Doc::hosts`].
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub struct Host {
    /// The element.
    pub node: NodeId,
    /// What the host calls it: ASCII letters, digits and `-`, at most
    /// [`Host::MAX`] bytes.
    pub name: String,
}

impl Host {
    /// The longest name.
    pub const MAX: usize = 64;

    /// `name`, trimmed, if it's a host's name.
    pub fn name(name: &str) -> Option<&str> {
        let name = name.trim();
        let good = !name.is_empty()
            && name.len() <= Host::MAX
            && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
        good.then_some(name)
    }
}

/// A state an element can be in that a first-party page styles.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub enum State {
    /// The pointer is over it (`:hover`), or over something in it.
    Hover,
    /// It has the keyboard's focus (`:focus`).
    Focus,
}

/// How a first-party page looks with one element in a [`State`]: with
/// the pointer over `node` (and so over the elements it's in), or with
/// `node` focused. Only paint changes (colours, backgrounds, borders'
/// colours, shadows, opacity, text decoration), never where anything is.
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub struct StateStyle {
    /// The element in the state.
    pub node: NodeId,
    /// Where its subtree ends: the first node after it.
    pub end: NodeId,
    /// Which state.
    pub state: State,
    /// Each node that looks different, in node order and all in the
    /// subtree: its style set, and its set in this state.
    pub changes: Vec<(NodeId, u16, u16)>,
}

/// A node's index in [`Doc::nodes`].
pub type NodeId = u32;

impl Kind {
    #[cfg(feature = "serde")]
    fn is_element(&self) -> bool {
        *self == Kind::Element
    }
}

impl Role {
    #[cfg(feature = "serde")]
    fn is_generic(&self) -> bool {
        *self == Role::Generic
    }
}

/// One node of the tree.
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub struct Node {
    /// What sort of node it is.
    #[cfg_attr(feature = "serde", serde(default, skip_serializing_if = "Kind::is_element"))]
    pub kind: Kind,
    /// What it is to the accessibility tree.
    #[cfg_attr(feature = "serde", serde(default, skip_serializing_if = "Role::is_generic"))]
    pub role: Role,
    /// Index into [`Doc::sets`].
    pub style: u16,
    /// Its children, in order: each comes after it in [`Doc::nodes`].
    #[cfg_attr(feature = "serde", serde(default, skip_serializing_if = "Vec::is_empty"))]
    pub children: Vec<NodeId>,
    /// Index into [`Doc::links`], on the element that is the link.
    #[cfg_attr(feature = "serde", serde(default, skip_serializing_if = "Option::is_none"))]
    pub link: Option<u32>,
    /// The `id` (or old `<a name>`) that `#fragment` links go to.
    #[cfg_attr(feature = "serde", serde(default, skip_serializing_if = "Option::is_none"))]
    pub anchor: Option<String>,
    /// The accessible name, when the markup gives one (`aria-label`,
    /// `aria-labelledby`); otherwise it comes from the content.
    #[cfg_attr(feature = "serde", serde(default, skip_serializing_if = "Option::is_none"))]
    pub label: Option<String>,
    /// `title`: shown as a tooltip, and the accessible description.
    #[cfg_attr(feature = "serde", serde(default, skip_serializing_if = "Option::is_none"))]
    pub title: Option<String>,
    /// Kept out of the accessibility tree (`aria-hidden`, decorative images).
    #[cfg_attr(feature = "serde", serde(default, skip_serializing_if = "std::ops::Not::not"))]
    pub a11y_hidden: bool,
    /// In a first-party document, part of untrusted content in it
    /// (`data-untrusted`): it gets only what an untrusted document would.
    /// Every node of such a subtree is marked, so whoever handles a node
    /// needn't look at its ancestors. Never set in an untrusted document,
    /// where everything is untrusted.
    #[cfg_attr(feature = "serde", serde(default, skip_serializing_if = "std::ops::Not::not"))]
    pub untrusted: bool,
}

/// A button's invoker command, as `<button command="--name" commandfor="id">`
/// gives it: only custom ones (starting `--`), which are the app's to carry
/// out, such as Help's `--copy`.
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub struct Command {
    /// The command, with its `--`.
    pub name: String,
    /// The `id` of the element it's for (`commandfor`), if any.
    #[cfg_attr(feature = "serde", serde(default, skip_serializing_if = "Option::is_none"))]
    pub target: Option<String>,
}

impl Command {
    /// The longest name a command may have, its `--` included.
    pub const MAX: usize = 64;

    /// The commands the renderer carries out itself, on a `<dialog>` or a
    /// `popover` (see [`Doc::run_command`]); any other is `--` and a name,
    /// for the app.
    pub const BUILT_IN: [&'static str; 6] =
        ["show-modal", "close", "request-close", "toggle-popover", "show-popover", "hide-popover"];

    /// A command named `name` for the element with id `target`: `None` unless
    /// `name` is one of [`Command::BUILT_IN`] (in any case) or `--` then
    /// letters, digits and hyphens.
    pub fn new(name: &str, target: Option<&str>) -> Option<Command> {
        let name = name.trim();
        let target = target.map(str::trim).filter(|t| !t.is_empty() && t.len() <= Command::MAX);
        if let Some(b) = Command::BUILT_IN.iter().find(|b| b.eq_ignore_ascii_case(name)) {
            return Some(Command { name: b.to_string(), target: target.map(str::to_string) });
        }
        let rest = name.strip_prefix("--")?;
        let good = !rest.is_empty()
            && name.len() <= Command::MAX
            && rest.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
        good.then(|| Command { name: name.to_string(), target: target.map(str::to_string) })
    }

    /// Whether the renderer carries it out itself, rather than the app.
    pub fn is_built_in(&self) -> bool {
        !self.name.starts_with("--")
    }
}

/// What sort of node a [`Node`] is.
#[derive(Clone, Debug, Default, PartialEq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub enum Kind {
    /// An element that holds its children.
    #[default]
    Element,
    /// Text with its whitespace already collapsed as its style says.
    Text(String),
    /// A line break (`<br>`).
    Break,
    /// A picture (`<img>`, or a parent's background picture).
    Image(Image),
    /// A table cell (`<td>` or `<th>`).
    Cell {
        /// How many columns it spans, at least 1.
        colspan: u16,
        /// How many rows it spans, at least 1.
        rowspan: u16,
    },
    /// A table column (`<col>` or `<colgroup>`).
    Column {
        /// How many columns it stands for, at least 1.
        span: u16,
    },
    /// A `<details>` element.
    Details {
        /// Whether it is open (the `open` attribute).
        open: bool,
    },
    /// A `<dialog>`, in a first-party page's own content.
    Dialog {
        /// Whether it is open (the `open` attribute, or a command).
        open: bool,
        /// Opened as a modal (`show-modal`): drawn over the page, which it
        /// makes inert, in the middle of the view.
        modal: bool,
    },
    /// An element with the `popover` attribute, in a first-party page's own
    /// content: hidden until a command shows it, then drawn over the page in
    /// the middle of the view.
    Popover {
        /// Whether it is shown.
        open: bool,
        /// `popover="manual"`: a click elsewhere doesn't close it, and showing
        /// another doesn't either.
        manual: bool,
    },
    /// Content that isn't shown (a video, a frame): a box with this label.
    Placeholder(String),
}

/// A picture: where it comes from and its size as the markup gives it.
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub struct Image {
    /// Where the picture comes from.
    pub src: ImageSrc,
    /// Its `alt` text, or empty.
    pub alt: String,
    /// Its `width` attribute, in CSS pixels, if it has one.
    pub width: Option<u32>,
    /// Its `height` attribute, in CSS pixels, if it has one.
    pub height: Option<u32>,
    /// Its parent's `background-image`: not laid out itself, but drawn
    /// behind its parent's content. Fetched as any picture is.
    #[cfg_attr(feature = "serde", serde(default, skip_serializing_if = "std::ops::Not::not"))]
    pub background: bool,
}

/// Where a picture comes from.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub enum ImageSrc {
    /// An attachment of the message, by Content-ID.
    Cid(String),
    /// Fetched only when the user allows it.
    Remote(String),
    /// Decoded bytes' MIME type and the base64 that follows it in the URL.
    Data {
        /// The MIME type: `image/png`, `image/jpeg`, `image/jpg` or `image/gif`.
        mime: String,
        /// The picture's bytes, base64-encoded.
        base64: String,
    },
    /// A path relative to the document (help pages).
    Relative(String),
    /// A drawing in the page, as an SVG document for the embedder to draw
    /// (see [`Limits::inline_svg`]). simplehtml draws none itself: an
    /// embedder that doesn't either shows the picture's label.
    Svg(String),
    /// No source, or one that isn't kept: nothing to fetch.
    None,
}

/// What a node is, for the accessibility tree.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub enum Role {
    /// No role of its own: read as its contents.
    #[default]
    Generic,
    /// A box its element's styles made (`::before` or `::after`), not one
    /// in the page: read as its text.
    Generated,
    /// The whole document (the root).
    Document,
    /// A paragraph (`<p>`).
    Paragraph,
    /// A heading, with its level, 1 to 6.
    Heading(u8),
    /// A link.
    Link,
    /// A list (`<ul>`, `<ol>`, `<dl>`).
    List,
    /// A list item.
    ListItem,
    /// A term in a description list (`<dt>`).
    Term,
    /// A term's description (`<dd>`).
    Definition,
    /// A table of data, with headers.
    Table,
    /// A table used only to place things: read as its contents.
    LayoutTable,
    /// A table row.
    Row,
    /// A table cell.
    Cell,
    /// A column's header cell (`<th>`).
    ColumnHeader,
    /// A row's header cell (`<th scope=row>`).
    RowHeader,
    /// A table's caption.
    Caption,
    /// A picture.
    Image,
    /// A quotation (`<blockquote>`).
    Blockquote,
    /// Code (`<pre>`, `<code>`, `<kbd>`, `<samp>`).
    Code,
    /// A rule between parts (`<hr>`).
    Separator,
    /// Links for getting around (`<nav>`).
    Navigation,
    /// The main content (`<main>`).
    Main,
    /// An article (`<article>`).
    Article,
    /// A page header (`<header>`).
    Banner,
    /// A page footer (`<footer>`).
    ContentInfo,
    /// Content beside the main content (`<aside>`).
    Complementary,
    /// A labelled section.
    Region,
    /// A figure (`<figure>`).
    Figure,
    /// A group of things (`<details>`).
    Group,
    /// A dialog (`<dialog>`), in a first-party page.
    Dialog,
    /// A button (`<summary>`, a first-party `<button>`).
    Button,
    /// Emphasis (`<em>`).
    Emphasis,
    /// Strong importance (`<strong>`).
    Strong,
    /// Deleted text (`<del>`, `<s>`).
    Deletion,
    /// Inserted text (`<ins>`).
    Insertion,
    /// A subscript (`<sub>`).
    Subscript,
    /// A superscript (`<sup>`).
    Superscript,
    /// Highlighted text (`<mark>`).
    Mark,
    /// Only layout: not in the accessibility tree, its children are.
    Presentation,
    /// A run of text.
    Text,
}

impl Doc {
    /// The address of link `link` (a [`crate::layout::LinkArea`]'s), or
    /// `None` for a summary's or a command button's, which have none.
    pub fn href(&self, link: u32) -> Option<&str> {
        self.links.get(link as usize).map(String::as_str)
    }

    /// This document with its text `scale` times its size, and its boxes
    /// and pictures as they are: unlike a zoom, it suits an email of a fixed
    /// width, which is already shown as big as fits.
    pub fn with_text_scale(&self, scale: f32) -> Doc {
        let mut doc = self.clone();
        for s in &mut doc.styles {
            s.font_size *= scale;
            if let crate::style::LineHeight::Px(h) = &mut s.line_height {
                *h *= scale;
            }
        }
        doc
    }

    /// The style `node` has at `band`.
    pub fn style(&self, node: NodeId, band: usize) -> &Style {
        let set = &self.sets[self.nodes[node as usize].style as usize];
        &self.styles[set[band.min(set.len() - 1)] as usize]
    }

    /// The band a view `width` CSS pixels wide uses.
    pub fn band(&self, width: f32) -> usize {
        self.bands.iter().rposition(|&start| width >= start as f32).unwrap_or(0)
    }

    /// Takes the tree as untrusted, as a receiver does with a first-party
    /// tree from an embedder that didn't ask for one: what made it can't
    /// choose its own profile.
    pub fn demote(&mut self) {
        self.set_state(None, None);
        self.states.clear();
        self.profile = Profile::Untrusted;
        self.hosts.clear();
        self.hosted.clear();
        self.forms.clear();
        self.controls.clear();
        for n in &mut self.nodes {
            n.untrusted = false;
        }
        // A web page may have more bands: the widest are laid out as the last kept.
        let most = Limits::of(Profile::Untrusted).bands;
        self.bands.truncate(most);
        for set in &mut self.sets {
            set.truncate(most);
        }
        // And what only first-party pages get: flexbox lays out as blocks.
        for s in &mut self.styles {
            s.untrusted();
        }
    }

    /// Shows the page with the pointer over `hover` (and the elements it's
    /// in) and the keyboard's focus on `focus`, as its `:hover` and `:focus`
    /// rules say; `None` for neither. Only nodes' style sets change, and
    /// only in what they paint, so a layout kept from before (with its
    /// [`crate::layout::Intrinsics`]) needs no measuring again. Where a node
    /// looks different both hovered and focused, the focus wins.
    pub fn set_state(&mut self, hover: Option<NodeId>, focus: Option<NodeId>) {
        for s in &self.states {
            for &(n, base, _) in &s.changes {
                self.nodes[n as usize].style = base;
            }
        }
        for s in &self.states {
            let on = match s.state {
                State::Hover => hover.is_some_and(|h| s.node <= h && h < s.end),
                State::Focus => focus == Some(s.node),
            };
            // Outer elements first, so those in them win.
            if on && s.state == State::Hover {
                for &(n, _, set) in &s.changes {
                    self.nodes[n as usize].style = set;
                }
            }
        }
        for s in self.states.iter().filter(|s| s.state == State::Focus && focus == Some(s.node)) {
            for &(n, _, set) in &s.changes {
                self.nodes[n as usize].style = set;
            }
        }
    }

    /// The innermost element whose `:hover` styles apply with the pointer
    /// over `node`, if any: the page looks the same for every node with the
    /// same one, so a host needs to lay it out again only when this changes.
    pub fn hover_target(&self, node: NodeId) -> Option<NodeId> {
        self.states
            .iter()
            .rev()
            .find(|s| s.state == State::Hover && s.node <= node && node < s.end)
            .map(|s| s.node)
    }

    /// Whether the page styles `node` focused.
    pub fn styles_focus(&self, node: NodeId) -> bool {
        self.states.iter().any(|s| s.state == State::Focus && s.node == node)
    }

    /// Carries out button `button`'s built-in command, as choosing it does:
    /// `show-modal` opens the `<dialog>` it's for as a modal, `close` (or
    /// `request-close`) closes it, and `toggle-popover`, `show-popover` and
    /// `hide-popover` show or hide the popover it's for. Showing a popover
    /// hides the other shown ones that aren't `manual`. Whether anything
    /// changed: if so, lay the page out again. A custom (`--`) command, or
    /// one for an element of the wrong kind, changes nothing.
    pub fn run_command(&mut self, button: NodeId) -> bool {
        let Some(c) = self.command(button).filter(|c| c.is_built_in()).cloned() else { return false };
        // A command without a target is for the dialog the button is in,
        // as `close` in a dialog's own button is.
        let target = match &c.target {
            Some(t) => self.nodes.iter().position(|n| n.anchor.as_deref() == Some(t.as_str())),
            None => self.ancestors(button).find(|&a| matches!(self.nodes[a].kind, Kind::Dialog { .. })),
        };
        let Some(t) = target else { return false };
        match (c.name.as_str(), self.nodes[t].kind.clone()) {
            ("show-modal", Kind::Dialog { open: false, .. }) => {
                self.nodes[t].kind = Kind::Dialog { open: true, modal: true };
                true
            }
            ("close" | "request-close", Kind::Dialog { open: true, .. }) => {
                self.nodes[t].kind = Kind::Dialog { open: false, modal: false };
                true
            }
            ("toggle-popover", Kind::Popover { open, manual }) => self.show_popover(t, !open, manual),
            ("show-popover", Kind::Popover { open: false, manual }) => self.show_popover(t, true, manual),
            ("hide-popover", Kind::Popover { open: true, manual }) => self.show_popover(t, false, manual),
            _ => false,
        }
    }

    fn show_popover(&mut self, t: usize, open: bool, manual: bool) -> bool {
        if open && !manual {
            // Showing one hides the others, but not one it's inside.
            let around: Vec<usize> = self.ancestors(t as NodeId).collect();
            for (i, n) in self.nodes.iter_mut().enumerate() {
                if i != t
                    && !around.contains(&i)
                    && matches!(n.kind, Kind::Popover { open: true, manual: false })
                {
                    n.kind = Kind::Popover { open: false, manual: false };
                }
            }
        }
        self.nodes[t].kind = Kind::Popover { open, manual };
        true
    }

    /// Node `id`'s ancestors, nearest first.
    fn ancestors(&self, id: NodeId) -> impl Iterator<Item = usize> + '_ {
        let mut parents = vec![usize::MAX; self.nodes.len()];
        for (i, n) in self.nodes.iter().enumerate() {
            for &c in &n.children {
                if let Some(p) = parents.get_mut(c as usize) {
                    *p = i;
                }
            }
        }
        std::iter::successors(parents.get(id as usize).copied().filter(|&p| p != usize::MAX), move |&p| {
            parents.get(p).copied().filter(|&p| p != usize::MAX)
        })
    }

    /// Closes what's on top, as Escape does: the shown popovers that aren't
    /// `manual`, or else the last modal dialog open. Whether anything changed.
    pub fn dismiss(&mut self) -> bool {
        if self.hide_popovers() {
            return true;
        }
        let last =
            self.nodes.iter().rposition(|n| matches!(n.kind, Kind::Dialog { open: true, modal: true }));
        if let Some(i) = last {
            self.nodes[i].kind = Kind::Dialog { open: false, modal: false };
        }
        last.is_some()
    }

    /// Hides the shown popovers that aren't `manual`, as a click outside
    /// them does. Whether any was shown.
    pub fn hide_popovers(&mut self) -> bool {
        let mut any = false;
        for n in &mut self.nodes {
            if matches!(n.kind, Kind::Popover { open: true, manual: false }) {
                n.kind = Kind::Popover { open: false, manual: false };
                any = true;
            }
        }
        any
    }

    /// Form `id` ([`Self::forms`]), if it's one.
    pub fn form(&self, id: NodeId) -> Option<&Form> {
        let i = self.forms.binary_search_by_key(&id, |f| f.node).ok()?;
        Some(&self.forms[i])
    }

    /// Control `id` ([`Self::controls`]), if it's one.
    pub fn control(&self, id: NodeId) -> Option<&Control> {
        let i = self.controls.binary_search_by_key(&id, |c| c.node).ok()?;
        Some(&self.controls[i])
    }

    /// What form `form` sends as the markup starts it: its hidden inputs,
    /// then each control's [`Control::initial`] values, in page order.
    pub fn form_values(&self, form: NodeId) -> Vec<(&str, &str)> {
        let Some(f) = self.form(form) else { return Vec::new() };
        let mut out: Vec<(&str, &str)> = f.hidden.iter().map(|(n, v)| (n.as_str(), v.as_str())).collect();
        for c in self.controls.iter().filter(|c| c.form == form) {
            out.extend(c.initial());
        }
        out
    }

    /// What host element `id` is called, if it's one ([`Self::hosts`]).
    pub fn host(&self, id: NodeId) -> Option<&str> {
        let i = self.hosts.binary_search_by_key(&id, |h| h.node).ok()?;
        Some(&self.hosts[i].name)
    }

    /// Whether the embedder draws host `id` itself ([`Self::hosted`]).
    pub fn is_hosted(&self, id: NodeId) -> bool {
        self.hosted.binary_search(&id).is_ok()
    }

    /// Says which hosts the embedder draws its own widgets in: those of
    /// `nodes` that are hosts. The page must be laid out again.
    pub fn set_hosted(&mut self, nodes: impl IntoIterator<Item = NodeId>) {
        let mut hosted: Vec<NodeId> = nodes.into_iter().filter(|&n| self.host(n).is_some()).collect();
        hosted.sort_unstable();
        hosted.dedup();
        self.hosted = hosted;
    }

    /// Button `id`'s command, if it has one.
    pub fn command(&self, id: NodeId) -> Option<&Command> {
        let i = self.commands.binary_search_by_key(&id, |c| c.0).ok()?;
        Some(&self.commands[i].1)
    }

    /// [`Self::validate`] for [`Self::forms`] and [`Self::controls`].
    fn validate_forms(&self) -> Result<(), String> {
        let web = self.profile == Profile::Web;
        if self.profile == Profile::Untrusted && !(self.forms.is_empty() && self.controls.is_empty()) {
            return Err("a form in an untrusted page".into());
        }
        let text = |t: &str| t.len() <= Control::MAX_TEXT;
        if !self.forms.windows(2).all(|w| w[0].node < w[1].node) {
            return Err("forms out of order".into());
        }
        for f in &self.forms {
            // A web page's form names an address, and only one does; a
            // first-party page's names a command.
            let good = if web {
                f.action.len() <= Form::MAX_ACTION
                    && (f.action.starts_with("https://") || f.action.starts_with("http://"))
                    && !f.action.bytes().any(|b| b <= b' ' || b == 0x7f)
            } else {
                f.method == FormMethod::Get
                    && Command::new(&f.action, None).is_some_and(|c| !c.is_built_in() && c.name == f.action)
            };
            if f.node as usize >= self.nodes.len() || !good || f.hidden.len() > Control::MAX_OPTIONS {
                return Err(format!("form {:?}", f.action));
            }
            if !f.hidden.iter().all(|(n, v)| text(n) && text(v)) {
                return Err("a hidden input too long".into());
            }
        }
        if !self.controls.windows(2).all(|w| w[0].node < w[1].node) {
            return Err("controls out of order".into());
        }
        for c in &self.controls {
            let Some(form) = self.form(c.form) else { return Err("a control with no form".into()) };
            let fits = (c.node as usize) < self.nodes.len()
                && text(&c.name)
                && text(&c.value)
                && c.placeholder.as_deref().is_none_or(text)
                && c.options.len() <= Control::MAX_OPTIONS
                && c.options.iter().all(|o| text(&o.value) && text(&o.label));
            // Each drawn by its host, named for its kind; a submit button
            // sends its form's action.
            let made = match c.kind.host_name() {
                // A web page's buttons are hosts: it has no commands.
                Some(name) => self.host(c.node) == Some(name) && (web || c.kind != ControlKind::Button),
                None => {
                    !web && self.command(c.node).is_some_and(|m| m.name == form.action && m.target.is_none())
                }
            };
            if !fits || !made {
                return Err(format!("control {:?}", c.kind));
            }
        }
        Ok(())
    }

    /// [`Self::validate`] for [`Self::states`]: only a first-party tree has
    /// them, each points at nodes in the element's subtree and at sets
    /// there are, a node is in one of the two sets, and the two differ only
    /// in paint ([`Style::with_paint_of`]).
    fn validate_states(&self) -> Result<(), String> {
        if self.states.is_empty() {
            return Ok(());
        }
        if self.profile != Profile::FirstParty {
            return Err("states in an untrusted tree".into());
        }
        let len = self.nodes.len();
        let changes: usize = self.states.iter().map(|s| s.changes.len()).sum();
        if changes > 4 * len {
            return Err(format!("{changes} state changes"));
        }
        for s in &self.states {
            if s.node as usize >= len || s.end <= s.node || s.end as usize > len {
                return Err(format!("state of node {} to {}", s.node, s.end));
            }
            for &(n, base, set) in &s.changes {
                if n < s.node
                    || n >= s.end
                    || base as usize >= self.sets.len()
                    || set as usize >= self.sets.len()
                {
                    return Err(format!("state change of node {n}"));
                }
                let now = self.nodes[n as usize].style;
                if now != base
                    && !self.states.iter().any(|o| o.changes.iter().any(|c| c.0 == n && c.2 == now))
                {
                    return Err(format!("node {n} has a style no state gives"));
                }
                for (&b, &v) in self.sets[base as usize].iter().zip(&self.sets[set as usize]) {
                    let (b, v) = (&self.styles[b as usize], &self.styles[v as usize]);
                    if b.with_paint_of(v) != *v {
                        return Err(format!("node {n}'s state style changes more than paint"));
                    }
                }
            }
        }
        Ok(())
    }

    /// Whether node `id` gets first-party features: it's in a first-party
    /// document and not in untrusted content there.
    pub fn first_party(&self, id: NodeId) -> bool {
        self.profile == Profile::FirstParty && self.nodes.get(id as usize).is_some_and(|n| !n.untrusted)
    }

    /// Checks everything layout relies on, for a tree from another process:
    /// that it keeps within `limits`, every index points at something, and
    /// every child comes after its parent and has only that one.
    pub fn validate(&self, limits: &Limits) -> Result<(), String> {
        if self.version != VERSION {
            return Err(format!("version {} isn't {VERSION}", self.version));
        }
        if self.nodes.is_empty() || self.nodes.len() > limits.nodes {
            return Err(format!("{} nodes", self.nodes.len()));
        }
        if self.bands.is_empty() || self.bands.len() > limits.bands || self.bands[0] != 0 {
            return Err("bad bands".into());
        }
        if !self.bands.windows(2).all(|w| w[0] < w[1]) {
            return Err("bands out of order".into());
        }
        if self.styles.is_empty() || self.styles.len() > limits.styles {
            return Err(format!("{} styles", self.styles.len()));
        }
        if !self.commands.windows(2).all(|w| w[0].0 < w[1].0) {
            return Err("commands out of order".into());
        }
        // An untrusted page has none; a web page's are its forms' controls.
        let allowed = match self.profile {
            Profile::FirstParty => true,
            Profile::Web => self.hosts.iter().all(|h| self.control(h.node).is_some()),
            Profile::Untrusted => self.hosts.is_empty(),
        };
        if !allowed {
            return Err("hosts in an untrusted page".into());
        }
        if !self.hosts.windows(2).all(|w| w[0].node < w[1].node) {
            return Err("hosts out of order".into());
        }
        for h in &self.hosts {
            if h.node as usize >= self.nodes.len() || Host::name(&h.name) != Some(h.name.as_str()) {
                return Err(format!("host {:?}", h.name));
            }
        }
        if !self.hosted.windows(2).all(|w| w[0] < w[1]) || self.hosted.iter().any(|&n| self.host(n).is_none())
        {
            return Err("bad hosted list".into());
        }
        self.validate_forms()?;
        for (id, c) in &self.commands {
            if *id as usize >= self.nodes.len()
                || Command::new(&c.name, c.target.as_deref()).as_ref() != Some(c)
            {
                return Err(format!("command {:?}", c.name));
            }
        }
        if self.links.len() > limits.links {
            return Err(format!("{} links", self.links.len()));
        }
        self.validate_states()?;
        for (i, s) in self.styles.iter().enumerate() {
            s.check().map_err(|e| format!("style {i}: {e}"))?;
        }
        for set in &self.sets {
            if set.len() != self.bands.len() || set.iter().any(|&s| s as usize >= self.styles.len()) {
                return Err("bad style set".into());
            }
        }
        let mut parent = vec![u32::MAX; self.nodes.len()];
        let mut depth = vec![0usize; self.nodes.len()];
        let (mut text, mut cells, mut drawings) = (0usize, 0usize, 0usize);
        for (i, n) in self.nodes.iter().enumerate() {
            if i > 0 && parent[i] == u32::MAX {
                return Err(format!("node {i} has no parent"));
            }
            if n.style as usize >= self.sets.len() {
                return Err(format!("node {i}'s style"));
            }
            if n.link.is_some_and(|l| l as usize >= self.links.len()) {
                return Err(format!("node {i}'s link"));
            }
            // Only first-party content and web pages are laid out with these.
            if (!self.profile.page_styles() || n.untrusted)
                && self.sets.get(n.style as usize).is_some_and(|set| {
                    set.iter().any(|&s| self.styles.get(s as usize).is_some_and(|s| s.first_party_only()))
                })
            {
                return Err(format!("node {i}'s first-party style in untrusted content"));
            }
            // Untrusted content is a whole subtree: nothing in it is first-party.
            if n.untrusted
                && n.children.iter().any(|&c| self.nodes.get(c as usize).is_some_and(|c| !c.untrusted))
            {
                return Err(format!("node {i}'s untrusted content"));
            }
            match &n.kind {
                Kind::Text(t) | Kind::Placeholder(t) => text += t.len(),
                Kind::Image(Image { src: ImageSrc::Svg(markup), .. }) => drawings += markup.len(),
                Kind::Cell { colspan, rowspan } => {
                    cells += 1;
                    if *colspan == 0 || *rowspan == 0 || *colspan > limits.span || *rowspan > limits.span {
                        return Err(format!("node {i}'s span"));
                    }
                }
                Kind::Column { span } if *span == 0 || *span > limits.span => {
                    return Err(format!("node {i}'s span"));
                }
                _ => {}
            }
            if depth[i] > limits.depth {
                return Err("too deep".into());
            }
            for &c in &n.children {
                let c = c as usize;
                if c <= i || c >= self.nodes.len() || parent[c] != u32::MAX {
                    return Err(format!("node {i}'s child {c}"));
                }
                parent[c] = i as u32;
                depth[c] = depth[i] + 1;
            }
        }
        if text > limits.text_bytes || cells > limits.cells || drawings > limits.inline_svg {
            return Err("too much content".into());
        }
        Ok(())
    }

    /// The tree as indented text, one node a line, for tests and debugging:
    /// role, kind, and the style properties that differ from the parent's.
    pub fn dump(&self, band: usize) -> String {
        let mut out = String::new();
        self.dump_node(0, band, &Style::default(), false, 0, &mut out);
        // A first-party page's states: what each changes, in this band.
        for st in &self.states {
            out.push_str(&format!("{:?} on node {}:\n", st.state, st.node));
            for &(n, base, set) in &st.changes {
                let style = |set: u16| {
                    let set = &self.sets[set as usize];
                    &self.styles[set[band.min(set.len() - 1)] as usize]
                };
                out.push_str(&format!("  node {n}{}\n", paint_diff(style(set), style(base))));
            }
        }
        out
    }

    fn dump_node(
        &self,
        id: NodeId,
        band: usize,
        parent: &Style,
        parent_untrusted: bool,
        depth: usize,
        out: &mut String,
    ) {
        let n = &self.nodes[id as usize];
        let s = self.style(id, band);
        out.push_str(&"  ".repeat(depth));
        match &n.kind {
            Kind::Text(t) => out.push_str(&format!("{t:?}")),
            Kind::Break => out.push_str("br"),
            Kind::Image(img) => {
                out.push_str(&format!("img {:?} alt={:?} {:?}x{:?}", img.src, img.alt, img.width, img.height))
            }
            Kind::Cell { colspan, rowspan } => {
                out.push_str(&format!("{:?} cell {colspan}x{rowspan} {:?}", n.role, s.display))
            }
            Kind::Column { span } => out.push_str(&format!("col {span}")),
            Kind::Details { open } => out.push_str(&format!("details open={open}")),
            Kind::Dialog { open, modal } => out.push_str(&format!("dialog open={open} modal={modal}")),
            Kind::Popover { open, manual } => out.push_str(&format!("popover open={open} manual={manual}")),
            Kind::Placeholder(label) => out.push_str(&format!("placeholder {label:?}")),
            Kind::Element => out.push_str(&format!("{:?} {:?}", n.role, s.display)),
        }
        if !matches!(n.kind, Kind::Text(_)) {
            out.push_str(&style_diff(s, parent));
        }
        if let Some(l) = n.link {
            out.push_str(&format!(" -> {}", self.links[l as usize]));
        }
        if let Some(c) = self.command(id) {
            out.push_str(&format!(" command {}", c.name));
            if let Some(t) = &c.target {
                out.push_str(&format!(" for {t}"));
            }
        }
        if let Some(h) = self.host(id) {
            out.push_str(&format!(" host {h}"));
        }
        if let Some(f) = self.form(id) {
            out.push_str(&format!(" form {}", f.action));
            for (n, v) in &f.hidden {
                out.push_str(&format!(" hidden {n}={v:?}"));
            }
        }
        if let Some(c) = self.control(id) {
            out.push_str(&format!(" control {:?} name={:?} value={:?}", c.kind, c.name, c.value));
            if c.checked {
                out.push_str(" checked");
            }
            for o in &c.options {
                out.push_str(&format!(" option {:?}{}", o.value, if o.selected { "*" } else { "" }));
            }
        }
        if let Some(a) = &n.anchor {
            out.push_str(&format!(" #{a}"));
        }
        if let Some(l) = &n.label {
            out.push_str(&format!(" label={l:?}"));
        }
        if n.a11y_hidden {
            out.push_str(" hidden");
        }
        if n.untrusted && !parent_untrusted {
            out.push_str(" untrusted");
        }
        out.push('\n');
        for &c in &n.children {
            self.dump_node(c, band, s, n.untrusted, depth + 1, out);
        }
    }
}

/// The properties worth seeing in a dump, where they differ from the parent's.
/// A colour as `#rrggbb`, and `/alpha` when it isn't opaque.
fn hex(c: crate::Rgba) -> String {
    format!(
        "#{:02x}{:02x}{:02x}{}",
        c.0[0],
        c.0[1],
        c.0[2],
        if c.0[3] == 255 { String::new() } else { format!("/{}", c.0[3]) }
    )
}

/// What `s` paints differently from `base`, for [`Doc::dump`]'s states.
fn paint_diff(s: &Style, base: &Style) -> String {
    let mut parts = Vec::new();
    if s.color != base.color {
        parts.push(format!("color {}", hex(s.color)));
    }
    if s.background != base.background {
        parts.push(format!("bg {}", hex(s.background)));
    }
    let colors = |s: &Style| s.border.map(|b| b.color);
    if colors(s) != colors(base) {
        parts.push(format!("border colors {:?}", colors(s).map(|c| c.map(hex))));
    }
    if s.opacity != base.opacity {
        parts.push(format!("opacity {}", s.opacity));
    }
    if (s.underline, s.line_through, s.overline, s.decoration_color, s.decoration_style)
        != (base.underline, base.line_through, base.overline, base.decoration_color, base.decoration_style)
    {
        parts.push(format!(
            "decoration {}{}{} {:?} {:?}",
            if s.underline { "underline " } else { "" },
            if s.line_through { "line-through " } else { "" },
            if s.overline { "overline" } else { "" },
            s.decoration_color.map(hex),
            s.decoration_style
        ));
    }
    if s.shadows() != base.shadows() {
        parts.push(format!("{} shadows", s.shadows().len()));
    }
    if s.gradient() != base.gradient() {
        parts.push(format!("gradient {:?}", s.gradient().map(|g| g.kind)));
    }
    format!(" {{{}}}", parts.join(", "))
}

fn style_diff(s: &Style, p: &Style) -> String {
    let mut parts = Vec::new();
    if s.color != p.color {
        parts.push(format!("color {}", hex(s.color)));
    }
    if !s.background.is_transparent() {
        parts.push(format!("bg {}", hex(s.background)));
    }
    if s.font_size != p.font_size {
        parts.push(format!("size {}", s.font_size));
    }
    if s.font_weight != p.font_weight {
        parts.push(format!("weight {}", s.font_weight));
    }
    if s.italic != p.italic {
        parts.push(format!("italic {}", s.italic));
    }
    if s.family != p.family {
        parts.push(format!("{:?}", s.family));
    }
    if s.text_align != p.text_align {
        parts.push(format!("align {:?}", s.text_align));
    }
    if s.white_space != p.white_space {
        parts.push(format!("{:?}", s.white_space));
    }
    if s.overflow_wrap != p.overflow_wrap {
        parts.push(format!("wrap {:?}", s.overflow_wrap));
    }
    if s.break_all != p.break_all {
        parts.push(format!("break-all {}", s.break_all));
    }
    if s.float != crate::style::Side::None {
        parts.push(format!("float {:?}", s.float));
    }
    if s.clear != crate::style::Side::None {
        parts.push(format!("clear {:?}", s.clear));
    }
    if s.width != crate::style::Length::Auto {
        parts.push(format!("width {:?}", s.width));
    }
    if s.table_fixed {
        parts.push("table-layout fixed".into());
    }
    if s.border_box {
        parts.push("border-box".into());
    }
    if s.margin != [crate::style::Length::Px(0.0); 4] {
        parts.push(format!("margin {:?}", s.margin));
    }
    if s.padding != [crate::style::Length::Px(0.0); 4] {
        parts.push(format!("padding {:?}", s.padding));
    }
    if s.border.iter().any(|b| b.used_width() > 0.0) {
        parts.push(format!("border {:?}", s.border.map(|b| b.used_width())));
    }
    if s.vertical_align != crate::style::VerticalAlign::Baseline {
        parts.push(format!("valign {:?}", s.vertical_align));
    }
    if s.underline != p.underline {
        parts.push(format!("underline {}", s.underline));
    }
    if s.decoration_color != p.decoration_color {
        parts.push(format!("decoration color {:?}", s.decoration_color.map(|c| c.0)));
    }
    if s.decoration_style != p.decoration_style {
        parts.push(format!("decoration {:?}", s.decoration_style));
    }
    for sh in s.shadows() {
        parts.push(format!(
            "shadow{} {},{} blur {} spread {} {}",
            if sh.inset { " inset" } else { "" },
            sh.x,
            sh.y,
            sh.blur,
            sh.spread,
            sh.color.map_or("currentcolor".into(), hex)
        ));
    }
    if let Some(f) = s.object_fit() {
        parts.push(format!("object fit {f:?}"));
    }
    if let Some(at) = s.extras.as_ref().and_then(|x| x.object_position) {
        parts.push(format!("object position {:?} {:?}", at[0], at[1]));
    }
    if let Some(a) = s.aspect_ratio() {
        parts.push(format!("aspect ratio {}{}", if a.auto { "auto " } else { "" }, a.ratio));
    }
    if let Some(g) = s.grid() {
        parts.push(format!(
            "grid {:?} / {:?}{}",
            g.rows,
            g.columns,
            g.repeat_columns.as_ref().map_or(String::new(), |r| format!(" repeat {:?}", r.tracks))
        ));
    }
    if s.grid_place() != Default::default() {
        parts.push(format!("grid place {:?}", s.grid_place()));
    }
    if let Some(p) = s.position() {
        parts.push(format!("position {p:?}"));
    }
    if s.inset() != [crate::style::Length::Auto; 4] {
        parts.push(format!("inset {:?}", s.inset()));
    }
    if let Some(g) = s.gradient() {
        let stops: Vec<String> = g
            .stops
            .iter()
            .map(|c| match c.at {
                Some(at) => format!("{} {at:?}", hex(c.color)),
                None => hex(c.color),
            })
            .collect();
        parts.push(format!(
            "{}gradient {:?} [{}]",
            if g.repeating { "repeating " } else { "" },
            g.kind,
            stops.join(", ")
        ));
    }
    if parts.is_empty() { String::new() } else { format!(" {{{}}}", parts.join(", ")) }
}
