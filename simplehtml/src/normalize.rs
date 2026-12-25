//! Untrusted HTML to a simple HTML tree.
//!
//! html5ever parses the markup as a browser would, repairing what's broken.
//! Then one walk keeps the elements the renderer supports, drops scripts,
//! forms and embedded content, resolves the cascade (the browser's defaults,
//! legacy attributes such as `bgcolor` and `<font>`, `<style>` rules and
//! `style` attributes) into computed styles, and writes the tree within its
//! [`Limits`]. Nothing here runs, fetches or re-serializes HTML.

use std::borrow::Cow;
use std::collections::HashMap;
use std::hash::Hasher;
use std::rc::Rc;

use rustc_hash::{FxHashMap, FxHashSet, FxHasher};

use html5ever::{LocalName, local_name};

use crate::css::{self, Media, Rule};
use crate::dom::{DOCUMENT, Data, Dom};
use crate::selector::{self, Matcher, Page, PseudoElement, Selector};
use crate::srcset;
use crate::style::{self, Display, Length, Style, TextAlign, WhiteSpace};
use crate::tree::{
    Command, Doc, Image, ImageSrc, Kind, Limits, Node, NodeId, Profile, Role, State, StateStyle, VERSION,
};
use crate::values::{self, Needs, Sizes, Vars};

/// Something normalizing a page left out, for the dropped-feature census.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum Dropped {
    /// A CSS property the renderer doesn't read (`position`).
    Property(String),
    /// A property it reads, with a kind of value it can't use (`display:
    /// flex`, `width: calc()`): see [`style::value_class`].
    Value(String, String),
    /// A value it uses as something simpler (`display: flex`, laid out as a block).
    Approximated(String, String),
    /// A value of a property it doesn't read, counted as well as the property
    /// for `position` and its offsets (see [`style::UNREAD_COUNTED`]), so a
    /// census shows what pages do with them: `position: absolute`, `left:
    /// <off-screen>` (see [`style::unread_value_class`]).
    UnreadValue(String, String),
    /// An element with content that isn't shown, or is shown only as a card
    /// or its label (`form` controls, `iframe`, `svg`).
    Element(String),
}

impl std::fmt::Display for Dropped {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Dropped::Property(p) => write!(f, "property `{p}`"),
            Dropped::Value(p, v) => write!(f, "value `{p}: {v}`"),
            Dropped::Approximated(p, v) => write!(f, "value `{p}: {v}`, approximated"),
            Dropped::UnreadValue(p, v) => write!(f, "value `{p}: {v}`, not read"),
            Dropped::Element(e) => write!(f, "element `{e}`"),
        }
    }
}

/// What a page lost to normalizing: each [`Dropped`] thing, and how many
/// times (declarations are counted for each element they apply to).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Census {
    /// How many times each thing was dropped.
    pub dropped: std::collections::BTreeMap<Dropped, u32>,
}

/// The census as it's taken: what's counted, and each declaration's verdict
/// once worked out.
#[derive(Default)]
struct Counting {
    census: Census,
    verdicts: HashMap<(String, String), Option<Dropped>>,
}

impl Counting {
    fn add(&mut self, d: Dropped) {
        *self.census.dropped.entry(d).or_default() += 1;
    }

    fn declaration(&mut self, name: &str, value: &str) {
        let key = (name.to_string(), value.to_string());
        let d = self
            .verdicts
            .entry(key)
            .or_insert_with(|| match style::verdict(name, value) {
                style::Verdict::Applied => None,
                style::Verdict::UnknownProperty => Some(Dropped::Property(name.to_string())),
                style::Verdict::UnusedValue => {
                    Some(Dropped::Value(name.to_string(), style::value_class(value)))
                }
                style::Verdict::Approximated => {
                    Some(Dropped::Approximated(name.to_string(), style::value_class(value)))
                }
            })
            .clone();
        if let Some(d) = d {
            let unread = matches!(&d, Dropped::Property(_)) && style::UNREAD_COUNTED.contains(&name);
            self.add(d);
            if unread {
                self.add(Dropped::UnreadValue(name.to_string(), style::unread_value_class(name, value)));
            }
        }
    }
}

/// [`normalize_with`], counting what it leaves out: CSS properties it doesn't
/// read, values it can't use, and elements whose content isn't shown. Slower
/// than normalizing alone; for the census tool (`make html-census`), which
/// ranks them over many pages so the renderer's next features follow what
/// real mail loses.
pub fn normalize_census(html: &str, limits: &Limits) -> (Doc, Census) {
    let dom = Dom::parse(html);
    let mut rules = Vec::new();
    collect_sheets(&dom, DOCUMENT, Profile::Untrusted, &mut rules);
    let bands = bands(&dom, &rules, limits.bands);
    let mut b = Builder::new(&dom, rules, bands, limits);
    b.counting = Some(std::cell::RefCell::new(Counting::default()));
    b.build();
    let counting = b.counting.take().expect("set above").into_inner();
    (b.finish(), counting.census)
}

/// Normalizes a document within the default limits.
pub fn normalize(html: &str) -> Doc {
    normalize_with(html, &Limits::default())
}

/// Normalizes a document within `limits`.
pub fn normalize_with(html: &str, limits: &Limits) -> Doc {
    normalize_at(html, None, limits)
}

/// [`normalize_with`] for a page from `base` (an `http:` or `https:` URL, such
/// as a feed's): relative links and image sources resolve against it, as a
/// browser would, so they become web links and remote images. Links to a
/// `#name` in the page stay as they are. A base that isn't an absolute web
/// URL is ignored.
pub fn normalize_at(html: &str, base: Option<&str>, limits: &Limits) -> Doc {
    normalize_inner(html, base, Profile::Untrusted, limits)
}

/// A first-party page (an app's help, the system's docs: see [`Profile`]),
/// within the first-party limits.
pub fn normalize_first_party(html: &str) -> Doc {
    normalize_profile(html, Profile::FirstParty)
}

/// A document of `profile`, within that profile's limits.
pub fn normalize_profile(html: &str, profile: Profile) -> Doc {
    normalize_inner(html, None, profile, &Limits::of(profile))
}

/// A page from the web, at `base`, to show as a page of its own
/// ([`Profile::Web`]): [`normalize_at`], with flexbox, grid and positioning.
pub fn normalize_web(html: &str, base: Option<&str>, limits: &Limits) -> Doc {
    normalize_inner(html, base, Profile::Web, limits)
}

/// A document of `profile`, within `limits`: for a first-party page whose
/// links may use the embedder's own schemes ([`Limits::link_schemes`]).
pub fn normalize_profile_with(html: &str, profile: Profile, limits: &Limits) -> Doc {
    normalize_inner(html, None, profile, limits)
}

fn normalize_inner(html: &str, base: Option<&str>, profile: Profile, limits: &Limits) -> Doc {
    let _span = tracing::info_span!("normalize").entered();
    let dom = tracing::info_span!("normalize.parse").in_scope(|| Dom::parse(html));
    let mut rules = Vec::new();
    let bands = tracing::info_span!("normalize.style_sheets").in_scope(|| {
        collect_sheets(&dom, DOCUMENT, profile, &mut rules);
        bands(&dom, &rules, limits.bands)
    });
    let mut b = Builder::new(&dom, rules, bands, limits);
    b.profile = profile;
    b.states =
        profile == Profile::FirstParty && b.rules.iter().any(|r| r.selectors.iter().any(|s| s.states() != 0));
    b.base = base.and_then(crate::url::Base::parse);
    // The cascade, as each element's computed style, and the tree built with it.
    tracing::info_span!("normalize.cascade").in_scope(|| b.build());
    tracing::info_span!("normalize.finish").in_scope(|| b.finish())
}

/// A bare number as a length in px, as browsers read `font-size: 12` in quirks
/// mode: <https://quirks.spec.whatwg.org/#the-unitless-length-quirk>. Anything
/// else is `None`.
fn unitless_length(v: &str) -> Option<String> {
    let t = v.trim();
    let digits = t.strip_prefix(['+', '-']).unwrap_or(t);
    let number = !digits.is_empty()
        && digits.bytes().all(|b| b.is_ascii_digit() || b == b'.')
        && digits.bytes().any(|b| b.is_ascii_digit())
        && t.parse::<f32>().is_ok();
    number.then(|| format!("{t}px"))
}

/// For a `text-align` value that sets the alignment, whether it's one of the
/// legacy values (`-webkit-center` and its kin) that a table resets; `None`
/// for one that changes nothing. Reads it as [`style::text_align`] does,
/// without making it lower case.
fn legacy_text_align(v: &str) -> Option<bool> {
    const VALUES: [&str; 13] = [
        "left",
        "right",
        "center",
        "middle",
        "justify",
        "start",
        "end",
        "-webkit-left",
        "-webkit-right",
        "-webkit-center",
        "-moz-left",
        "-moz-right",
        "-moz-center",
    ];
    let v = v.trim();
    VALUES.iter().find(|k| k.eq_ignore_ascii_case(v)).map(|k| k.starts_with('-'))
}

/// Every `<style>` element's sheet, in document order.
/// The rules of the `<style>` elements under `root`. In a first-party
/// document, not those in untrusted content (`data-untrusted`): its sheets
/// would style the page around it.
fn collect_sheets(dom: &Dom, root: usize, profile: Profile, rules: &mut Vec<Rule>) {
    let mut layers = css::Layers::default();
    for i in dom.descendants(root) {
        if dom.is_element(i, local_name!("style"))
            && !(profile == Profile::FirstParty && in_untrusted(dom, i))
        {
            let mut text = String::new();
            dom.text(i, &mut text);
            // Only a first-party page changes with the pointer and the
            // focus: in others, `:hover` and `:focus` can never match.
            let uses =
                css::Uses { states: profile == Profile::FirstParty, page_styles: profile.page_styles() };
            css::parse_sheet_with(&text, rules, &mut layers, uses);
        }
    }
    layers.rank(rules);
}

/// Whether element `i` is in a `data-untrusted` element.
fn in_untrusted(dom: &Dom, mut i: usize) -> bool {
    while let Some(p) = dom.nodes[i].parent {
        if dom.attr(p, "data-untrusted").is_some() {
            return true;
        }
        i = p;
    }
    false
}

/// Where the width bands start: 0, then each width at which a media rule
/// starts or stops applying, the most used first when there are too many.
fn bands(dom: &Dom, rules: &[Rule], max: usize) -> Vec<u32> {
    let widths = |keep: &dyn Fn(&Rule) -> bool| {
        let mut uses: HashMap<u32, usize> = HashMap::new();
        for media in rules.iter().filter(|r| keep(r)).filter_map(|r| r.media.as_ref()) {
            for &(lo, hi) in &media.0 {
                if lo > 0 {
                    *uses.entry(lo).or_default() += 1;
                }
                if hi < u32::MAX {
                    *uses.entry(hi.saturating_add(1)).or_default() += 1;
                }
            }
        }
        uses
    };
    let mut uses = widths(&|_| true);
    if uses.len() >= max {
        // Too many: only those of rules for something in the page, not for
        // what a mail program or a script puts there.
        let names = names_of(dom);
        uses = widths(&|r| r.selectors.iter().any(|s| s.names().all(|n| names.contains(&n))));
    }
    let mut starts: Vec<(u32, usize)> = uses.into_iter().collect();
    starts.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    let mut out: Vec<u32> =
        std::iter::once(0).chain(starts.into_iter().map(|s| s.0)).take(max.max(1)).collect();
    if rules.iter().flat_map(|r| &r.decls).any(|d| d.needs.view) {
        for w in VIEW_BANDS {
            if out.len() < max && !out.iter().any(|o| o.abs_diff(w) < 60) {
                out.push(w);
            }
        }
    }
    out.sort_unstable();
    out
}

/// The tags, ids and classes in a page, as [`Selector::names`] gives them.
fn names_of(dom: &Dom) -> FxHashSet<(u8, &str)> {
    let mut names = FxHashSet::default();
    for i in dom.descendants(DOCUMENT) {
        let Some(tag) = dom.tag(i) else { continue };
        names.insert((b't', &**tag));
        names.extend(dom.attr(i, "id").map(|id| (b'#', id)));
        names.extend(dom.attr(i, "class").unwrap_or("").split_ascii_whitespace().map(|c| (b'.', c)));
    }
    names
}

/// A declaration on its way through the cascade.
struct Declared<'r> {
    origin: Origin,
    important: bool,
    /// Its rule's `@layer`, as the cascade orders them: the other way round
    /// for an important one.
    layer: u32,
    specificity: u32,
    /// The rule's place among the sheets' rules.
    order: usize,
    name: Cow<'r, str>,
    value: Cow<'r, str>,
    needs: Needs,
    media: Option<&'r Media>,
}

/// An element's custom properties in each band, with a number no others have.
struct BandVars {
    /// Not 0, which is an element with none.
    id: u32,
    bands: Vec<Rc<Vars>>,
}

/// What `vh` is a hundredth of: a page isn't laid out again when its view's
/// height changes, so it stands for any.
const VIEW_HEIGHT: f32 = 800.0;

/// The narrowest view `vw` is worked out for.
const LEAST_VIEW: u32 = 360;

/// Widths to start bands at in a page with `vw`, which is worked out once a
/// band: the ones that matter most first.
const VIEW_BANDS: [u32; 11] = [960, 1200, 720, 1440, 480, 1080, 840, 1320, 600, 1680, 1920];

/// A declaration's value, once what it needs is worked out.
enum Ready<'d> {
    Value(Cow<'d, str>),
    /// A `var()` with no value: the property is as if `unset`.
    Invalid,
    /// Left alone, as if it weren't given.
    Unread,
}

/// How many full selector matches one document may take.
const MATCH_BUDGET: u32 = 2_000_000;

/// Where a declaration comes from, lowest priority first.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Origin {
    Browser,
    Attribute,
    Sheet,
    Inline,
}

/// About how many worked-out cascades a document keeps (hash buckets, each
/// mostly of one): each holds two styles a band, so a page of all different
/// elements can't make them take much memory.
const MAX_SHARED: usize = 1024;

/// What an element's computed styles depend on: [`Builder::compute`] finds
/// a cascade it has worked out before by it.
struct Cascade<'k> {
    /// The parent's styles, as their style set: equal sets are equal styles
    /// while nothing has been left out for want of room.
    parent: u16,
    /// The tag, or what the browser's own sheet styles it as (`input:check`).
    tag: &'k str,
    attributes: &'k [(&'static str, String)],
    /// The rules that match, with the specificity each matches by.
    rules: Vec<(usize, u32)>,
    inline: Option<&'k str>,
    /// Whether it gets what [`Style::first_party_only`] names.
    page_styles: bool,
    /// Whether a `<button>` is drawn as one.
    buttons: bool,
    parent_legacy: u64,
    /// The parent's custom properties, by [`BandVars::id`].
    vars: u32,
}

impl Cascade<'_> {
    fn hash(&self) -> u64 {
        use std::hash::Hash;
        let mut h = FxHasher::default();
        (self.parent, self.tag, self.attributes, &self.rules, self.inline).hash(&mut h);
        (self.page_styles, self.buttons, self.parent_legacy, self.vars).hash(&mut h);
        h.finish()
    }
}

/// A cascade worked out: what it was worked out from, and the styles.
struct Computed {
    tag: String,
    attributes: Vec<(&'static str, String)>,
    rules: Vec<(usize, u32)>,
    inline: Option<String>,
    /// Whether it gets what [`Style::first_party_only`] names.
    page_styles: bool,
    buttons: bool,
    parent_legacy: u64,
    parent: u16,
    styles: Rc<[Style]>,
    /// [`Builder::computed_legacy`] and [`Builder::computed_background`].
    legacy: u64,
    background: Option<String>,
    parent_vars: u32,
    /// Its own custom properties.
    vars: Option<Rc<BandVars>>,
    /// The styles' set, once an element has been made with them.
    set: std::cell::Cell<Option<u16>>,
}

impl Computed {
    /// Whether it was worked out from `key`.
    fn is(&self, key: &Cascade) -> bool {
        self.parent == key.parent
            && self.tag == key.tag
            && self.attributes == key.attributes
            && self.rules == key.rules
            && self.inline.as_deref() == key.inline
            && self.page_styles == key.page_styles
            && self.buttons == key.buttons
            && self.parent_legacy == key.parent_legacy
            && self.parent_vars == key.vars
    }
}

struct Builder<'a> {
    dom: &'a Dom,
    /// For each element being built, outermost first: in which bands its
    /// `text-align` came from HTML's `align` attribute or `<center>`
    /// (`-webkit-center` and its kin, bit `b` for band `b`), which a table
    /// inside resets to `start`, as Blink does. Kept beside the styles, not
    /// in them, as no tree needs it.
    legacy_align: Vec<u64>,
    /// The bands [`Self::compute`] last found that in.
    computed_legacy: std::cell::Cell<u64>,
    /// The `background-image` address [`Self::compute`] last found (in the
    /// first band that has one), for the picture node it makes.
    computed_background: std::cell::RefCell<Option<String>>,
    /// The custom properties of the element whose children are being built,
    /// and those [`Self::compute`] last worked out. `None` in a page (or
    /// above an element) with none.
    vars: Option<Rc<BandVars>>,
    computed_vars: std::cell::RefCell<Option<Rc<BandVars>>>,
    next_vars: std::cell::Cell<u32>,
    /// Bytes of values `var()`s may still be put in.
    var_budget: std::cell::Cell<usize>,
    /// The custom properties the page's rules declare anywhere.
    declared_vars: std::collections::HashSet<String>,
    /// The root element's font size in each band, if it isn't 16 px in all.
    root_sizes: Vec<f32>,
    rules: Vec<Rule>,
    /// Rules by the key of their selectors' last compounds.
    index: RuleIndex,
    /// Likewise, those for `::before` and `::after`.
    generated: RuleIndex,
    /// For each DOM node whose ancestors' bits have been worked out (see
    /// [`selector::key_bit`]), those bits: an element's are its parent's and the
    /// parent's own, so each is worked out once, not by walking every
    /// ancestor of every element.
    above: std::cell::RefCell<Vec<Option<u64>>>,
    /// Cascades worked out already, by [`Cascade::hash`]: an element whose
    /// parent's styles, rules, attributes and `style` are another's gets its
    /// styles without working them out again.
    shared: std::cell::RefCell<FxHashMap<u64, Vec<Computed>>>,
    /// Where [`Self::compute`] last found or kept its cascade in `shared`.
    computed_shared: std::cell::Cell<Option<(u64, usize)>>,
    /// Full selector matches left: a page built to make matching slow stops
    /// being styled by its sheets rather than taking the worker's time.
    budget: std::cell::Cell<u32>,
    matcher: Matcher,
    bands: Vec<u32>,
    limits: &'a Limits,
    nodes: Vec<Node>,
    styles: Vec<Style>,
    /// The styles kept, by [`Style::hash_key`]: told apart with `==`.
    style_hashes: FxHashMap<u64, Vec<u16>>,
    /// Styles that aren't `==` to themselves (a NaN somewhere), by their
    /// `Debug` text, so each is kept once all the same.
    style_keys: HashMap<String, u16>,
    /// Where such a style's key is written to be looked up: one buffer for
    /// them all, so a key costs an allocation only when it's new.
    key: String,
    sets: Vec<Vec<u16>>,
    set_keys: FxHashMap<Vec<u16>, u16>,
    links: Vec<String>,
    commands: Vec<(NodeId, Command)>,
    hosts: Vec<crate::tree::Host>,
    forms: Vec<crate::tree::Form>,
    controls: Vec<crate::tree::Control>,
    /// The form a first-party page's own content is in, while its children
    /// are walked (#1044).
    form: Option<NodeId>,
    link_keys: FxHashMap<String, u32>,
    text_bytes: usize,
    cells: usize,
    truncated: bool,
    /// Nodes whose role came from a `role` attribute: post passes leave them be.
    explicit_role: Vec<bool>,
    labelled_by: Vec<(NodeId, String)>,
    link_color: Option<String>,
    /// Counting what's dropped, for [`normalize_census`].
    counting: Option<std::cell::RefCell<Counting>>,
    /// What relative URLs resolve against, if anything.
    base: Option<crate::url::Base>,
    /// The document's profile, and whether what's being built is untrusted
    /// content in a first-party document (inside a `data-untrusted` element).
    profile: Profile,
    /// The bytes of drawings kept so far ([`Limits::inline_svg`]).
    svg_bytes: std::cell::Cell<usize>,
    untrusted: bool,
    /// While styles for a state are worked out ([`Self::state_styles`]):
    /// the elements hovered and the one focused, as DOM indices.
    hovered: std::cell::RefCell<Vec<usize>>,
    focused: std::cell::Cell<Option<usize>>,
    /// Each element made into a node: its DOM index and its node. Only
    /// kept when `states` is set: a first-party page with state rules.
    elements: Vec<(usize, NodeId)>,
    /// Those elements' custom properties, by DOM index.
    element_vars: HashMap<usize, Option<Rc<BandVars>>>,
    states: bool,
}

/// The most elements styled again for all of a page's `:hover` and
/// `:focus` states: past it, the rest of the states change nothing.
const MAX_STATE_ELEMENTS: usize = 20_000;

/// The most elements a page's states start from.
const MAX_STATE_TRIGGERS: usize = 2_000;

impl<'a> Builder<'a> {
    fn new(dom: &'a Dom, rules: Vec<Rule>, bands: Vec<u32>, limits: &'a Limits) -> Builder<'a> {
        let mut index = RuleIndex::default();
        let mut generated = RuleIndex::default();
        for (ri, r) in rules.iter().enumerate() {
            for (si, s) in r.selectors.iter().enumerate() {
                let index = if s.pseudo.is_some() { &mut generated } else { &mut index };
                index.bucket(s).push((ri, si, s.ancestor_bits()));
            }
        }
        let declared = rules.iter().flat_map(|r| &r.decls).map(|d| &d.name);
        let declared_vars = declared.filter(|n| n.starts_with("--")).cloned().collect();
        Builder {
            dom,
            rules,
            index,
            generated,
            above: std::cell::RefCell::new(vec![None; dom.nodes.len()]),
            shared: std::cell::RefCell::new(FxHashMap::default()),
            computed_shared: std::cell::Cell::new(None),
            budget: std::cell::Cell::new(MATCH_BUDGET),
            matcher: Matcher::default(),
            bands,
            limits,
            // As deep as elements may nest, so it never grows.
            legacy_align: Vec::with_capacity(limits.depth + 2),
            computed_legacy: std::cell::Cell::new(0),
            computed_background: std::cell::RefCell::new(None),
            vars: None,
            computed_vars: std::cell::RefCell::default(),
            next_vars: std::cell::Cell::new(1),
            var_budget: std::cell::Cell::new(values::VAR_BUDGET),
            declared_vars,
            root_sizes: Vec::new(),
            nodes: Vec::new(),
            styles: Vec::new(),
            style_hashes: FxHashMap::default(),
            style_keys: HashMap::new(),
            key: String::new(),
            sets: Vec::new(),
            set_keys: FxHashMap::default(),
            links: Vec::new(),
            commands: Vec::new(),
            hosts: Vec::new(),
            forms: Vec::new(),
            controls: Vec::new(),
            form: None,
            link_keys: FxHashMap::default(),
            text_bytes: 0,
            cells: 0,
            truncated: false,
            explicit_role: Vec::new(),
            labelled_by: Vec::new(),
            link_color: None,
            counting: None,
            base: None,
            profile: Profile::Untrusted,
            svg_bytes: std::cell::Cell::new(0),
            untrusted: false,
            hovered: std::cell::RefCell::new(Vec::new()),
            focused: std::cell::Cell::new(None),
            elements: Vec::new(),
            element_vars: HashMap::new(),
            states: false,
        }
    }

    fn build(&mut self) {
        let dom = self.dom;
        let html = dom.find(DOCUMENT, &local_name!("html"));
        let base: Vec<Style> = vec![Style::default(); self.bands.len()];
        let html_styles = match html {
            Some(h) => self.compute(h, &base, None).to_vec(),
            None => base,
        };
        self.legacy_align.push(self.computed_legacy.get());
        self.vars = self.computed_vars.borrow().clone();
        if html_styles.iter().any(|s| s.font_size != 16.0) {
            self.root_sizes = html_styles.iter().map(|s| s.font_size).collect();
        }
        let body = dom.body();
        if let Some(b) = body {
            self.link_color = dom.attr(b, "link").map(legacy_color);
        }
        let mut root_styles = match body {
            Some(b) => self.compute(b, &html_styles, None).to_vec(),
            None => html_styles.clone(),
        };
        if body.is_some() {
            *self.legacy_align.last_mut().expect("pushed above") = self.computed_legacy.get();
            self.vars = self.computed_vars.borrow().clone();
        }
        // The body's background is the page's; the root element's stands in for it.
        for (r, h) in root_styles.iter_mut().zip(&html_styles) {
            r.display = Display::Block;
            if r.background.is_transparent() {
                r.background = h.background;
            }
        }
        let set = self.intern(&root_styles);
        self.push(Node {
            kind: Kind::Element,
            role: Role::Document,
            style: set,
            children: Vec::new(),
            link: None,
            anchor: None,
            label: None,
            title: None,
            a11y_hidden: false,
            untrusted: false,
        });
        let mut children = Vec::new();
        if let Some(b) = body {
            self.children_into(b, &root_styles, set, 0, &mut children);
        }
        self.tidy_whitespace(&root_styles, &mut children);
        self.nodes[0].children = children;
        self.nodes[0].anchor = body.and_then(|b| dom.attr(b, "id")).map(short);
    }

    fn finish(mut self) -> Doc {
        self.resolve_labels();
        self.mark_layout_tables();
        self.compact();
        let states = if self.states {
            tracing::info_span!("normalize.states").in_scope(|| self.state_styles())
        } else {
            Vec::new()
        };
        if self.budget.get() == 0 {
            self.truncated = true;
        }
        let dom = self.dom;
        let title = dom.find(DOCUMENT, &local_name!("title")).map(|t| {
            let mut s = String::new();
            dom.text(t, &mut s);
            collapse(&s).trim().chars().take(300).collect::<String>()
        });
        let lang = dom.find(DOCUMENT, &local_name!("html")).and_then(|h| dom.attr(h, "lang")).map(short);
        Doc {
            version: VERSION,
            profile: self.profile,
            title: title.filter(|t| !t.is_empty()),
            lang,
            bands: self.bands,
            styles: self.styles,
            sets: self.sets,
            nodes: self.nodes,
            links: self.links,
            commands: self.commands,
            states,
            truncated: self.truncated,
            viewport: None,
            hosts: self.hosts,
            hosted: Vec::new(),
            forms: self.forms,
            controls: self.controls,
        }
    }

    /// How the page looks in each state it styles (CSS's `:hover` and
    /// `:focus`): for each element a state rule may start from (a trigger),
    /// the nodes in it that look different with the pointer over it (and
    /// so over its ancestors too), or with it focused. Only paint changes
    /// ([`Style::with_paint_of`]), so layout holds.
    fn state_styles(&mut self) -> Vec<StateStyle> {
        let dom = self.dom;
        let node_of: HashMap<usize, NodeId> = self.elements.iter().copied().collect();
        // Where each node's subtree ends (nodes are in tree order now).
        let mut end = vec![0 as NodeId; self.nodes.len()];
        for n in (0..self.nodes.len()).rev() {
            end[n] = self.nodes[n].children.last().map_or(n as NodeId + 1, |&c| end[c as usize]);
        }
        let mut parent_node = vec![0 as NodeId; self.nodes.len()];
        for (n, node) in self.nodes.iter().enumerate() {
            for &c in &node.children {
                parent_node[c as usize] = n as NodeId;
            }
        }
        // The compounds that ask for a state, and the elements they match.
        let compounds: Vec<&selector::Compound> = self
            .rules
            .iter()
            .flat_map(|r| &r.selectors)
            .flat_map(|s| &s.parts)
            .map(|(_, c)| c)
            .filter(|c| c.states != 0)
            .collect();
        let root_vars = self.vars.clone();
        let mut triggers: Vec<(usize, NodeId, State)> = Vec::new();
        let parent = |i: usize| dom.nodes[i].parent;
        let page = Page { dom, matcher: &self.matcher, parent: &parent, state: &|_| 0 };
        for &(el, node) in &self.elements {
            if node == 0 || self.nodes[node as usize].untrusted {
                continue;
            }
            for (bit, state) in [(selector::HOVER, State::Hover), (selector::FOCUS, State::Focus)] {
                if compounds.iter().any(|c| c.states & bit != 0 && c.matches_ignoring_state(&page, el)) {
                    triggers.push((el, node, state));
                }
            }
        }
        triggers.sort_by_key(|t| (t.1, t.2 as u8));
        triggers.truncate(MAX_STATE_TRIGGERS);
        let counting = self.counting.take();
        let mut left = MAX_STATE_ELEMENTS;
        let mut out: Vec<StateStyle> = Vec::new();
        for (el, node, state) in triggers {
            // The parent's sets in this state: hovered, a hover trigger's
            // ancestors are too, so theirs apply.
            let mut sets: HashMap<NodeId, u16> = HashMap::new();
            if state == State::Hover {
                for s in out.iter().filter(|s| s.state == State::Hover && s.node < node && node < s.end) {
                    for &(n, _, set) in &s.changes {
                        sets.insert(n, set);
                    }
                }
                let mut chain = vec![el];
                let mut up = dom.nodes[el].parent;
                while let Some(p) = up {
                    chain.push(p);
                    up = dom.nodes[p].parent;
                }
                *self.hovered.borrow_mut() = chain;
                self.focused.set(None);
            } else {
                self.hovered.borrow_mut().clear();
                self.focused.set(Some(el));
            }
            let parent = parent_node[node as usize];
            let parent_set = sets.get(&parent).copied().unwrap_or(self.nodes[parent as usize].style);
            let parent_styles: Vec<Style> =
                self.sets[parent_set as usize].iter().map(|&i| self.styles[i as usize].clone()).collect();
            let mut changes = Vec::new();
            let above = dom.nodes[el].parent.and_then(|p| self.element_vars.get(&p)).cloned();
            self.vars = above.unwrap_or_else(|| root_vars.clone());
            self.restyle(el, &node_of, &parent_styles, &mut changes, &mut left);
            if !changes.is_empty() {
                out.push(StateStyle { node, end: end[node as usize], state, changes });
            }
            if left == 0 {
                break;
            }
        }
        self.hovered.borrow_mut().clear();
        self.focused.set(None);
        self.counting = counting;
        out
    }

    /// Element `el` and those in it styled again in the state set for
    /// [`Self::state_styles`], each node that changes listed in `changes`
    /// as (node, its set, its set in this state).
    fn restyle(
        &mut self,
        el: usize,
        node_of: &HashMap<usize, NodeId>,
        parent: &[Style],
        changes: &mut Vec<(NodeId, u16, u16)>,
        left: &mut usize,
    ) {
        let Some(&node) = node_of.get(&el) else { return };
        if *left == 0 || self.nodes[node as usize].untrusted {
            return;
        }
        *left -= 1;
        let base_set = self.nodes[node as usize].style;
        let styles: Vec<Style> = self
            .compute(el, parent, None)
            .iter()
            .zip(self.sets[base_set as usize].clone())
            .map(|(s, base)| self.styles[base as usize].with_paint_of(s))
            .collect();
        let vars = self.computed_vars.borrow().clone();
        let set = self.intern(&styles);
        if set != base_set {
            changes.push((node, base_set, set));
            // Its text, which has its style.
            for &c in &self.nodes[node as usize].children.clone() {
                if matches!(self.nodes[c as usize].kind, Kind::Text(_))
                    && self.nodes[c as usize].style == base_set
                {
                    changes.push((c, base_set, set));
                }
            }
        }
        let above = std::mem::replace(&mut self.vars, vars);
        for &c in &self.dom.nodes[el].children.clone() {
            if matches!(self.dom.nodes[c].data, Data::Element { .. }) {
                self.restyle(c, node_of, &styles, changes, left);
            }
        }
        self.vars = above;
    }

    fn push(&mut self, mut node: Node) -> NodeId {
        node.untrusted = self.untrusted;
        self.nodes.push(node);
        self.explicit_role.push(false);
        (self.nodes.len() - 1) as NodeId
    }

    fn full(&mut self) -> bool {
        if self.nodes.len() >= self.limits.nodes {
            self.truncated = true;
        }
        self.nodes.len() >= self.limits.nodes
    }

    /// Adds `dom_i`'s children to `out`, as children of an element with
    /// `styles` at `depth`.
    /// The nodes of `dom_i`'s children, in a parent styled `styles`, which
    /// are style set `set`.
    fn children_into(
        &mut self,
        dom_i: usize,
        styles: &[Style],
        set: u16,
        depth: usize,
        out: &mut Vec<NodeId>,
    ) {
        let dom = self.dom;
        for &c in &dom.nodes[dom_i].children {
            if self.full() {
                return;
            }
            match &dom.nodes[c].data {
                Data::Text(t) => {
                    if let Some(id) = self.text(t, styles, set) {
                        out.push(id);
                    }
                }
                Data::Element { .. } => self.element(c, styles, set, depth, out),
                _ => {}
            }
        }
    }

    /// A text node, styled as its parent: `styles`, which are style set `set`.
    fn text(&mut self, raw: &str, styles: &[Style], set: u16) -> Option<NodeId> {
        let mut t: String = match styles[0].white_space {
            WhiteSpace::Normal | WhiteSpace::NoWrap => collapse(raw),
            WhiteSpace::PreLine => raw
                .replace("\r\n", "\n")
                .split('\n')
                .map(|l| collapse(l).trim().to_string())
                .collect::<Vec<_>>()
                .join("\n"),
            WhiteSpace::Pre | WhiteSpace::PreWrap => raw.replace("\r\n", "\n"),
        };
        t.retain(|c| !c.is_control() || c == '\n' || c == '\t');
        if t.is_empty() {
            return None;
        }
        let room = self.limits.text_bytes.saturating_sub(self.text_bytes);
        if t.len() > room {
            self.truncated = true;
            let mut cut = room;
            while !t.is_char_boundary(cut) {
                cut -= 1;
            }
            t.truncate(cut);
            if t.is_empty() {
                return None;
            }
        }
        self.text_bytes += t.len();
        Some(self.push(Node {
            kind: Kind::Text(t),
            role: Role::Text,
            style: set,
            children: Vec::new(),
            link: None,
            anchor: None,
            label: None,
            title: None,
            a11y_hidden: false,
            untrusted: false,
        }))
    }

    fn element(&mut self, i: usize, parent: &[Style], parent_set: u16, depth: usize, out: &mut Vec<NodeId>) {
        let dom = self.dom;
        let Some(tag) = dom.tag(i).cloned() else {
            self.dropped(|| Dropped::Element(dom.foreign_name(i).unwrap_or("svg").to_string()));
            // SVG and MathML: shown only as their label, if they have one.
            if let Some(label) = dom.attr(i, "aria-label").map(short).filter(|l| !l.is_empty())
                && let Some(id) = self.placeholder(label, parent)
            {
                out.push(id);
            }
            return;
        };
        if dom.attr(i, "hidden").is_some() {
            return;
        }
        match &*tag {
            "script" | "style" | "head" | "title" | "meta" | "link" | "base" | "template" | "noembed"
            | "noframes" | "option" | "optgroup" | "datalist" | "param" | "source" | "track" | "area" => {
                return;
            }
            // Content that's left out: counted for the census.
            // A dialog is kept in a first-party page's own content (#1043).
            "dialog" if self.own_content() => {}
            // A form's controls, in a first-party page's own content (#1044):
            // a hidden input is kept on its form, with no box.
            "input"
                if self.in_form()
                    && dom.attr(i, "type").is_some_and(|t| t.trim().eq_ignore_ascii_case("hidden")) =>
            {
                self.hidden_input(i);
                return;
            }
            "select" | "textarea" | "input" if self.in_form() && control_kind(dom, i, &tag).is_some() => {}
            // A web page's form's own button.
            "input" if self.in_web_form() && is_submit_input(dom, i) => {}
            "select" | "textarea" | "input" | "map" | "dialog" | "frameset" | "frame" => {
                self.dropped(|| Dropped::Element(tag.to_string()));
                return;
            }
            // A drawing: kept as a picture for the embedder to draw, where it
            // asks for them; otherwise shown as its label, as MathML is.
            "svg" if self.limits.inline_svg == 0 || self.profile == Profile::Untrusted || self.untrusted => {
                self.dropped(|| Dropped::Element("svg".to_string()));
                if let Some(label) = dom.attr(i, "aria-label").map(short).filter(|l| !l.is_empty())
                    && let Some(id) = self.placeholder(label, parent)
                {
                    out.push(id);
                }
                return;
            }
            "iframe" | "embed" => {
                self.dropped(|| Dropped::Element(tag.to_string()));
                // One made not to be seen (a tracker's, in `<noscript>`) gets no card.
                let unseen =
                    ["width", "height"].iter().any(|a| dom.attr(i, a).is_some_and(|v| v.trim() == "0"))
                        || dom.attr(i, "style").is_some_and(|style| {
                            css::parse_decls(style)
                                .iter()
                                .any(|d| d.name == "display" && d.value.trim() == "none")
                        });
                if unseen {
                    return;
                }
                let src = dom.attr(i, "src").map(str::to_owned);
                if let Some(id) =
                    self.media_card(MediaKind::Embed, src.as_deref(), dom.attr(i, "title"), parent)
                {
                    out.push(id);
                }
                return;
            }
            "video" | "audio" => {
                // Not played: a card that links to the file, if it names one;
                // otherwise its fallback content, as before.
                let src =
                    dom.attr(i, "src").filter(|s| !s.trim().is_empty()).map(str::to_owned).or_else(|| {
                        dom.descendants(i)
                            .find(|&c| dom.is_element(c, local_name!("source")))
                            .and_then(|c| dom.attr(c, "src"))
                            .map(str::to_owned)
                    });
                let kind = if &*tag == "video" { MediaKind::Video } else { MediaKind::Audio };
                self.dropped(|| Dropped::Element(tag.to_string()));
                if src.is_some() {
                    if let Some(id) = self.media_card(kind, src.as_deref(), dom.attr(i, "title"), parent) {
                        out.push(id);
                    }
                    return;
                }
            }
            _ => {}
        }
        let styles = self.compute(i, parent, Some(parent_set));
        let shared = self.computed_shared.take();
        let legacy = self.computed_legacy.get();
        let vars = self.computed_vars.borrow().clone();
        let background = self.computed_background.take();
        if styles.iter().all(|s| s.display == Display::None) {
            return;
        }
        // Past the depth limit, only an element's text is kept, in its parent.
        // (The element would sit at depth + 1 and its text at depth + 2.)
        if depth + 2 > self.limits.depth {
            self.truncated = true;
            let mut text = String::new();
            dom.text(i, &mut text);
            if let Some(id) = self.text(&text, parent, parent_set) {
                out.push(id);
            }
            return;
        }
        let Some(kind) = self.kind(i, &tag, &styles[0]) else { return };
        if matches!(kind, Kind::Cell { .. }) {
            if self.cells >= self.limits.cells {
                self.truncated = true;
                return;
            }
            self.cells += 1;
        }
        // Like elements share a cascade, and so its style set.
        let known = shared.and_then(|(h, n)| self.shared.borrow()[&h][n].set.get());
        let set = known.unwrap_or_else(|| {
            let set = self.intern(&styles);
            if let Some((h, n)) = shared {
                self.shared.borrow()[&h][n].set.set(Some(set));
            }
            set
        });
        // Untrusted content in a first-party page: this element and all in it.
        let was_untrusted = self.untrusted;
        if self.profile == Profile::FirstParty && dom.attr(i, "data-untrusted").is_some() {
            self.untrusted = true;
        }
        let (role, explicit) = self.role(i, &tag);
        let link =
            if tag == local_name!("a") { dom.attr(i, "href").and_then(|h| self.link(h)) } else { None };
        let anchor = dom
            .attr(i, "id")
            .or_else(|| if tag == local_name!("a") { dom.attr(i, "name") } else { None })
            .map(short)
            .filter(|a| !a.is_empty());
        let role = match role {
            Role::Link if link.is_none() => Role::Generic,
            r => r,
        };
        // An invoker button (#710), in the page's own content only.
        let command = (tag == local_name!("button") && self.own_content())
            .then(|| Command::new(dom.attr(i, "command")?, dom.attr(i, "commandfor")))
            .flatten();
        // A form's submit button sends its action (#1044).
        let submit = (tag == local_name!("button")
            && command.is_none()
            && self.in_own_form()
            && dom.attr(i, "type").is_none_or(|t| t.trim().eq_ignore_ascii_case("submit")))
        .then_some(self.form)
        .flatten();
        let command = command.or_else(|| {
            let form = submit?;
            Command::new(&self.forms.iter().rfind(|f| f.node == form)?.action, None)
        });
        // A web page's form's submit button: a host the embedder draws.
        let web_submit = self.in_web_form()
            && (is_submit_input(dom, i)
                || tag == local_name!("button")
                    && dom.attr(i, "type").is_none_or(|t| t.trim().eq_ignore_ascii_case("submit")));
        let control = if web_submit {
            Some(crate::tree::ControlKind::Button)
        } else if self.in_form() {
            control_kind(dom, i, &tag)
        } else {
            None
        };
        let opens_form = (tag == local_name!("form") && self.own_content())
            .then(|| Command::new(dom.attr(i, "action")?, None))
            .flatten()
            .filter(|c| !c.is_built_in())
            .map(|c| (c.name, crate::tree::FormMethod::Get))
            .or_else(|| (tag == local_name!("form")).then(|| self.web_form(i)).flatten());
        let is_image = matches!(kind, Kind::Image(_));
        let alt_empty = is_image && dom.attr(i, "alt").is_some_and(|a| a.trim().is_empty());
        let a11y_hidden = dom.attr(i, "aria-hidden").is_some_and(|v| v.trim().eq_ignore_ascii_case("true"))
            || alt_empty
            || role == Role::Presentation && is_image;
        let id = self.push(Node {
            kind,
            role,
            style: set,
            children: Vec::new(),
            link,
            anchor,
            label: dom.attr(i, "aria-label").map(short).filter(|l| !l.is_empty()),
            title: dom.attr(i, "title").map(short).filter(|t| !t.is_empty()),
            a11y_hidden,
            untrusted: false,
        });
        let sends = command.is_some();
        if let Some(c) = command {
            self.commands.push((id, c));
        }
        if let (Some(form), true) = (submit, sends) {
            let control = self.control(i, id, form, crate::tree::ControlKind::Submit);
            self.controls.push(control);
        }
        // A form's control is a host named for its kind; otherwise a box the
        // host may draw a widget in (#1042), in own content only.
        if let (Some(kind), Some(form)) = (control, self.form) {
            let name = kind.host_name().unwrap_or("text").to_string();
            self.hosts.push(crate::tree::Host { node: id, name });
            let control = self.control(i, id, form, kind);
            self.controls.push(control);
        } else if self.own_content()
            && let Some(name) = dom.attr(i, "data-host").and_then(crate::tree::Host::name)
        {
            self.hosts.push(crate::tree::Host { node: id, name: name.to_string() });
        }
        let outer_form = self.form;
        if let Some((action, method)) = opens_form {
            self.forms.push(crate::tree::Form { node: id, action, method, hidden: Vec::new() });
            self.form = Some(id);
        }
        if self.states {
            self.elements.push((i, id));
            self.element_vars.insert(i, vars.clone());
        }
        self.explicit_role[id as usize] = explicit;
        if let Some(ids) = dom.attr(i, "aria-labelledby") {
            self.labelled_by.push((id, ids.to_string()));
        }
        let leaf =
            matches!(self.nodes[id as usize].kind, Kind::Break | Kind::Image(_) | Kind::Placeholder(_));
        if !leaf {
            let mut children = Vec::new();
            self.legacy_align.push(legacy);
            let above = std::mem::replace(&mut self.vars, vars);
            let before = self.generated(i, PseudoElement::Before, &styles, set, depth + 1);
            children.extend(before);
            self.children_into(i, &styles, set, depth + 1, &mut children);
            if let Some(after) = self.generated(i, PseudoElement::After, &styles, set, depth + 1) {
                children.push(after);
            }
            self.legacy_align.pop();
            self.vars = above;
            self.tidy_whitespace(&styles, &mut children);
            if let Some(url) = background
                && styles.iter().any(|s| s.background_image)
                && let Some(b) = self.background_picture(&url, &styles)
            {
                children.insert(0, b);
            }
            self.nodes[id as usize].children = children;
        }
        self.form = outer_form;
        self.untrusted = was_untrusted;
        out.push(id);
    }

    /// Element `i`'s `::before` or `::after` box, if its styles give it one
    /// with `content` that's text: an element of its own, first or last in
    /// `i`, holding that text. In a page's own content only, as flexbox is.
    fn generated(
        &mut self,
        i: usize,
        which: PseudoElement,
        parent: &[Style],
        parent_set: u16,
        depth: usize,
    ) -> Option<NodeId> {
        let dom = self.dom;
        if self.profile == Profile::Untrusted || self.untrusted || self.truncated {
            return None;
        }
        let index = &self.generated;
        if index.all.is_empty() && index.tags.is_empty() && index.ids.is_empty() && index.classes.is_empty() {
            return None;
        }
        // Its `content` in each band: the cascade's winner among the rules
        // for it that apply there.
        let texts: Vec<Option<String>> = {
            let parent_of = |n: usize| dom.nodes[n].parent;
            let matched = self.matching(i, Some(which), &parent_of);
            if matched.is_empty() {
                return None;
            }
            let mut contents: Vec<_> = matched
                .iter()
                .flat_map(|&(ri, rule, spec)| {
                    rule.decls.iter().filter(|d| d.name == "content").map(move |d| {
                        let layer = if d.important { css::UNLAYERED - rule.layer } else { rule.layer };
                        ((d.important, layer, spec, ri), rule.media.as_ref(), &d.value)
                    })
                })
                .collect();
            contents.sort_by_key(|c| c.0);
            self.bands
                .iter()
                .map(|&width| {
                    let won = contents.iter().rfind(|c| c.1.is_none_or(|m| m.applies(width)))?;
                    content_text(won.2, &|name| dom.attr(i, name).map(short))
                })
                .collect()
        };
        // One text for every width: the widest's. Where a band has none, the
        // box isn't shown. Without an icon font's private-use letters, which
        // no font here has: they'd draw as empty squares.
        let mut text = texts.iter().rev().flatten().next()?.clone();
        text.retain(|c| !matches!(c, '\u{e000}'..='\u{f8ff}' | '\u{f0000}'..='\u{10ffff}'));
        if depth + 2 > self.limits.depth {
            return None;
        }
        let mut styles = self.compute_as(i, Some(which), parent, Some(parent_set)).to_vec();
        self.computed_shared.take();
        self.computed_background.take();
        for (s, t) in styles.iter_mut().zip(&texts) {
            if t.is_none() {
                s.display = Display::None;
            }
        }
        if styles.iter().all(|s| s.display == Display::None) {
            return None;
        }
        let set = self.intern(&styles);
        let id = self.push(Node {
            kind: Kind::Element,
            role: Role::Generated,
            style: set,
            children: Vec::new(),
            link: None,
            anchor: None,
            label: None,
            title: None,
            a11y_hidden: false,
            untrusted: false,
        });
        if let Some(t) = self.text(&text, &styles, set) {
            self.nodes[id as usize].children = vec![t];
        }
        Some(id)
    }

    /// Whether this is a first-party page's own content, in a form.
    fn in_own_form(&self) -> bool {
        self.form.is_some() && self.own_content()
    }

    /// In a web page's form ([`Self::web_form`]).
    fn in_web_form(&self) -> bool {
        self.form.is_some() && self.profile == Profile::Web
    }

    /// In a form whose controls are kept.
    fn in_form(&self) -> bool {
        self.in_own_form() || self.in_web_form()
    }

    /// Where and how a web page's `<form>` `i` is sent, if it's one that's
    /// kept: its `action` against the page's address (the page's own with
    /// none), an `http:` or `https:` one. Not one in another form, or one
    /// a dialog's (`method=dialog`).
    fn web_form(&self, i: usize) -> Option<(String, crate::tree::FormMethod)> {
        use crate::tree::FormMethod;
        if self.profile != Profile::Web || self.form.is_some() {
            return None;
        }
        let dom = self.dom;
        let method = match dom.attr(i, "method").map(|m| m.trim().to_ascii_lowercase()).as_deref() {
            Some("post") => FormMethod::Post,
            Some("dialog") => return None,
            _ => FormMethod::Get,
        };
        let named = dom.attr(i, "action").map(str::trim).filter(|a| !a.is_empty());
        let action = match named {
            Some(a) => clean_url(&self.resolve(a))?,
            None => clean_url(&self.base.as_ref()?.url())?,
        };
        let web = action.starts_with("https://") || action.starts_with("http://");
        (web && action.len() <= crate::tree::Form::MAX_ACTION).then_some((action, method))
    }

    /// Hidden input `i`, kept on its form.
    fn hidden_input(&mut self, i: usize) {
        let dom = self.dom;
        let Some(form) = self.form else { return };
        let Some(f) = self.forms.iter_mut().rfind(|f| f.node == form) else { return };
        if let Some(name) = dom.attr(i, "name").filter(|n| !n.trim().is_empty())
            && f.hidden.len() < crate::tree::Control::MAX_OPTIONS
        {
            f.hidden.push((keep_text(name.trim()), keep_text(dom.attr(i, "value").unwrap_or(""))));
        }
    }

    /// Form control `i`, node `id` in form `form`, as its markup starts it.
    fn control(
        &self,
        i: usize,
        id: NodeId,
        form: NodeId,
        kind: crate::tree::ControlKind,
    ) -> crate::tree::Control {
        use crate::tree::{ControlKind, SelectOption};
        let dom = self.dom;
        let attr = |n: &str| dom.attr(i, n).map(keep_text);
        let text_of = |n: usize| {
            let mut t = String::new();
            dom.text(n, &mut t);
            keep_text(t.trim())
        };
        let value = match kind {
            ControlKind::TextArea => {
                let mut t = String::new();
                dom.text(i, &mut t);
                // A newline straight after <textarea> isn't part of its text.
                keep_text(t.strip_prefix('\n').unwrap_or(&t))
            }
            ControlKind::Checkbox | ControlKind::Radio => attr("value").unwrap_or_else(|| "on".into()),
            ControlKind::Select => String::new(),
            _ => attr("value").unwrap_or_default(),
        };
        // What a web page's button says: its value, or its text.
        let says = (kind == ControlKind::Button).then(|| {
            let text = if dom.is_element(i, local_name!("button")) { text_of(i) } else { value.clone() };
            if text.is_empty() { "Submit".to_string() } else { text }
        });
        let options = if kind == ControlKind::Select {
            dom.descendants(i)
                .filter(|&o| dom.is_element(o, local_name!("option")))
                .take(crate::tree::Control::MAX_OPTIONS)
                .map(|o| {
                    let label = dom.attr(o, "label").map(keep_text).unwrap_or_else(|| text_of(o));
                    SelectOption {
                        value: dom.attr(o, "value").map(keep_text).unwrap_or_else(|| label.clone()),
                        label,
                        selected: dom.attr(o, "selected").is_some(),
                    }
                })
                .collect()
        } else {
            Vec::new()
        };
        crate::tree::Control {
            node: id,
            form,
            kind,
            name: attr("name").map(|n| n.trim().to_string()).unwrap_or_default(),
            value,
            checked: matches!(kind, ControlKind::Checkbox | ControlKind::Radio)
                && dom.attr(i, "checked").is_some(),
            placeholder: says.or_else(|| attr("placeholder").filter(|p| !p.is_empty())),
            options,
            multiple: kind == ControlKind::Select && dom.attr(i, "multiple").is_some(),
        }
    }

    /// A box's `background-image` as a picture node, its first child: never
    /// laid out itself (`display: none`), drawn behind the box's content,
    /// and fetched as other pictures are (an untrusted page's after Show
    /// pictures). None for an address no picture can come from.
    fn background_picture(&mut self, url: &str, parent: &[Style]) -> Option<NodeId> {
        if self.full() {
            return None;
        }
        let src = image_src(&self.resolve(url));
        if src == ImageSrc::None {
            return None;
        }
        let styles: Vec<Style> = parent
            .iter()
            .map(|p| {
                let mut s = p.inherit();
                s.display = Display::None;
                s
            })
            .collect();
        let set = self.intern(&styles);
        Some(self.push(Node {
            kind: Kind::Image(Image { src, alt: String::new(), width: None, height: None, background: true }),
            role: Role::Generic,
            style: set,
            children: Vec::new(),
            link: None,
            anchor: None,
            label: None,
            title: None,
            a11y_hidden: true,
            untrusted: false,
        }))
    }

    /// Counts something left out, when taking the census.
    fn dropped(&self, d: impl FnOnce() -> Dropped) {
        if let Some(c) = &self.counting {
            c.borrow_mut().add(d());
        }
    }

    fn placeholder(&mut self, label: String, parent: &[Style]) -> Option<NodeId> {
        if self.full() {
            return None;
        }
        let styles: Vec<Style> = parent
            .iter()
            .map(|p| {
                let mut s = p.inherit();
                s.display = Display::InlineBlock;
                s
            })
            .collect();
        let set = self.intern(&styles);
        self.text_bytes += label.len();
        Some(self.push(Node {
            kind: Kind::Placeholder(label),
            role: Role::Image,
            style: set,
            children: Vec::new(),
            link: None,
            anchor: None,
            label: None,
            title: None,
            a11y_hidden: false,
            untrusted: false,
        }))
    }

    /// A box standing for content that isn't shown here (a video, an
    /// embedded player), saying what it is and where from, and linking to it
    /// when its address is a web one: clicking it opens it elsewhere.
    fn media_card(
        &mut self,
        kind: MediaKind,
        src: Option<&str>,
        title: Option<&str>,
        parent: &[Style],
    ) -> Option<NodeId> {
        let url = src.map(|s| self.resolve(s.trim()).into_owned()).and_then(|u| {
            let lower = u.get(..8).unwrap_or(&u).to_ascii_lowercase();
            (lower.starts_with("https://") || lower.starts_with("http://")).then_some(u)
        });
        let url = url.map(|u| watch_url(&u).unwrap_or(u));
        let host = url.as_deref().and_then(host_of);
        let title = title.map(short).filter(|t| !t.is_empty());
        let what = match (kind, host.as_deref()) {
            (MediaKind::Embed, Some(h)) if is_video_host(h) => "Video",
            (MediaKind::Embed, _) => "Embedded content",
            (MediaKind::Video, _) => "Video",
            (MediaKind::Audio, _) => "Audio",
        };
        let label = match (title, &host) {
            (Some(t), Some(h)) => format!("{what}: {t} ({h})"),
            (Some(t), None) => format!("{what}: {t}"),
            (None, Some(h)) => format!("{what} from {h}"),
            (None, None) => what.to_string(),
        };
        let id = self.placeholder(label, parent)?;
        let link = url.and_then(|u| self.link(&u));
        if let Some(Node { link: l, role, .. }) = self.nodes.get_mut(id as usize) {
            *l = link;
            if link.is_some() {
                *role = Role::Link;
            }
        }
        Some(id)
    }

    /// Drops whitespace-only text where it can't show: in table parts, and
    /// beside block-level siblings.
    fn tidy_whitespace(&mut self, styles: &[Style], children: &mut Vec<NodeId>) {
        let blank =
            |n: &Node| matches!(&n.kind, Kind::Text(t) if t.trim_matches([' ', '\n', '\t']).is_empty());
        let block = |b: &Self, id: NodeId| {
            let n = &b.nodes[id as usize];
            !matches!(n.kind, Kind::Text(_)) && b.style_of(id).is_block_level()
        };
        let pre = matches!(styles[0].white_space, WhiteSpace::Pre | WhiteSpace::PreWrap);
        let tableish = matches!(
            styles[0].display,
            Display::Table | Display::TableRowGroup | Display::TableRow | Display::TableColumn
        );
        let keep: Vec<bool> = (0..children.len())
            .map(|k| {
                let n = &self.nodes[children[k] as usize];
                if !blank(n) {
                    return true;
                }
                if tableish {
                    return false;
                }
                if pre {
                    return true;
                }
                // The nearest siblings that aren't blank themselves.
                let solid = |&&c: &&NodeId| !blank(&self.nodes[c as usize]);
                let before = children[..k].iter().rev().find(solid).is_none_or(|&c| block(self, c));
                let after = children[k + 1..].iter().find(solid).is_none_or(|&c| block(self, c));
                // Only the first of a run of blanks can show.
                let first = k == 0 || !blank(&self.nodes[children[k - 1] as usize]);
                first && !(before || after)
            })
            .collect();
        let mut k = 0;
        children.retain(|_| {
            k += 1;
            keep[k - 1]
        });
    }

    /// The URL an `<img>` shows: a `srcset` candidate chosen from the
    /// `<source>`s of its `<picture>` before it, or else from its own
    /// `srcset`, or else its `src` (see [`crate::srcset`]).
    fn picture_url(&self, i: usize, width: Option<u32>) -> Option<&str> {
        let dom = self.dom;
        let pick = |n: usize| {
            let set = dom.attr(n, "srcset")?;
            srcset::choose(&srcset::parse(set), width, self.limits)
        };
        let in_picture = dom.nodes[i].parent.filter(|&p| dom.is_element(p, local_name!("picture")));
        if let Some(p) = in_picture {
            let before = dom.nodes[p].children.iter().copied().take_while(|&c| c != i);
            for c in before.filter(|&c| dom.is_element(c, local_name!("source"))).take(16) {
                if srcset::type_ok(dom.attr(c, "type"))
                    && srcset::media_ok(dom.attr(c, "media"), self.limits.picture_width)
                    && let Some(url) = pick(c)
                {
                    return Some(url);
                }
            }
        }
        let src = dom.attr(i, "src");
        let Some(set) = dom.attr(i, "srcset") else { return src };
        let mut cands = srcset::parse(set);
        // As the spec has it, `src` is the 1x candidate when density
        // descriptors don't name one.
        if let Some(src) = src.filter(|s| !s.trim().is_empty())
            && !cands.iter().any(|c| c.width.is_some() || c.density == 1.0)
        {
            cands.push(srcset::Candidate { url: src, width: None, density: 1.0 });
        }
        srcset::choose(&cands, width, self.limits).or(src)
    }

    fn style_of(&self, id: NodeId) -> &Style {
        let set = &self.sets[self.nodes[id as usize].style as usize];
        &self.styles[set[0] as usize]
    }

    /// The node's kind, or `None` to leave the element out.
    fn kind(&self, i: usize, tag: &LocalName, style: &Style) -> Option<Kind> {
        let dom = self.dom;
        let span = |name: &str| -> u16 {
            dom.attr(i, name)
                .and_then(|v| v.trim().parse::<u32>().ok())
                .map(|n| n.clamp(1, self.limits.span as u32) as u16)
                .unwrap_or(1)
        };
        Some(match &**tag {
            "br" => Kind::Break,
            "td" | "th" => Kind::Cell { colspan: span("colspan"), rowspan: span("rowspan") },
            "col" | "colgroup" => Kind::Column { span: span("span") },
            "details" => Kind::Details { open: dom.attr(i, "open").is_some() },
            "dialog" => Kind::Dialog { open: dom.attr(i, "open").is_some(), modal: false },
            _ if self.own_content() && dom.attr(i, "popover").is_some() => Kind::Popover {
                open: false,
                manual: dom.attr(i, "popover").is_some_and(|v| v.trim().eq_ignore_ascii_case("manual")),
            },
            "svg" => {
                use crate::style::SvgFill;
                let size = crate::svg::size(dom, i, style.font_size);
                let fill = style.fill().map(|f| match f {
                    SvgFill::Current => "currentColor".to_string(),
                    SvgFill::None => "none".to_string(),
                    SvgFill::Color(crate::Rgba([r, g, b, a])) => {
                        format!("rgba({r},{g},{b},{})", f32::from(a) / 255.0)
                    }
                });
                // What doesn't fit in the room left is a picture with no source: its label.
                let room = self.limits.inline_svg.saturating_sub(self.svg_bytes.get());
                let src = match crate::svg::markup(dom, i, style.color, fill.as_deref(), size, room) {
                    Some(markup) => {
                        self.svg_bytes.set(self.svg_bytes.get() + markup.len());
                        ImageSrc::Svg(markup)
                    }
                    None => ImageSrc::None,
                };
                let label = dom
                    .attr(i, "aria-label")
                    .map(short)
                    .or_else(|| crate::svg::title(dom, i).map(|t| short(&t)));
                Kind::Image(Image {
                    src,
                    alt: label.unwrap_or_default(),
                    width: size.map(|s| s.0),
                    height: size.map(|s| s.1),
                    background: false,
                })
            }
            "img" => {
                let width = dom.attr(i, "width").and_then(attr_px);
                let height = dom.attr(i, "height").and_then(attr_px);
                let tiny = |l: Length| matches!(l, Length::Px(p) if p <= 1.0);
                // A 1-pixel image is there to report that the message was opened.
                if (width.is_some_and(|w| w <= 1) && height.is_some_and(|h| h <= 1))
                    || (tiny(style.width) && tiny(style.height))
                {
                    return None;
                }
                Kind::Image(Image {
                    src: self
                        .picture_url(i, width)
                        .map(|s| {
                            let s = self.resolve(s);
                            match image_src(&s) {
                                // The page's own pictures in the embedder's
                                // schemes ([`Limits::image_schemes`]): found in
                                // `images` as relative ones are.
                                ImageSrc::None if self.profile == Profile::FirstParty && !self.untrusted => {
                                    scheme_link(&s, self.limits.image_schemes)
                                        .map_or(ImageSrc::None, ImageSrc::Relative)
                                }
                                src => src,
                            }
                        })
                        .unwrap_or(ImageSrc::None),
                    alt: dom.attr(i, "alt").map(short).unwrap_or_default(),
                    width,
                    height,
                    background: false,
                })
            }
            _ => Kind::Element,
        })
    }

    /// Whether what's being added is a first-party page's own content, not
    /// untrusted content in one (`data-untrusted`) or an untrusted page.
    fn own_content(&self) -> bool {
        self.profile == Profile::FirstParty && !self.untrusted
    }

    fn role(&self, i: usize, tag: &LocalName) -> (Role, bool) {
        if let Some(r) = self.dom.attr(i, "role").and_then(|r| aria_role(r, self.dom.attr(i, "aria-level"))) {
            return (r, true);
        }
        let r = match &**tag {
            "p" => Role::Paragraph,
            "h1" => Role::Heading(1),
            "h2" => Role::Heading(2),
            "h3" => Role::Heading(3),
            "h4" => Role::Heading(4),
            "h5" => Role::Heading(5),
            "h6" => Role::Heading(6),
            "a" => Role::Link,
            "ul" | "ol" | "menu" | "dir" | "dl" => Role::List,
            "li" => Role::ListItem,
            "dt" => Role::Term,
            "dd" => Role::Definition,
            "table" => Role::Table,
            "tr" => Role::Row,
            "td" => Role::Cell,
            "th" => match self.dom.attr(i, "scope").map(str::trim) {
                Some(s) if s.eq_ignore_ascii_case("row") => Role::RowHeader,
                _ => Role::ColumnHeader,
            },
            "caption" => Role::Caption,
            "img" | "svg" => Role::Image,
            "blockquote" => Role::Blockquote,
            "pre" | "code" | "kbd" | "samp" => Role::Code,
            "hr" => Role::Separator,
            "nav" => Role::Navigation,
            "main" => Role::Main,
            "article" => Role::Article,
            "header" => Role::Banner,
            "footer" => Role::ContentInfo,
            "aside" => Role::Complementary,
            "section" if self.dom.attr(i, "aria-label").is_some() => Role::Region,
            "figure" => Role::Figure,
            "details" => Role::Group,
            "summary" => Role::Button,
            "button" if self.own_content() => Role::Button,
            "em" => Role::Emphasis,
            "strong" => Role::Strong,
            "del" | "s" | "strike" => Role::Deletion,
            "ins" => Role::Insertion,
            "sub" => Role::Subscript,
            "sup" => Role::Superscript,
            "mark" => Role::Mark,
            _ => Role::Generic,
        };
        (r, false)
    }

    /// `url` resolved against the page's base, if it has one and `url` is
    /// relative; otherwise as it is.
    fn resolve<'u>(&self, url: &'u str) -> std::borrow::Cow<'u, str> {
        match &self.base {
            Some(b) => b.join(url).map_or(std::borrow::Cow::Borrowed(url), std::borrow::Cow::Owned),
            None => std::borrow::Cow::Borrowed(url),
        }
    }

    /// A link's index, or `None` for a scheme that isn't allowed.
    fn link(&mut self, href: &str) -> Option<u32> {
        let resolved = self.resolve(href);
        // A first-party page's own content may also use the embedder's own
        // schemes ([`Limits::link_schemes`]), which the embedder decides what
        // to do with.
        let first_party = self.profile == Profile::FirstParty && !self.untrusted;
        let href = clean_url(&resolved)
            .or_else(|| first_party.then(|| scheme_link(&resolved, self.limits.link_schemes)).flatten())?;
        if let Some(&i) = self.link_keys.get(&href) {
            return Some(i);
        }
        if self.links.len() >= self.limits.links {
            self.truncated = true;
            return None;
        }
        let i = self.links.len() as u32;
        self.link_keys.insert(href.clone(), i);
        self.links.push(href);
        Some(i)
    }

    fn intern(&mut self, styles: &[Style]) -> u16 {
        let ids: Vec<u16> = styles.iter().map(|s| self.style_id(s)).collect();
        if let Some(&i) = self.set_keys.get(&ids) {
            return i;
        }
        let i = self.sets.len() as u16;
        self.sets.push(ids.clone());
        self.set_keys.insert(ids, i);
        i
    }

    /// The index of a style among those kept, keeping it if it's new.
    fn style_id(&mut self, s: &Style) -> u16 {
        // A NaN would never be `==` to the style kept for it.
        #[allow(clippy::eq_op)]
        if s != s {
            return self.style_id_by_text(s);
        }
        let mut h = FxHasher::default();
        s.hash_key(&mut h);
        let hash = h.finish();
        if let Some(ids) = self.style_hashes.get(&hash)
            && let Some(&i) = ids.iter().find(|&&i| self.styles[i as usize] == *s)
        {
            return i;
        }
        if self.styles.len() >= self.limits.styles {
            // Out of room: the closest thing kept is the first style.
            self.truncated = true;
            return 0;
        }
        let i = self.styles.len() as u16;
        self.styles.push(s.clone());
        self.style_hashes.entry(hash).or_default().push(i);
        i
    }

    /// [`Self::style_id`] for a style that isn't `==` to itself: by its
    /// `Debug` text, which tells NaNs alike.
    fn style_id_by_text(&mut self, s: &Style) -> u16 {
        use std::fmt::Write;
        self.key.clear();
        write!(self.key, "{s:?}").expect("writing to a String");
        if let Some(&i) = self.style_keys.get(self.key.as_str()) {
            return i;
        }
        if self.styles.len() >= self.limits.styles {
            self.truncated = true;
            return 0;
        }
        let i = self.styles.len() as u16;
        self.styles.push(s.clone());
        self.style_keys.insert(self.key.clone(), i);
        i
    }

    /// The element's computed style in each band, under a parent styled
    /// `parent`: style set `parent_set`, if it's known.
    fn compute(&self, i: usize, parent: &[Style], parent_set: Option<u16>) -> Rc<[Style]> {
        self.compute_as(i, None, parent, parent_set)
    }

    /// The styles of element `i`, or of its `::before` or `::after` box
    /// (whose parent is the element).
    fn compute_as(
        &self,
        i: usize,
        generated: Option<PseudoElement>,
        parent: &[Style],
        parent_set: Option<u16>,
    ) -> Rc<[Style]> {
        let dom = self.dom;
        let tag: &str = match generated {
            Some(_) => "",
            None => dom.tag(i).map_or("", |t| t),
        };
        // Everything the styles depend on but the parent's: what a cascade
        // that's been worked out before can be found again by.
        let attributes = if generated.is_some() { Vec::new() } else { self.attribute_decls(i, tag) };
        let parent_of = |n: usize| dom.nodes[n].parent;
        let matched = self.matching(i, generated, &parent_of);
        // A first-party page's own elements get flexbox and the like, and so
        // do a web page's; untrusted content in a first-party page (a web
        // page can't mark any), and untrusted documents, don't.
        let page_styles = match self.profile {
            Profile::Untrusted => false,
            Profile::FirstParty => !self.untrusted && dom.attr(i, "data-untrusted").is_none(),
            Profile::Web => true,
        };
        // A web page's form's buttons too: the embedder draws them (a
        // reset or plain button does nothing, and stays text).
        let buttons = tag == "button"
            && (self.own_content()
                || self.in_web_form()
                    && generated.is_none()
                    && dom.attr(i, "type").is_none_or(|t| t.trim().eq_ignore_ascii_case("submit")));
        // Checkboxes and radios are small squares; other inputs are fields.
        let check = tag == "input"
            && generated.is_none()
            && dom
                .attr(i, "type")
                .is_some_and(|t| matches!(t.trim().to_ascii_lowercase().as_str(), "checkbox" | "radio"));
        // The tag, or what the browser's own sheet styles the element as.
        let ua = match generated {
            Some(which) => which.name(),
            None if check => "input:check",
            None => tag,
        };
        let parent_legacy = self.legacy_align.last().copied().unwrap_or(0);
        let inline = if generated.is_some() { None } else { dom.attr(i, "style") };
        let parent_vars = self.vars.clone();
        // The census counts every element's declarations, so it works each
        // out. Past the style limit, unequal styles share a set.
        let share = parent_set.is_some() && self.counting.is_none() && !self.truncated;
        let key = Cascade {
            parent: parent_set.unwrap_or(0),
            tag: ua,
            attributes: &attributes,
            rules: matched.iter().map(|&(ri, _, spec)| (ri, spec)).collect(),
            inline,
            page_styles,
            buttons,
            parent_legacy,
            vars: parent_vars.as_ref().map_or(0, |v| v.id),
        };
        let hash = share.then(|| key.hash());
        self.computed_shared.set(None);
        if let Some(hash) = hash
            && let Some(seen) = self.shared.borrow().get(&hash)
            && let Some((n, c)) = seen.iter().enumerate().find(|(_, c)| c.is(&key))
        {
            self.computed_shared.set(Some((hash, n)));
            self.computed_legacy.set(c.legacy);
            *self.computed_background.borrow_mut() = c.background.clone();
            *self.computed_vars.borrow_mut() = c.vars.clone();
            return c.styles.clone();
        }
        fn plain<'r>(origin: Origin, name: Cow<'r, str>, value: Cow<'r, str>) -> Declared<'r> {
            Declared {
                origin,
                important: false,
                layer: css::UNLAYERED,
                specificity: 0,
                order: 0,
                name,
                value,
                needs: Needs::default(),
                media: None,
            }
        }
        let mut decls: Vec<Declared> = Vec::new();
        // Buttons are drawn as buttons only in a first-party page's own
        // content, where they can do something (#710).
        let defaults = if tag == "button" && !buttons { &[] } else { browser_defaults(ua) };
        for (n, v) in defaults {
            decls.push(plain(Origin::Browser, n[..].into(), v[..].into()));
        }
        for (n, v) in &attributes {
            decls.push(plain(Origin::Attribute, n[..].into(), v[..].into()));
        }
        for &(ri, rule, spec) in &matched {
            for d in &rule.decls {
                decls.push(Declared {
                    origin: Origin::Sheet,
                    important: d.important,
                    layer: if d.important { css::UNLAYERED - rule.layer } else { rule.layer },
                    specificity: spec,
                    order: ri,
                    name: Cow::Borrowed(&d.name),
                    value: Cow::Borrowed(&d.value),
                    needs: d.needs,
                    media: rule.media.as_ref(),
                });
            }
        }
        if let Some(inline) = inline {
            for d in css::parse_decls(inline) {
                decls.push(Declared {
                    important: d.important,
                    needs: d.needs,
                    ..plain(Origin::Inline, d.name.into(), d.value.into())
                });
            }
        }
        // The cascade: importance, then origin (an important inline declaration
        // beats an important rule), then layer, specificity and order. The sort is
        // stable, so declarations in one place keep the order they were written in.
        decls.sort_by_key(|d| (d.important, d.origin, d.layer, d.specificity, d.order));
        if dom.quirks {
            for d in decls.iter_mut().filter(|d| d.name == "font-size") {
                if let Some(px) = unitless_length(&d.value) {
                    d.value = px.into();
                }
            }
        }
        // Custom properties first: the rest may use them.
        let vars = if decls.iter().any(|d| d.name.starts_with("--")) {
            let own = self.band_vars(&decls, parent_vars.as_deref());
            decls.retain(|d| !d.name.starts_with("--"));
            Some(own)
        } else {
            parent_vars
        };
        *self.computed_vars.borrow_mut() = vars.clone();
        // `vw` in `width` and its kin is a share of the containing block, as
        // it's mostly the whole view there, unless a margin in `vw` moves
        // the box out of it.
        let share = !decls.iter().any(|d| d.needs.view && d.name.starts_with("margin"));
        if let Some(c) = &self.counting {
            let mut c = c.borrow_mut();
            let last = self.bands.len() - 1;
            for d in decls.iter().filter(|d| d.origin != Origin::Browser) {
                match self.ready(d, last, vars.as_deref(), share) {
                    Ready::Value(v) => c.declaration(&d.name, &v),
                    Ready::Invalid | Ready::Unread => c.declaration(&d.name, &d.value),
                }
            }
        }
        // `parent` is the parent's style in the same width band: for `em` and
        // percentages of its font size, and for `inherit` and `unset`.
        let apply = |s: &mut Style, name: &str, value: &str, parent: &Style| {
            if let Some(wide) = style::wide_keyword(value) {
                s.apply_wide(name, wide, parent)
            } else if page_styles {
                s.apply_first_party(name, value, parent.font_size)
            } else {
                s.apply(name, value, parent.font_size)
            }
        };
        let mut legacy_bands = 0u64;
        let mut background: Option<String> = None;
        // Whether `band`'s style is the one before it's: mostly it is.
        let fixed = !decls.iter().any(|d| d.needs.any());
        let legacy_in = |band: usize| parent_legacy & 1u64.checked_shl(band as u32).unwrap_or(0) != 0;
        let as_before = |band: usize| {
            let (Some(&width), true) = (self.bands.get(band), fixed) else { return false };
            let before = self.bands[band - 1];
            legacy_in(band) == legacy_in(band - 1)
                && decls.iter().filter_map(|d| d.media).all(|m| m.applies(width) == m.applies(before))
                && parent.get(band) == parent.get(band - 1)
        };
        // The next band's style, when it's the same as the last one's.
        let mut next: Option<Style> = None;
        let styles: Rc<[Style]> = self
            .bands
            .iter()
            .zip(parent)
            .enumerate()
            .map(|(band, (&width, p))| {
                let bit = 1u64.checked_shl(band as u32).unwrap_or(0);
                let mut legacy = legacy_in(band);
                if let Some(s) = next.take() {
                    if legacy_bands & (bit >> 1) != 0 {
                        legacy_bands |= bit;
                    }
                    next = as_before(band + 1).then(|| s.clone());
                    return s;
                }
                let mut s = p.inherit();
                let applies = |d: &&Declared| d.media.is_none_or(|m| m.applies(width));
                let sizes = |d: &&Declared| matches!(&*d.name, "font-size" | "font" | "direction");
                // Font sizes first: other lengths in `em` depend on them. And
                // the direction: logical sides (`padding-inline-start`) do.
                for d in decls.iter().filter(applies).filter(sizes) {
                    match self.ready(d, band, vars.as_deref(), share) {
                        Ready::Value(v) => apply(&mut s, &d.name, &v, p),
                        Ready::Invalid => s.apply_wide(&d.name, style::Wide::Unset, p),
                        Ready::Unread => {}
                    }
                }
                let mut picture = None;
                // A mask's declarations, as those of the background picture
                // it's kept as, in order.
                let mut masks: Vec<(&'static str, String)> = Vec::new();
                for d in decls.iter().filter(applies).filter(|d| !sizes(d)) {
                    let v = match self.ready(d, band, vars.as_deref(), share) {
                        Ready::Value(v) => v,
                        Ready::Invalid => {
                            s.apply_wide(&d.name, style::Wide::Unset, p);
                            continue;
                        }
                        Ready::Unread => continue,
                    };
                    apply(&mut s, &d.name, &v, p);
                    if let Some(u) = style::background_url(&d.name, &v) {
                        picture = u.map(str::to_string);
                    }
                    if page_styles && let Some(as_background) = style::mask_property(&d.name) {
                        masks.push((as_background, v.to_string()));
                    }
                    if d.name == "text-align"
                        && let Some(l) = legacy_text_align(&v)
                    {
                        legacy = l;
                    }
                }
                let mask = masks.iter().rev().find_map(|(name, v)| style::background_url(name, v));
                if let Some(Some(mask)) = mask {
                    // A box with a mask shows only where the mask's picture
                    // is opaque: an icon cut out of its background colour.
                    // The picture is kept as its background, tinted with
                    // that colour. A box with a picture or a gradient of
                    // its own to cut, or no colour, shows nothing: better
                    // than a solid square.
                    let tint = s.background;
                    let plain = picture.is_none() && s.extras.as_ref().is_none_or(|e| e.gradient.is_none());
                    let mask = mask.to_string();
                    s.apply_first_party("background", "none", p.font_size);
                    picture = None;
                    if plain && tint.0[3] > 0 {
                        for (name, v) in &masks {
                            // What a mask has and a background hasn't.
                            let v = v
                                .split_ascii_whitespace()
                                .filter(|w| {
                                    !matches!(
                                        w.to_ascii_lowercase().as_str(),
                                        "alpha"
                                            | "luminance"
                                            | "match-source"
                                            | "add"
                                            | "subtract"
                                            | "intersect"
                                            | "exclude"
                                            | "no-clip"
                                    )
                                })
                                .collect::<Vec<_>>()
                                .join(" ");
                            s.apply_first_party(name, &v, p.font_size);
                        }
                        s.set_mask(tint);
                        picture = Some(mask);
                    }
                }
                if tag == "table" && legacy {
                    // Blink: tables never take `-webkit-center` and its kin
                    // from outside, so `<td align="center">` centres the
                    // table, not the text in its cells.
                    s.text_align = TextAlign::Start;
                    legacy = false;
                }
                if legacy {
                    legacy_bands |= bit;
                }
                background = background.take().or(picture);
                if !page_styles && s.extras.is_some() {
                    // `box-shadow: inherit` in untrusted content in a
                    // first-party page: what it would take isn't its to have.
                    s.extras = None;
                }
                s.finish();
                next = as_before(band + 1).then(|| s.clone());
                s
            })
            .collect();
        self.computed_legacy.set(legacy_bands);
        *self.computed_background.borrow_mut() = background.clone();
        if let Some(hash) = hash {
            let mut shared = self.shared.borrow_mut();
            if shared.len() < MAX_SHARED {
                let seen = shared.entry(hash).or_default();
                self.computed_shared.set(Some((hash, seen.len())));
                seen.push(Computed {
                    tag: ua.to_string(),
                    attributes: attributes.clone(),
                    rules: key.rules,
                    inline: inline.map(str::to_string),
                    page_styles,
                    buttons,
                    parent_legacy,
                    parent: key.parent,
                    styles: styles.clone(),
                    legacy: legacy_bands,
                    background,
                    parent_vars: key.vars,
                    vars,
                    set: std::cell::Cell::new(None),
                });
            }
        }
        styles
    }

    /// The custom properties `decls` (in the cascade's order) give an element,
    /// in each band, over its parent's.
    fn band_vars(&self, decls: &[Declared], parent: Option<&BandVars>) -> Rc<BandVars> {
        type Own<'a> = Vec<(&'a str, &'a str)>;
        let none = Rc::<Vars>::default();
        let mut budget = self.var_budget.get();
        let mut bands: Vec<Rc<Vars>> = Vec::with_capacity(self.bands.len());
        // What the last band's were made from: the next's are mostly the same.
        let mut last: Option<(Own, &Rc<Vars>)> = None;
        for (b, &width) in self.bands.iter().enumerate() {
            let above = parent.and_then(|p| p.bands.get(b)).unwrap_or(&none);
            let own: Own = decls
                .iter()
                .filter(|d| d.name.starts_with("--") && d.media.is_none_or(|m| m.applies(width)))
                .map(|d| (&*d.name, &*d.value))
                .collect();
            let same = last.as_ref().is_some_and(|(o, p)| *o == own && Rc::ptr_eq(p, above));
            let made = match bands.last() {
                Some(v) if same => v.clone(),
                _ => Rc::new(Vars::declare(&own, above, &mut budget)),
            };
            bands.push(made);
            last = Some((own, above));
        }
        self.var_budget.set(budget);
        let id = self.next_vars.get();
        self.next_vars.set(id + 1);
        Rc::new(BandVars { id, bands })
    }

    /// `d`'s value as it's read in band `band`, with its `var()`s and the
    /// units of the view and the root worked out.
    #[inline(always)]
    fn ready<'d>(&self, d: &'d Declared, band: usize, vars: Option<&BandVars>, share: bool) -> Ready<'d> {
        if !d.needs.any() {
            return Ready::Value(Cow::Borrowed(&d.value));
        }
        self.make_ready(d, band, vars, share)
    }

    #[inline(never)]
    fn make_ready<'d>(
        &self,
        d: &'d Declared,
        band: usize,
        vars: Option<&BandVars>,
        share: bool,
    ) -> Ready<'d> {
        let mut value = Cow::Borrowed(&*d.value);
        let mut needs = d.needs;
        if needs.vars {
            let mut budget = self.var_budget.get();
            let none = Vars::default();
            let vars = vars.and_then(|v| v.bands.get(band)).map_or(&none, |v| v);
            let made = values::with_vars(&value, vars, &mut budget);
            self.var_budget.set(budget);
            let Some(made) = made else {
                // One the page never declares is from a sheet that isn't here
                // (one that didn't come, or an `@import`): a browser would
                // have it, so what was there before stays.
                let here = |name: &str| self.declared_vars.contains(name);
                return if values::var_names(&d.value).all(here) { Ready::Invalid } else { Ready::Unread };
            };
            needs = Needs::of(&made);
            value = Cow::Owned(made);
        }
        let rem = self.root_sizes.get(band).copied().unwrap_or(16.0);
        if needs.view || (needs.rem && rem != 16.0) {
            // Nothing scrolls inside a page, so a box held to the view's
            // height would cut its content off.
            if needs.view && matches!(&*d.name, "height" | "max-height" | "block-size" | "max-block-size") {
                return Ready::Unread;
            }
            let next = self.bands.get(band + 1).copied().unwrap_or(u32::MAX);
            let sizes = Sizes {
                width: self.bands[band].max(LEAST_VIEW.min(next)) as f32,
                height: VIEW_HEIGHT,
                rem,
                share: share && matches!(&*d.name, "width" | "min-width" | "max-width"),
            };
            let made = values::with_sizes(&value, &sizes).into_owned();
            value = Cow::Owned(made);
        }
        Ready::Value(value)
    }

    /// The rules with a selector matching `i`: (rule index, rule, the highest
    /// specificity among its matching selectors).
    fn matching(
        &self,
        i: usize,
        generated: Option<PseudoElement>,
        parent: &dyn Fn(usize) -> Option<usize>,
    ) -> Vec<(usize, &Rule, u32)> {
        let dom = self.dom;
        let index = if generated.is_some() { &self.generated } else { &self.index };
        // Candidate rules, in the order the keys were always looked up in:
        // `*`, the tag, the id, then each class.
        let mut lists: Vec<&[(usize, usize, u64)]> = Vec::with_capacity(8);
        lists.push(&index.all);
        if let Some(t) = dom.tag(i) {
            lists.push(index.tags.get(&**t).map_or(&[], Vec::as_slice));
        }
        if let Some(id) = dom.attr(i, "id") {
            lists.push(index.ids.get(id).map_or(&[], Vec::as_slice));
        }
        if let Some(classes) = dom.attr(i, "class") {
            lists.extend(
                classes
                    .split_ascii_whitespace()
                    .take(32)
                    .map(|c| index.classes.get(c).map_or(&[][..], Vec::as_slice)),
            );
        }
        let above = self.ancestor_bits(i, parent);
        let hovered = self.hovered.borrow();
        let focused = self.focused.get();
        let state = |el: usize| {
            (if hovered.contains(&el) { selector::HOVER } else { 0 })
                | (if focused == Some(el) { selector::FOCUS } else { 0 })
        };
        let page = Page { dom, matcher: &self.matcher, parent, state: &state };
        let mut best: Vec<(usize, u32)> = Vec::new();
        for list in lists {
            for &(ri, si, need) in list {
                if need & !above != 0 {
                    continue;
                }
                let left = self.budget.get();
                if left == 0 {
                    break;
                }
                self.budget.set(left - 1);
                let sel = &self.rules[ri].selectors[si];
                if sel.pseudo != generated {
                    continue;
                }
                if sel.matches(&page, i) {
                    best.push((ri, sel.specificity()));
                }
            }
        }
        // Each rule once, with the highest specificity it matched by.
        best.sort_unstable_by(|a, b| a.0.cmp(&b.0).then(b.1.cmp(&a.1)));
        best.dedup_by_key(|m| m.0);
        best.into_iter().map(|(ri, s)| (ri, &self.rules[ri], s)).collect()
    }

    /// The bits of the ids, classes and tags of every ancestor of `i`.
    fn ancestor_bits(&self, i: usize, parent: &dyn Fn(usize) -> Option<usize>) -> u64 {
        let dom = self.dom;
        let own = |p: usize| {
            let mut bits = 0u64;
            if let Some(t) = dom.tag(p) {
                bits |= selector::key_bit(b't', t);
            }
            if let Some(id) = dom.attr(p, "id") {
                bits |= selector::key_bit(b'#', id);
            }
            for c in dom.attr(p, "class").unwrap_or("").split_ascii_whitespace().take(32) {
                bits |= selector::key_bit(b'.', c);
            }
            bits
        };
        let mut above = self.above.borrow_mut();
        if let Some(b) = above[i] {
            return b;
        }
        // Mostly the parent's are known: it was styled first.
        if let Some(p) = parent(i)
            && let Some(b) = above[p]
        {
            let bits = b | own(p);
            above[i] = Some(bits);
            return bits;
        }
        // Up to the nearest ancestor already worked out, then back down.
        let mut path = Vec::new();
        let mut n = i;
        let mut bits = loop {
            if let Some(b) = above[n] {
                break b;
            }
            match parent(n) {
                Some(p) => {
                    path.push(n);
                    n = p;
                }
                None => {
                    above[n] = Some(0);
                    break 0;
                }
            }
        };
        for &c in path.iter().rev() {
            let p = parent(c).expect("walked up through it");
            bits |= own(p);
            above[c] = Some(bits);
        }
        bits
    }

    /// Legacy attributes as the declarations they stand for.
    fn attribute_decls(&self, i: usize, tag: &str) -> Vec<(&'static str, String)> {
        let dom = self.dom;
        let mut out = Vec::new();
        let attr = |n: &str| dom.attr(i, n).map(str::trim).filter(|v| !v.is_empty());
        let first_party =
            self.profile == Profile::FirstParty && !self.untrusted && dom.attr(i, "data-untrusted").is_none();
        if tag == "a"
            && let Some(h) = attr("href")
            && (clean_url_text(h).is_some()
                || first_party && scheme_link(h, self.limits.link_schemes).is_some())
        {
            out.push(("color", self.link_color.clone().unwrap_or_else(|| "#0000ee".into())));
            out.push(("text-decoration", "underline".into()));
        }
        if let Some(c) = attr("bgcolor") {
            out.push(("background-color", legacy_color(c)));
        }
        // HTML's `background` on a table or a cell: its picture.
        if matches!(tag, "table" | "td" | "th")
            && let Some(u) = attr("background").map(str::trim).filter(|u| !u.is_empty())
        {
            out.push(("background-image", format!("url({u})")));
        }
        if tag == "body"
            && let Some(c) = attr("text")
        {
            out.push(("color", legacy_color(c)));
        }
        if matches!(tag, "table" | "td" | "th" | "col" | "colgroup" | "img" | "hr" | "pre" | "iframe")
            && let Some(w) = attr("width").and_then(style::attr_length)
        {
            out.push(("width", length_text(w)));
        }
        if matches!(tag, "table" | "td" | "th" | "tr" | "img")
            && let Some(h) = attr("height").and_then(style::attr_length)
        {
            out.push(("height", length_text(h)));
        }
        if let Some(v) = attr("align") {
            // Room for a `-webkit-` prefix (below), without growing it.
            let mut a = String::with_capacity(v.len() + "-webkit-".len());
            a.push_str(v);
            a.make_ascii_lowercase();
            match tag {
                "table" if a == "center" => {
                    out.push(("margin-left", "auto".into()));
                    out.push(("margin-right", "auto".into()));
                }
                // `align=left` and `align=right` float a picture or a table
                // (HTML's rendering section, 15.4.3 and 15.3.8).
                "img" | "table" if a == "left" || a == "right" => {
                    out.push(("float", a));
                }
                "img" => {
                    if let Some(v) = style::vertical_align(&a) {
                        out.push(("vertical-align", format!("{v:?}").to_ascii_lowercase()));
                    }
                }
                "table" => {}
                _ => {
                    // As Blink reads it: `-webkit-center` and its kin, which
                    // a table inside resets to `start`.
                    let legacy = match style::text_align_attr(&a) {
                        Some(TextAlign::Center) => Some("-webkit-center"),
                        Some(TextAlign::Left) => Some("-webkit-left"),
                        Some(TextAlign::Right) => Some("-webkit-right"),
                        _ => None,
                    };
                    if let Some(l) = legacy {
                        // In the attribute's own buffer: no allocation.
                        a.clear();
                        a.push_str(l);
                        out.push(("text-align", a));
                    } else if style::text_align_attr(&a).is_some() {
                        out.push(("text-align", a));
                    }
                }
            }
        }
        if matches!(tag, "td" | "th") {
            // `valign` on the cell, else its row, else its row group.
            let mut at = Some(i);
            for _ in 0..3 {
                let Some(n) = at else { break };
                if let Some(v) = dom.attr(n, "valign") {
                    out.push(("vertical-align", v.trim().to_ascii_lowercase()));
                    break;
                }
                at = dom.nodes[n].parent;
            }
            if attr("nowrap").is_some() || dom.attr(i, "nowrap").is_some() {
                out.push(("white-space", "nowrap".into()));
            }
            if let Some(table) = self.table_of(i) {
                if let Some(p) = dom.attr(table, "cellpadding").and_then(attr_px) {
                    out.push(("padding", format!("{p}px")));
                }
                if dom.attr(table, "border").and_then(attr_px).is_some_and(|b| b > 0) {
                    out.push(("border", "1px solid #808080".into()));
                }
            }
        }
        if tag == "table" {
            if let Some(b) = attr("border").and_then(attr_px) {
                out.push(("border", format!("{b}px solid #808080")));
            }
            if let Some(s) = attr("cellspacing").and_then(attr_px) {
                out.push(("border-spacing", format!("{s}px")));
            }
        }
        if tag == "img"
            && let Some(b) = attr("border").and_then(attr_px)
        {
            out.push(("border", format!("{b}px solid")));
        }
        if tag == "font" {
            if let Some(c) = attr("color") {
                out.push(("color", legacy_color(c)));
            }
            if let Some(f) = attr("face") {
                out.push(("font-family", f.to_string()));
            }
            if let Some(s) = attr("size").and_then(font_size_attr) {
                out.push(("font-size", format!("{s}px")));
            }
        }
        if tag == "hr"
            && let Some(c) = attr("color")
        {
            out.push(("border-color", legacy_color(c)));
        }
        if matches!(tag, "ol" | "ul" | "li")
            && let Some(t) = attr("type")
        {
            let style = match t {
                "1" => "decimal",
                "a" => "lower-alpha",
                "A" => "upper-alpha",
                "i" => "lower-roman",
                "I" => "upper-roman",
                t => match t.to_ascii_lowercase().as_str() {
                    "disc" => "disc",
                    "circle" => "circle",
                    "square" => "square",
                    _ => "",
                },
            };
            if !style.is_empty() {
                out.push(("list-style-type", style.into()));
            }
        }
        if let Some(d) = attr("dir") {
            out.push(("direction", d.to_ascii_lowercase()));
        }
        out
    }

    /// The table a cell belongs to: up through its row and row group.
    fn table_of(&self, cell: usize) -> Option<usize> {
        let mut at = self.dom.nodes[cell].parent;
        for _ in 0..3 {
            let n = at?;
            if self.dom.is_element(n, local_name!("table")) {
                return Some(n);
            }
            at = self.dom.nodes[n].parent;
        }
        None
    }

    /// Leaves out nodes no longer in the tree (whitespace dropped after it was
    /// made), numbering the rest in document order so children follow parents.
    fn compact(&mut self) {
        let mut order = Vec::with_capacity(self.nodes.len());
        let mut stack = vec![0 as NodeId];
        while let Some(n) = stack.pop() {
            order.push(n);
            stack.extend(self.nodes[n as usize].children.iter().rev());
        }
        if order.len() == self.nodes.len() {
            return;
        }
        let mut new_id = vec![NodeId::MAX; self.nodes.len()];
        for (new, &old) in order.iter().enumerate() {
            new_id[old as usize] = new as NodeId;
        }
        let mut old_nodes: Vec<Option<Node>> =
            std::mem::take(&mut self.nodes).into_iter().map(Some).collect();
        self.nodes = order
            .iter()
            .map(|&old| {
                let mut n = old_nodes[old as usize].take().expect("each node once");
                for c in &mut n.children {
                    *c = new_id[*c as usize];
                }
                n
            })
            .collect();
        self.elements.retain_mut(|(_, id)| {
            *id = new_id[*id as usize];
            *id != NodeId::MAX
        });
        // Commands go with their buttons, and with them if they're gone.
        self.commands.retain_mut(|(id, _)| {
            *id = new_id[*id as usize];
            *id != NodeId::MAX
        });
        self.commands.sort_by_key(|c| c.0);
        self.hosts.retain_mut(|h| {
            h.node = new_id[h.node as usize];
            h.node != NodeId::MAX
        });
        self.hosts.sort_by_key(|h| h.node);
        self.forms.retain_mut(|f| {
            f.node = new_id[f.node as usize];
            f.node != NodeId::MAX
        });
        self.forms.sort_by_key(|f| f.node);
        // Controls go with their elements and their forms.
        let forms = &self.forms;
        self.controls.retain_mut(|c| {
            c.node = new_id[c.node as usize];
            c.form = new_id[c.form as usize];
            c.node != NodeId::MAX && forms.binary_search_by_key(&c.form, |f| f.node).is_ok()
        });
        self.controls.sort_by_key(|c| c.node);
    }

    /// `aria-labelledby`: the named elements' text becomes the label.
    fn resolve_labels(&mut self) {
        let mut by_anchor: HashMap<&str, NodeId> = HashMap::new();
        for (i, n) in self.nodes.iter().enumerate() {
            if let Some(a) = &n.anchor {
                by_anchor.entry(a.as_str()).or_insert(i as NodeId);
            }
        }
        let mut labels = Vec::new();
        for (id, ids) in &self.labelled_by {
            let mut label = String::new();
            for want in ids.split_ascii_whitespace().take(8) {
                if let Some(&n) = by_anchor.get(want) {
                    let mut t = String::new();
                    text_of(&self.nodes, n, &mut t);
                    if !label.is_empty() && !t.is_empty() {
                        label.push(' ');
                    }
                    label.push_str(t.trim());
                }
            }
            if !label.is_empty() {
                labels.push((*id, label.chars().take(1000).collect::<String>()));
            }
        }
        for (id, label) in labels {
            self.nodes[id as usize].label = Some(label);
        }
    }

    /// Tables with no header cells and no caption only place things, as
    /// nearly every email's are: they and their rows and cells are read as
    /// their contents.
    fn mark_layout_tables(&mut self) {
        for t in 0..self.nodes.len() {
            // `role="presentation"` on a table makes it a layout table too.
            let presented = self.nodes[t].role == Role::Presentation
                && self.explicit_role[t]
                && self.style_of(t as NodeId).display == Display::Table;
            if !presented && (self.nodes[t].role != Role::Table || self.explicit_role[t]) {
                continue;
            }
            let mut parts = Vec::new();
            let mut data = false;
            let mut stack: Vec<NodeId> = self.nodes[t].children.clone();
            while let Some(n) = stack.pop() {
                let node = &self.nodes[n as usize];
                match node.role {
                    // A nested table answers for itself.
                    Role::Table | Role::LayoutTable => continue,
                    Role::ColumnHeader | Role::RowHeader | Role::Caption => data = true,
                    Role::Row | Role::Cell => parts.push(n),
                    _ => {}
                }
                if matches!(node.kind, Kind::Element | Kind::Cell { .. }) {
                    stack.extend(node.children.iter().copied());
                }
            }
            if !data || presented {
                if !presented {
                    self.nodes[t].role = Role::LayoutTable;
                }
                for p in parts {
                    if !self.explicit_role[p as usize] {
                        self.nodes[p as usize].role = Role::Presentation;
                    }
                }
            }
        }
    }
}

fn text_of(nodes: &[Node], id: NodeId, out: &mut String) {
    let n = &nodes[id as usize];
    match &n.kind {
        Kind::Text(t) => out.push_str(t),
        Kind::Image(img) => out.push_str(&img.alt),
        _ => {
            for &c in &n.children {
                text_of(nodes, c, out);
            }
        }
    }
}

/// Rules by the key of their selectors' last compounds: its id, else its
/// first class, else its tag; the rest (`*`) match any element. Values are
/// (rule, selector, ancestor bits).
#[derive(Default)]
struct RuleIndex {
    all: Vec<(usize, usize, u64)>,
    tags: FxHashMap<String, Vec<(usize, usize, u64)>>,
    ids: FxHashMap<String, Vec<(usize, usize, u64)>>,
    classes: FxHashMap<String, Vec<(usize, usize, u64)>>,
}

impl RuleIndex {
    /// Where selector `s` goes.
    fn bucket(&mut self, s: &Selector) -> &mut Vec<(usize, usize, u64)> {
        let Some((_, last)) = s.parts.last() else { return &mut self.all };
        if let Some(id) = &last.id {
            self.ids.entry(id.clone()).or_default()
        } else if let Some(c) = last.classes.first() {
            self.classes.entry(c.clone()).or_default()
        } else if let Some(t) = last.tag.as_ref().filter(|t| *t != "*") {
            self.tags.entry(t.clone()).or_default()
        } else {
            &mut self.all
        }
    }
}

/// The text a `content` value gives: its strings and `attr()`s, joined.
/// `None` for `none` and `normal`, which make no box.
fn content_text(value: &str, attr: &dyn Fn(&str) -> Option<String>) -> Option<String> {
    // After a `/` comes text for screen readers only.
    let value = css::split_outside(value, '/').first()?.trim();
    let mut out = String::new();
    let mut rest = value;
    if rest.is_empty() || rest.eq_ignore_ascii_case("none") || rest.eq_ignore_ascii_case("normal") {
        return None;
    }
    while !rest.is_empty() {
        let first = rest.chars().next()?;
        if first == '"' || first == '\'' {
            let mut chars = rest[1..].char_indices();
            let mut end = None;
            while let Some((at, c)) = chars.next() {
                match c {
                    c if c == first => {
                        end = Some(at);
                        break;
                    }
                    '\\' => {
                        // An escape: up to six hex digits and one space after
                        // them, or the character itself.
                        let mut code = 0u32;
                        let mut digits = 0;
                        let mut ahead = chars.clone();
                        while digits < 6
                            && let Some((_, h)) = ahead.next()
                            && let Some(d) = h.to_digit(16)
                        {
                            code = code * 16 + d;
                            digits += 1;
                            chars.next();
                        }
                        if digits > 0 {
                            let mut ahead = chars.clone();
                            if ahead.next().is_some_and(|(_, c)| c == ' ') {
                                chars.next();
                            }
                            out.push(char::from_u32(code).filter(|&c| c != '\0').unwrap_or('\u{fffd}'));
                        } else if let Some((_, c)) = chars.next()
                            && c != '\n'
                        {
                            out.push(c);
                        }
                    }
                    c => out.push(c),
                }
            }
            rest = rest[1 + end? + 1..].trim_start();
        } else if let Some(inside) = rest.strip_prefix("attr(") {
            let close = inside.find(')')?;
            let name = inside[..close].split(',').next()?.trim().to_ascii_lowercase();
            out.push_str(&attr(&name).unwrap_or_default());
            rest = inside[close + 1..].trim_start();
        } else {
            // What isn't text (a picture, a counter, quotes) adds none, but
            // the box is still made, as in a browser.
            let word = rest.find(|c: char| c.is_whitespace() || c == '(').unwrap_or(rest.len());
            let end = match rest[word..].starts_with('(') {
                true => word + css::closing_paren(&rest[word + 1..])? + 2,
                false => word,
            };
            if end == 0 {
                return None;
            }
            rest = rest[end..].trim_start();
        }
    }
    Some(out)
}

/// The browser's own style sheet, as declarations for each element.
fn browser_defaults(tag: &str) -> &'static [(&'static str, &'static str)] {
    const BLOCK: &[(&str, &str)] = &[("display", "block")];
    match tag {
        "html" | "div" | "section" | "article" | "header" | "footer" | "main" | "nav" | "aside"
        | "address" | "figcaption" | "form" | "details" | "summary" | "legend" | "fieldset" | "hgroup"
        | "search" | "optgroup" => BLOCK,
        "body" => &[("display", "block"), ("margin", "8px")],
        "center" => &[("display", "block"), ("text-align", "-webkit-center")],
        "p" => &[("display", "block"), ("margin", "1em 0")],
        "h1" => {
            &[("display", "block"), ("font-size", "2em"), ("font-weight", "bold"), ("margin", "0.67em 0")]
        }
        "h2" => {
            &[("display", "block"), ("font-size", "1.5em"), ("font-weight", "bold"), ("margin", "0.83em 0")]
        }
        "h3" => {
            &[("display", "block"), ("font-size", "1.17em"), ("font-weight", "bold"), ("margin", "1em 0")]
        }
        "h4" => &[("display", "block"), ("font-weight", "bold"), ("margin", "1.33em 0")],
        "h5" => {
            &[("display", "block"), ("font-size", "0.83em"), ("font-weight", "bold"), ("margin", "1.67em 0")]
        }
        "h6" => {
            &[("display", "block"), ("font-size", "0.67em"), ("font-weight", "bold"), ("margin", "2.33em 0")]
        }
        "ul" | "menu" | "dir" => &[
            ("display", "block"),
            ("margin", "1em 0"),
            ("padding-inline-start", "40px"),
            ("list-style-type", "disc"),
        ],
        "ol" => &[
            ("display", "block"),
            ("margin", "1em 0"),
            ("padding-inline-start", "40px"),
            ("list-style-type", "decimal"),
        ],
        "li" => &[("display", "list-item")],
        // Form controls, kept only in a first-party page's own forms (#1044):
        // as Chrome sizes them, near enough. The host draws the widget.
        "input" | "select" => &[
            ("display", "inline-block"),
            ("box-sizing", "border-box"),
            ("width", "160px"),
            ("height", "24px"),
            ("border", "1px solid #767676"),
            ("border-radius", "3px"),
            ("background-color", "#fff"),
            ("font-size", "13.333px"),
            ("vertical-align", "middle"),
        ],
        "input:check" => &[
            ("display", "inline-block"),
            ("box-sizing", "border-box"),
            ("width", "13px"),
            ("height", "13px"),
            ("margin", "3px 3px 3px 4px"),
            ("border", "1px solid #767676"),
            ("border-radius", "2px"),
            ("background-color", "#fff"),
            ("vertical-align", "middle"),
        ],
        "textarea" => &[
            ("display", "inline-block"),
            ("box-sizing", "border-box"),
            ("width", "240px"),
            ("height", "48px"),
            ("border", "1px solid #767676"),
            ("border-radius", "3px"),
            ("background-color", "#fff"),
            ("font-size", "13.333px"),
            ("white-space", "pre-wrap"),
            ("overflow", "hidden"),
        ],
        // As Chrome draws one, near enough.
        "button" => &[
            ("display", "inline-block"),
            ("padding", "1px 6px"),
            ("border", "1px solid #767676"),
            ("border-radius", "3px"),
            ("background-color", "#efefef"),
            ("font-size", "13.333px"),
            ("text-align", "center"),
        ],
        "dl" => &[("display", "block"), ("margin", "1em 0")],
        "dt" => BLOCK,
        "dd" => &[("display", "block"), ("margin-inline-start", "40px")],
        "blockquote" | "figure" => &[("display", "block"), ("margin", "1em 40px")],
        // As Chrome draws one, near enough: what's shown when it's open.
        "dialog" => &[
            ("display", "block"),
            ("border", "3px solid #000"),
            ("padding", "1em"),
            ("background-color", "#fff"),
            ("color", "#000"),
        ],
        "pre" => {
            &[("display", "block"), ("font-family", "monospace"), ("white-space", "pre"), ("margin", "1em 0")]
        }
        "code" | "kbd" | "samp" | "tt" => &[("font-family", "monospace")],
        "hr" => &[("display", "block"), ("margin", "0.5em auto"), ("border", "1px solid #a0a0a0")],
        "b" | "strong" => &[("font-weight", "bold")],
        "th" => &[
            ("display", "table-cell"),
            ("font-weight", "bold"),
            ("text-align", "center"),
            ("padding", "1px"),
            ("vertical-align", "middle"),
        ],
        "i" | "em" | "cite" | "var" | "dfn" => &[("font-style", "italic")],
        "u" | "ins" => &[("text-decoration", "underline")],
        "s" | "strike" | "del" => &[("text-decoration", "line-through")],
        "small" => &[("font-size", "smaller")],
        "big" => &[("font-size", "larger")],
        "sub" => &[("vertical-align", "sub"), ("font-size", "smaller")],
        "sup" => &[("vertical-align", "super"), ("font-size", "smaller")],
        "mark" => &[("background-color", "yellow"), ("color", "black")],
        "table" => &[("display", "table"), ("border-spacing", "2px"), ("box-sizing", "border-box")],
        "thead" | "tbody" | "tfoot" => &[("display", "table-row-group"), ("vertical-align", "middle")],
        "tr" => &[("display", "table-row")],
        "td" => &[("display", "table-cell"), ("padding", "1px"), ("vertical-align", "middle")],
        "caption" => &[("display", "table-caption"), ("text-align", "center")],
        "col" | "colgroup" => &[("display", "table-column")],
        _ => &[],
    }
}

/// An attribute's pixels: `600` or `600px`.
fn attr_px(v: &str) -> Option<u32> {
    match style::attr_length(v)? {
        Length::Px(p) => Some(p.round() as u32),
        _ => None,
    }
}

fn length_text(l: Length) -> String {
    match l {
        Length::Px(p) => format!("{p}px"),
        Length::Percent(p) => format!("{p}%"),
        // No attribute gives one.
        Length::Auto | Length::Calc(_) => "auto".into(),
    }
}

/// `<font size>`: 1 to 7, or relative to 3 with a sign.
fn font_size_attr(v: &str) -> Option<u32> {
    let v = v.trim();
    let n: i32 = v.trim_start_matches('+').parse().ok()?;
    let n = if v.starts_with('+') || v.starts_with('-') { 3 + n } else { n };
    Some([10, 13, 16, 18, 24, 32, 48][(n.clamp(1, 7) - 1) as usize])
}

/// Colours in attributes, where `ffcc00` without its `#` still works.
fn legacy_color(v: &str) -> String {
    let v = v.trim();
    if matches!(v.len(), 3 | 6) && v.chars().all(|c| c.is_ascii_hexdigit()) {
        format!("#{v}")
    } else {
        v.to_string()
    }
}

/// A link target if its scheme is one we follow: web, mail, phone, the
/// message's own parts, and fragments or relative paths (help pages).
pub fn clean_url(href: &str) -> Option<String> {
    clean_url_text(href).map(Cow::into_owned)
}

/// [`clean_url`], borrowing `href` when nothing in it needs dropping.
fn clean_url_text(href: &str) -> Option<Cow<'_, str>> {
    // Browsers ignore tabs and newlines anywhere in a URL, and spaces around it.
    let trimmed = href.trim();
    let url: Cow<str> = if trimmed.contains(['\t', '\n', '\r']) {
        Cow::Owned(trimmed.chars().filter(|c| !matches!(c, '\t' | '\n' | '\r')).collect())
    } else {
        Cow::Borrowed(trimmed)
    };
    if url.is_empty() || url.len() > 4096 || url.chars().any(char::is_control) {
        return None;
    }
    let scheme_end = url.find(':');
    let path_start = url.find(['/', '?', '#']);
    match scheme_end {
        Some(c) if path_start.is_none_or(|p| c < p) => {
            let scheme = &url[..c];
            ["http", "https", "mailto", "tel", "cid", "sms"]
                .iter()
                .any(|s| scheme.eq_ignore_ascii_case(s))
                .then_some(url)
        }
        _ => Some(url),
    }
}

/// `href` if it's a link in one of `schemes` (each written with its colon, in
/// lower case, like `app:`): the scheme in any case, then a name of 1 to 128
/// lower-case letters, digits and hyphens. Returned with the scheme in lower
/// case.
pub fn scheme_link(href: &str, schemes: &[&str]) -> Option<String> {
    let href = href.trim();
    schemes.iter().find_map(|scheme| {
        let name = href.get(scheme.len()..).filter(|_| href[..scheme.len()].eq_ignore_ascii_case(scheme))?;
        let ok = !name.is_empty()
            && name.len() <= 128
            && name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
        ok.then(|| format!("{scheme}{name}"))
    })
}

/// What a media card stands for.
#[derive(Clone, Copy)]
enum MediaKind {
    Embed,
    Video,
    Audio,
}

/// A URL's host, lower case, without `www.`, for a card's label.
fn host_of(url: &str) -> Option<String> {
    let rest = url.split_once("://")?.1;
    let authority = rest.split(['/', '?', '#']).next()?;
    let host = authority.rsplit('@').next()?.split(':').next()?.to_ascii_lowercase();
    let host = host.strip_prefix("www.").unwrap_or(&host).to_string();
    (!host.is_empty() && host.len() <= 253).then_some(host)
}

fn is_video_host(host: &str) -> bool {
    ["youtube.com", "youtube-nocookie.com", "youtu.be", "vimeo.com", "dailymotion.com", "twitch.tv"]
        .iter()
        .any(|v| host == *v || host.ends_with(&format!(".{v}")))
}

/// A player's page for an embedded player's address, where they differ
/// (YouTube's and Vimeo's), so the link opens somewhere worth reading.
fn watch_url(url: &str) -> Option<String> {
    let host = host_of(url)?;
    let path = url.split_once("://")?.1.split_once('/').map_or("", |(_, p)| p);
    let path = path.split(['?', '#']).next().unwrap_or("");
    let id_ok = |id: &str| {
        !id.is_empty()
            && id.len() <= 64
            && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    };
    if host == "youtube.com" || host == "youtube-nocookie.com" || host == "m.youtube.com" {
        let id = path.strip_prefix("embed/")?;
        return id_ok(id).then(|| format!("https://www.youtube.com/watch?v={id}"));
    }
    if host == "player.vimeo.com" {
        let id = path.strip_prefix("video/")?;
        return (id_ok(id) && id.bytes().all(|b| b.is_ascii_digit()))
            .then(|| format!("https://vimeo.com/{id}"));
    }
    None
}

fn image_src(src: &str) -> ImageSrc {
    let src = src.trim();
    let lower = src.get(..11).unwrap_or(src).to_ascii_lowercase();
    if let Some(id) = src.get(4..).filter(|_| lower.starts_with("cid:")) {
        return ImageSrc::Cid(id.to_string());
    }
    if lower.starts_with("data:") {
        // Only base64 PNG, JPEG and GIF, and at most 256 KB of it.
        let Some((head, body)) = src[5..].split_once(',') else { return ImageSrc::None };
        let head = head.to_ascii_lowercase();
        let Some(mime) = head.strip_suffix(";base64") else { return ImageSrc::None };
        if !matches!(mime, "image/png" | "image/jpeg" | "image/jpg" | "image/gif") || body.len() > 256 * 1024
        {
            return ImageSrc::None;
        }
        return ImageSrc::Data { mime: mime.replace("jpg", "jpeg"), base64: body.to_string() };
    }
    match clean_url(src) {
        Some(u) if lower.starts_with("http:") || lower.starts_with("https:") => ImageSrc::Remote(u),
        Some(u) if !u.contains(':') => ImageSrc::Relative(u),
        _ => ImageSrc::None,
    }
}

fn aria_role(role: &str, level: Option<&str>) -> Option<Role> {
    // The first role named that we know, as ARIA's fallback list works.
    role.split_ascii_whitespace().find_map(|r| {
        Some(match r.to_ascii_lowercase().as_str() {
            "presentation" | "none" => Role::Presentation,
            "heading" => Role::Heading(level.and_then(|l| l.trim().parse().ok()).unwrap_or(2).clamp(1, 6)),
            "link" => Role::Link,
            "button" => Role::Button,
            "img" | "image" => Role::Image,
            "list" => Role::List,
            "listitem" => Role::ListItem,
            "table" | "grid" => Role::Table,
            "row" => Role::Row,
            "cell" | "gridcell" => Role::Cell,
            "columnheader" => Role::ColumnHeader,
            "rowheader" => Role::RowHeader,
            "navigation" => Role::Navigation,
            "main" => Role::Main,
            "banner" => Role::Banner,
            "contentinfo" => Role::ContentInfo,
            "complementary" => Role::Complementary,
            "article" => Role::Article,
            "region" => Role::Region,
            "separator" => Role::Separator,
            "figure" => Role::Figure,
            "group" => Role::Group,
            "paragraph" => Role::Paragraph,
            "generic" => Role::Generic,
            _ => return None,
        })
    })
}

/// Runs of HTML whitespace as one space.
fn collapse(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut space = false;
    for c in s.chars() {
        if matches!(c, ' ' | '\t' | '\n' | '\r' | '\u{c}') {
            space = true;
        } else {
            if space {
                out.push(' ');
                space = false;
            }
            out.push(c);
        }
    }
    if space {
        out.push(' ');
    }
    out
}

/// An attribute's text, trimmed and cut to a sensible length.
/// What kind of form control element `i` is, if it's one a first-party
/// form keeps (#1044): not a password, file or date field, for instance.
fn control_kind(dom: &Dom, i: usize, tag: &str) -> Option<crate::tree::ControlKind> {
    use crate::tree::ControlKind;
    match tag {
        "textarea" => Some(ControlKind::TextArea),
        "select" => Some(ControlKind::Select),
        "input" => match dom.attr(i, "type").map(|t| t.trim().to_ascii_lowercase()).as_deref() {
            None | Some("") | Some("text") => Some(ControlKind::Text),
            Some("search") => Some(ControlKind::Search),
            Some("email") => Some(ControlKind::Email),
            Some("number") => Some(ControlKind::Number),
            Some("checkbox") => Some(ControlKind::Checkbox),
            Some("radio") => Some(ControlKind::Radio),
            _ => None,
        },
        _ => None,
    }
}

/// Whether element `i` is an `<input type="submit">`.
fn is_submit_input(dom: &Dom, i: usize) -> bool {
    dom.is_element(i, local_name!("input"))
        && dom.attr(i, "type").is_some_and(|t| t.trim().eq_ignore_ascii_case("submit"))
}

/// `t`, cut to what a form keeps ([`crate::tree::Control::MAX_TEXT`]).
fn keep_text(t: &str) -> String {
    let mut end = t.len().min(crate::tree::Control::MAX_TEXT);
    while !t.is_char_boundary(end) {
        end -= 1;
    }
    t[..end].to_string()
}

fn short(v: &str) -> String {
    v.trim().chars().take(256).collect()
}
