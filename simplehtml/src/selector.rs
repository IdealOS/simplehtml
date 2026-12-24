//! Selectors: which elements a rule is for.
//!
//! Type, `*`, `.class`, `#id` and `[attr]` with its operators; the
//! pseudo-classes about where an element is among its siblings
//! (`:first-child`, `:nth-child()`, `:last-of-type`, …); `:root`, `:empty`,
//! `:not()`, `:is()` and `:where()`; and the four combinators. `:link` and
//! `:any-link` are taken as `[href]`, `:checked` and `:disabled` as the
//! attributes that start a field so.
//!
//! The states `:hover` and `:focus` (`:focus-visible` is taken as `:focus`)
//! are only for first-party pages. Elsewhere, and in the arguments of
//! `:not()` and its like, no element is ever in one, so a selector that asks
//! for one is dropped, and `:not(:hover)` is always so. `:visited` never
//! matches anywhere, as no page may learn where its reader has been.
//!
//! A selector with anything else (`:has()`, `::before`) can never match here,
//! so it's dropped.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;

use html5ever::QualName;

use crate::css::{closing_paren, split_outside};
use crate::dom::{DOCUMENT, Data, Dom};

/// A selector: compounds from left to right, each with the combinator that
/// joins it to the one before (the first one's is unused).
#[derive(Clone, Debug, PartialEq)]
pub struct Selector {
    pub parts: Vec<(Combinator, Compound)>,
    /// The generated box of the element it matches that it styles, if it ends
    /// in `::before` or `::after`.
    pub pseudo: Option<PseudoElement>,
}

/// `::before` or `::after`: a box an element's styles make, first or last in it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PseudoElement {
    Before,
    After,
}

impl PseudoElement {
    /// What the browser's sheet and the cascade know it by.
    pub fn name(self) -> &'static str {
        match self {
            PseudoElement::Before => "::before",
            PseudoElement::After => "::after",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Combinator {
    /// `a b`
    Descendant,
    /// `a > b`
    Child,
    /// `a + b`: straight after it.
    Next,
    /// `a ~ b`: somewhere after it.
    Later,
}

impl Combinator {
    /// Whether what's before it is an ancestor of what's after it.
    fn goes_up(self) -> bool {
        matches!(self, Combinator::Descendant | Combinator::Child)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Compound {
    /// Lower case; `None` for `*` or no type.
    pub tag: Option<String>,
    pub id: Option<String>,
    pub classes: Vec<String>,
    pub attrs: Vec<Attr>,
    pub pseudos: Vec<Pseudo>,
    /// The states it must be in: [`HOVER`] and [`FOCUS`] bits.
    pub states: u8,
}

/// `[name]`, or `[name=value]` with one of its operators.
#[derive(Clone, Debug, PartialEq)]
pub struct Attr {
    /// Lower case.
    pub name: String,
    pub test: AttrTest,
    /// `[name=value i]`: letters match in either case.
    pub any_case: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum AttrTest {
    Given,
    /// `=`
    Is(String),
    /// `~=`: one of its words.
    Word(String),
    /// `|=`: it, or it and a `-`.
    Dash(String),
    /// `^=`
    Starts(String),
    /// `$=`
    Ends(String),
    /// `*=`
    Has(String),
}

impl Attr {
    fn given(name: &str) -> Attr {
        Attr { name: name.to_string(), test: AttrTest::Given, any_case: false }
    }

    fn matches(&self, have: &str) -> bool {
        let lower;
        let have = if self.any_case {
            lower = have.to_ascii_lowercase();
            &lower
        } else {
            have
        };
        match &self.test {
            AttrTest::Given => true,
            AttrTest::Is(v) => have == v,
            // Nothing is one of the words, or the start, of anything.
            AttrTest::Word(v) => !v.is_empty() && have.split_ascii_whitespace().any(|w| w == v),
            AttrTest::Dash(v) => have.strip_prefix(&**v).is_some_and(|r| r.is_empty() || r.starts_with('-')),
            AttrTest::Starts(v) => !v.is_empty() && have.starts_with(&**v),
            AttrTest::Ends(v) => !v.is_empty() && have.ends_with(&**v),
            AttrTest::Has(v) => !v.is_empty() && have.contains(&**v),
        }
    }
}

/// A pseudo-class that isn't a state.
#[derive(Clone, Debug, PartialEq)]
pub enum Pseudo {
    /// `:root`: the `html` element.
    Root,
    /// `:empty`: with no elements or text in it.
    Empty,
    /// `:nth-child(an+b)` and its kin.
    Nth {
        a: i32,
        b: i32,
        /// Counted from the last.
        last: bool,
        /// Among its siblings with the same type.
        of_type: bool,
    },
    Is(Vec<Selector>),
    /// `:is()` that counts for nothing in specificity.
    Where(Vec<Selector>),
    Not(Vec<Selector>),
    /// `:has()`: something in the element, or after it, matches one of
    /// these. Each starts with an [`Pseudo::Anchor`] compound, which stands
    /// for the element, so `:has(> a b)` is matched as `ANCHOR > a b`.
    Has(Vec<Selector>),
    /// The element a `:has()` is being asked about.
    Anchor,
}

/// `:hover`: the pointer is over the element, or over something in it.
pub const HOVER: u8 = 1;
/// `:focus`: the element has the keyboard's focus.
pub const FOCUS: u8 = 2;

/// Compounds in one selector: deeper ones are dropped (they'd be slow to match).
const MAX_COMPOUNDS: usize = 8;
/// Compounds in one selector and all its `:not()`s and the like.
const MAX_WITHIN: usize = 64;
/// How deep `:not()` and its like go in one another.
const MAX_NESTING: usize = 4;
/// How many compounds are tried against elements in one document: past it,
/// nothing more matches. Real pages take a small part of it.
const COMPOUND_BUDGET: u32 = 20_000_000;

/// What matching a page's selectors keeps from one element to the next.
pub struct Matcher {
    /// Each element's place among its siblings, by DOM index: worked out
    /// for all of a parent's children when one is first asked for.
    places: RefCell<Vec<Option<Place>>>,
    /// The same among those of its type, which takes more working out.
    of_type: RefCell<Vec<Option<(u32, u32)>>>,
    left: Cell<u32>,
    /// The element whose `:has()` is being matched, for [`Pseudo::Anchor`].
    anchor: Cell<usize>,
}

impl Default for Matcher {
    fn default() -> Matcher {
        Matcher {
            places: RefCell::default(),
            of_type: RefCell::default(),
            left: Cell::new(COMPOUND_BUDGET),
            anchor: Cell::new(usize::MAX),
        }
    }
}

/// An element among its parent's elements, counted from 1.
#[derive(Clone, Copy, Default)]
struct Place {
    index: u32,
    count: u32,
    /// The element before it.
    before: Option<u32>,
}

impl Matcher {
    fn place(&self, dom: &Dom, el: usize) -> Place {
        let mut places = self.places.borrow_mut();
        if places.is_empty() {
            places.resize(dom.nodes.len(), None);
        }
        if let Some(p) = places[el] {
            return p;
        }
        let Some(parent) = dom.nodes[el].parent else { return Place::default() };
        let (mut count, mut before) = (0, None);
        let siblings = &dom.nodes[parent].children;
        for &c in siblings {
            if matches!(dom.nodes[c].data, Data::Element { .. }) {
                count += 1;
                places[c] = Some(Place { index: count, before, ..Place::default() });
                before = Some(c as u32);
            }
        }
        for &c in siblings {
            if let Some(p) = &mut places[c] {
                p.count = count;
            }
        }
        places[el].unwrap_or_default()
    }

    /// Its index and the count, among its siblings of its type.
    fn place_of_type(&self, dom: &Dom, el: usize) -> (u32, u32) {
        let mut places = self.of_type.borrow_mut();
        if places.is_empty() {
            places.resize(dom.nodes.len(), None);
        }
        if let Some(p) = places[el] {
            return p;
        }
        let Some(parent) = dom.nodes[el].parent else { return (0, 0) };
        let mut types: HashMap<&QualName, u32> = HashMap::new();
        let siblings = &dom.nodes[parent].children;
        for &c in siblings {
            if let Data::Element { name, .. } = &dom.nodes[c].data {
                let of_type = types.entry(name).or_default();
                *of_type += 1;
                places[c] = Some((*of_type, 0));
            }
        }
        for &c in siblings {
            if let (Data::Element { name, .. }, Some(p)) = (&dom.nodes[c].data, &mut places[c]) {
                p.1 = types[name];
            }
        }
        places[el].unwrap_or_default()
    }

    fn before(&self, dom: &Dom, el: usize) -> Option<usize> {
        self.place(dom, el).before.map(|b| b as usize)
    }
}

/// The page selectors are matched in.
#[derive(Clone, Copy)]
pub struct Page<'a> {
    pub dom: &'a Dom,
    pub matcher: &'a Matcher,
    /// Walks up from an element.
    pub parent: &'a dyn Fn(usize) -> Option<usize>,
    /// The states an element is in.
    pub state: &'a dyn Fn(usize) -> u8,
}

/// One bit standing for an id, class or tag, for [`Selector::ancestor_bits`].
pub fn key_bit(kind: u8, name: &str) -> u64 {
    // FNV-1a: small, and good enough to spread names over 64 bits.
    let mut h: u64 = 0xcbf2_9ce4_8422_2325 ^ kind as u64;
    for b in name.bytes() {
        h = (h ^ b as u64).wrapping_mul(0x100_0000_01b3);
    }
    1 << (h % 64)
}

impl Selector {
    /// Bits for the ids, classes and tags its ancestors must have. An element
    /// whose ancestors' bits don't cover these can't match, which spares
    /// walking up the tree for most rules.
    pub fn ancestor_bits(&self) -> u64 {
        let mut bits = 0;
        // A sibling's ancestors are the element's too, but a sibling isn't one.
        for w in self.parts.windows(2).filter(|w| w[1].0.goes_up()) {
            for (kind, name) in w[0].1.names() {
                bits |= key_bit(kind, name);
            }
        }
        bits
    }

    /// The tags (`t`), ids (`#`) and classes (`.`) a page needs for it to
    /// match anything.
    pub fn names(&self) -> impl Iterator<Item = (u8, &str)> {
        self.parts.iter().flat_map(|(_, c)| c.names())
    }

    /// Specificity as one number that orders as CSS's (ids, classes, types) does.
    pub fn specificity(&self) -> u32 {
        let [a, b, c] = self.counts();
        let c = c + self.pseudo.is_some() as u32;
        a.min(99) * 10_000 + b.min(99) * 100 + c.min(99)
    }

    /// How many ids, classes and types it asks for.
    fn counts(&self) -> [u32; 3] {
        let mut n = [0u32; 3];
        for (_, p) in &self.parts {
            n[0] += p.id.is_some() as u32;
            n[1] += p.classes.len() as u32 + p.attrs.len() as u32 + p.states.count_ones();
            n[2] += p.tag.is_some() as u32;
            for pseudo in &p.pseudos {
                match pseudo {
                    // As much as the most specific of what they're given.
                    Pseudo::Is(of) | Pseudo::Not(of) => {
                        let most = of.iter().map(Selector::counts).max().unwrap_or_default();
                        (0..3).for_each(|i| n[i] += most[i]);
                    }
                    Pseudo::Has(of) => {
                        let most = of.iter().map(Selector::counts).max().unwrap_or_default();
                        (0..3).for_each(|i| n[i] += most[i]);
                    }
                    Pseudo::Where(_) | Pseudo::Anchor => {}
                    _ => n[1] += 1,
                }
            }
        }
        n
    }

    /// Whether element `el` matches.
    pub fn matches(&self, page: &Page, el: usize) -> bool {
        let Some(((join, last), rest)) = self.parts.split_last() else { return false };
        last.matches(page, el) && match_rest(page, el, rest, *join)
    }

    /// The states any of its compounds asks for.
    pub fn states(&self) -> u8 {
        self.parts.iter().fold(0, |s, (_, c)| s | c.states)
    }
}

/// Matches `rest` (the compounds left of the one `el` matched) against `el`'s
/// ancestors and the siblings before it; `join` is the combinator between
/// `rest`'s last compound and `el`.
fn match_rest(page: &Page, el: usize, rest: &[(Combinator, Compound)], join: Combinator) -> bool {
    let Some(((next_join, want), before)) = rest.split_last() else { return true };
    let step = |el: usize| {
        if join.goes_up() { (page.parent)(el) } else { page.matcher.before(page.dom, el) }
    };
    let mut at = step(el);
    while let Some(p) = at {
        if want.matches(page, p) && match_rest(page, p, before, *next_join) {
            return true;
        }
        if matches!(join, Combinator::Child | Combinator::Next) || page.matcher.left.get() == 0 {
            return false;
        }
        at = step(p);
    }
    false
}

impl Compound {
    /// Its tag, id and classes, as [`Selector::names`] gives them.
    fn names(&self) -> impl Iterator<Item = (u8, &str)> {
        let tag = self.tag.iter().map(|t| (b't', t.as_str()));
        let id = self.id.iter().map(|id| (b'#', id.as_str()));
        tag.chain(id).chain(self.classes.iter().map(|c| (b'.', c.as_str())))
    }

    /// Whether element `el` matches it.
    pub fn matches(&self, page: &Page, el: usize) -> bool {
        let left = page.matcher.left.get();
        if left == 0 {
            return false;
        }
        page.matcher.left.set(left - 1);
        if self.states != 0 && self.states & !(page.state)(el) != 0 {
            return false;
        }
        let dom = page.dom;
        if let Some(tag) = &self.tag {
            match dom.tag(el) {
                Some(t) if &**t == tag.as_str() => {}
                _ => return false,
            }
        } else if dom.tag(el).is_none() {
            return false;
        }
        if let Some(id) = &self.id
            && dom.attr(el, "id") != Some(id.as_str())
        {
            return false;
        }
        if !self.classes.is_empty() {
            let have = dom.attr(el, "class").unwrap_or("");
            if !self.classes.iter().all(|want| have.split_ascii_whitespace().any(|h| h == want)) {
                return false;
            }
        }
        self.attrs.iter().all(|a| dom.attr(el, &a.name).is_some_and(|have| a.matches(have)))
            && self.pseudos.iter().all(|p| p.matches(page, el))
    }

    /// Whether element `el` matches it, whatever state it's in.
    pub fn matches_ignoring_state(&self, page: &Page, el: usize) -> bool {
        self.matches(&Page { state: &|_| self.states, ..*page }, el)
    }
}

impl Pseudo {
    fn matches(&self, page: &Page, el: usize) -> bool {
        match self {
            Pseudo::Root => page.dom.nodes[el].parent == Some(DOCUMENT),
            Pseudo::Empty => page.dom.nodes[el].children.iter().all(|&c| match &page.dom.nodes[c].data {
                Data::Element { .. } => false,
                Data::Text(t) => t.is_empty(),
                _ => true,
            }),
            Pseudo::Nth { a, b, last, of_type } => {
                let (index, count) = if *of_type {
                    page.matcher.place_of_type(page.dom, el)
                } else {
                    let p = page.matcher.place(page.dom, el);
                    (p.index, p.count)
                };
                let n = if *last { count + 1 - index.min(count) } else { index };
                let (a, past) = (*a as i64, n as i64 - *b as i64);
                if a == 0 { past == 0 } else { past % a == 0 && past / a >= 0 }
            }
            Pseudo::Is(of) | Pseudo::Where(of) => of.iter().any(|s| s.matches(page, el)),
            Pseudo::Not(of) => !of.iter().any(|s| s.matches(page, el)),
            Pseudo::Anchor => page.matcher.anchor.get() == el,
            Pseudo::Has(of) => {
                let outer = page.matcher.anchor.replace(el);
                let has = of.iter().any(|s| has(page, el, s));
                page.matcher.anchor.set(outer);
                has
            }
        }
    }
}

/// Whether anything `relative` (an anchor, then the rest) could match, in
/// `el` or after it, does.
fn has(page: &Page, el: usize, relative: &Selector) -> bool {
    let Some((first, _)) = relative.parts.get(1) else { return false };
    let nodes = &page.dom.nodes;
    let element = |n: &usize| matches!(nodes[*n].data, Data::Element { .. });
    // One step from the anchor and no further: its children or next sibling.
    let near = relative.parts.len() == 2;
    let matches = |d: usize| page.matcher.left.get() > 0 && relative.matches(page, d);
    // Everything in `roots`, and in them unless `near`.
    let any_in = |roots: &mut dyn Iterator<Item = usize>, deep: bool| {
        let mut stack: Vec<usize> = Vec::new();
        for root in roots {
            if matches(root) {
                return true;
            }
            if !deep {
                continue;
            }
            stack.extend(nodes[root].children.iter().copied().filter(element));
            while let Some(d) = stack.pop() {
                if page.matcher.left.get() == 0 {
                    return false;
                }
                if matches(d) {
                    return true;
                }
                stack.extend(nodes[d].children.iter().copied().filter(element));
            }
        }
        false
    };
    if first.goes_up() {
        let deep = !(near && *first == Combinator::Child);
        return any_in(&mut nodes[el].children.iter().copied().filter(element), deep);
    }
    let Some(parent) = nodes[el].parent else { return false };
    let mut after = nodes[parent].children.iter().copied().skip_while(|&c| c != el).skip(1).filter(element);
    if near && *first == Combinator::Next {
        return after.next().is_some_and(matches);
    }
    any_in(&mut after, !near)
}

/// Why a selector is left out.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Unmatched {
    /// It asks for a state no element is ever in here.
    Never,
    /// It isn't valid, or has something this doesn't read.
    Unread,
}

/// Reads one selector, with `:hover` and `:focus` when `states`.
pub fn parse_selector(text: &str, states: bool) -> Result<Selector, Unmatched> {
    parse(text, states, 0, &mut MAX_WITHIN.clone())
}

fn parse(text: &str, states: bool, depth: usize, room: &mut usize) -> Result<Selector, Unmatched> {
    use Unmatched::Unread;
    let text = text.trim();
    let mut parts = Vec::new();
    let mut join = None;
    let mut chars = text.char_indices().peekable();
    let mut current = Compound::default();
    let mut has_current = false;
    // Read to the end all the same: it may not be valid.
    let mut never = false;
    let mut pseudo = None;
    while let Some(&(i, c)) = chars.peek() {
        if !has_current && !c.is_whitespace() && !matches!(c, '>' | '+' | '~') {
            *room = room.checked_sub(1).ok_or(Unread)?;
        }
        match c {
            c if c.is_whitespace() || matches!(c, '>' | '+' | '~') => {
                if has_current {
                    let join = join.take().unwrap_or(Combinator::Descendant);
                    parts.push((join, std::mem::take(&mut current)));
                    has_current = false;
                }
                let explicit = match c {
                    '>' => Some(Combinator::Child),
                    '+' => Some(Combinator::Next),
                    '~' => Some(Combinator::Later),
                    _ => None,
                };
                if explicit.is_some() {
                    // One after another, or with nothing before it.
                    if join.is_some() || parts.is_empty() {
                        return Err(Unread);
                    }
                    join = explicit;
                }
                chars.next();
            }
            '*' => {
                has_current = true;
                chars.next();
            }
            '.' | '#' => {
                chars.next();
                let name = take_ident(text, &mut chars);
                if name.is_empty() {
                    return Err(Unread);
                }
                if c == '.' {
                    current.classes.push(name.to_string());
                } else {
                    current.id = Some(name.to_string());
                }
                has_current = true;
            }
            '[' => {
                let close = closing_bracket(&text[i..]).ok_or(Unread)? + i;
                current.attrs.push(attr(&text[i + 1..close]).ok_or(Unread)?);
                has_current = true;
                while chars.peek().is_some_and(|&(j, _)| j <= close) {
                    chars.next();
                }
            }
            c if c.is_alphanumeric() || c == '-' || c == '_' => {
                if has_current {
                    // A type after something else in one compound isn't valid.
                    return Err(Unread);
                }
                current.tag = Some(take_ident(text, &mut chars).to_ascii_lowercase());
                has_current = true;
            }
            ':' => {
                chars.next();
                // `::` starts a pseudo-element: `::before` and `::after` (with
                // one colon too, as they were first written) are kept, last in
                // a whole selector. Any other never matches.
                let double = chars.next_if(|&(_, c)| c == ':').is_some();
                let name = take_ident(text, &mut chars).to_ascii_lowercase();
                let generated = match name.as_str() {
                    "before" => Some(PseudoElement::Before),
                    "after" => Some(PseudoElement::After),
                    _ => None,
                };
                if let Some(which) = generated {
                    if depth > 0 || chars.peek().is_some() {
                        return Err(Unread);
                    }
                    pseudo = Some(which);
                    has_current = true;
                    continue;
                }
                if double {
                    return Err(Unread);
                }
                let inside = match chars.peek() {
                    Some(&(open, '(')) => {
                        let inner = &text[open + 1..];
                        let inner = &inner[..closing_paren(inner).ok_or(Unread)?];
                        while chars.peek().is_some_and(|&(j, _)| j <= open + 1 + inner.len()) {
                            chars.next();
                        }
                        Some(inner)
                    }
                    _ => None,
                };
                has_current = true;
                let nth = |a, b, last, of_type| Pseudo::Nth { a, b, last, of_type };
                match (name.as_str(), inside) {
                    ("link" | "any-link", None) => current.attrs.push(Attr::given("href")),
                    ("checked" | "disabled", None) => current.attrs.push(Attr::given(&name)),
                    ("hover", None) if states => current.states |= HOVER,
                    ("focus" | "focus-visible", None) if states => current.states |= FOCUS,
                    (
                        "hover" | "focus" | "focus-visible" | "focus-within" | "active" | "visited"
                        | "target",
                        None,
                    ) => never = true,
                    ("root" | "scope", None) => current.pseudos.push(Pseudo::Root),
                    ("empty", None) => current.pseudos.push(Pseudo::Empty),
                    ("first-child", None) => current.pseudos.push(nth(0, 1, false, false)),
                    ("last-child", None) => current.pseudos.push(nth(0, 1, true, false)),
                    ("first-of-type", None) => current.pseudos.push(nth(0, 1, false, true)),
                    ("last-of-type", None) => current.pseudos.push(nth(0, 1, true, true)),
                    ("only-child" | "only-of-type", None) => {
                        // Counted as the one class it is, by `:is()`.
                        let of_type = name == "only-of-type";
                        let last =
                            Compound { pseudos: vec![nth(0, 1, true, of_type)], ..Compound::default() };
                        let last = Selector { parts: vec![(Combinator::Descendant, last)], pseudo: None };
                        current.pseudos.push(nth(0, 1, false, of_type));
                        current.pseudos.push(Pseudo::Where(vec![last]));
                    }
                    ("nth-child" | "nth-last-child" | "nth-of-type" | "nth-last-of-type", Some(inside)) => {
                        let (a, b) = an_plus_b(inside).ok_or(Unread)?;
                        let last = name.starts_with("nth-last");
                        current.pseudos.push(nth(a, b, last, name.ends_with("of-type")));
                    }
                    ("is" | "where" | "not", Some(inside)) => {
                        if depth >= MAX_NESTING {
                            return Err(Unread);
                        }
                        let mut of = Vec::new();
                        for s in split_outside(inside, ',') {
                            match parse(s, false, depth + 1, room) {
                                Ok(s) => of.push(s),
                                Err(Unmatched::Never) => {}
                                Err(Unread) if name == "not" => return Err(Unread),
                                // The others may be read all the same.
                                Err(Unread) => {}
                            }
                        }
                        match name.as_str() {
                            // Not what nothing is: anything.
                            "not" if of.is_empty() => {}
                            "not" => current.pseudos.push(Pseudo::Not(of)),
                            _ if of.is_empty() => never = true,
                            "is" => current.pseudos.push(Pseudo::Is(of)),
                            _ => current.pseudos.push(Pseudo::Where(of)),
                        }
                    }
                    ("has", Some(inside)) => {
                        if depth >= MAX_NESTING {
                            return Err(Unread);
                        }
                        let mut of = Vec::new();
                        for s in split_outside(inside, ',') {
                            // What it's given starts at the element: `> a`, `+ a`, or in it.
                            let s = s.trim();
                            let (first, rest) = match s.chars().next() {
                                Some('>') => (Combinator::Child, &s[1..]),
                                Some('+') => (Combinator::Next, &s[1..]),
                                Some('~') => (Combinator::Later, &s[1..]),
                                _ => (Combinator::Descendant, s),
                            };
                            let Ok(mut relative) = parse(rest, false, depth + 1, room) else { continue };
                            relative.parts[0].0 = first;
                            let anchor = Compound { pseudos: vec![Pseudo::Anchor], ..Compound::default() };
                            relative.parts.insert(0, (Combinator::Descendant, anchor));
                            of.push(relative);
                        }
                        if of.is_empty() {
                            never = true;
                        } else {
                            current.pseudos.push(Pseudo::Has(of));
                        }
                    }
                    _ => return Err(Unread),
                }
            }
            // Escapes, namespaces, `&` and anything else.
            _ => return Err(Unread),
        }
    }
    if has_current {
        parts.push((join.unwrap_or(Combinator::Descendant), current));
    } else if join.is_some() {
        // A trailing combinator.
        return Err(Unread);
    }
    if parts.is_empty() || parts.len() > MAX_COMPOUNDS {
        return Err(Unread);
    }
    if never { Err(Unmatched::Never) } else { Ok(Selector { parts, pseudo }) }
}

fn take_ident<'a>(text: &'a str, chars: &mut std::iter::Peekable<std::str::CharIndices<'a>>) -> &'a str {
    let start = chars.peek().map(|&(i, _)| i).unwrap_or(text.len());
    let mut end = start;
    while let Some(&(i, c)) = chars.peek() {
        if c.is_alphanumeric() || c == '-' || c == '_' {
            end = i + c.len_utf8();
            chars.next();
        } else {
            break;
        }
    }
    &text[start..end]
}

/// The index of the `]` that ends the `[` `text` starts with.
fn closing_bracket(text: &str) -> Option<usize> {
    let mut quote = None;
    for (i, c) in text.char_indices() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(c),
            (None, ']') => return Some(i),
            _ => {}
        }
    }
    None
}

/// What's in an attribute selector's brackets.
fn attr(inside: &str) -> Option<Attr> {
    let (name, value) = match inside.split_once('=') {
        Some((n, v)) => (n, Some(v.trim())),
        None => (inside, None),
    };
    let op = name.chars().last().filter(|c| value.is_some() && "~|^$*".contains(*c));
    let name = name.strip_suffix(|c| Some(c) == op).unwrap_or(name).trim();
    if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
        return None;
    }
    let name = name.to_ascii_lowercase();
    let Some(value) = value else { return Some(Attr::given(&name)) };
    // The value, in quotes or not, then maybe `i` or `s`.
    let (value, flag) = match value.chars().next() {
        Some(q @ ('"' | '\'')) => value[1..].split_once(q)?,
        _ => value.split_once(char::is_whitespace).unwrap_or((value, "")),
    };
    let any_case = match flag.trim() {
        "" | "s" | "S" => false,
        "i" | "I" => true,
        _ => return None,
    };
    let value = if any_case { value.to_ascii_lowercase() } else { value.to_string() };
    let test = match op {
        None => AttrTest::Is,
        Some('~') => AttrTest::Word,
        Some('|') => AttrTest::Dash,
        Some('^') => AttrTest::Starts,
        Some('$') => AttrTest::Ends,
        _ => AttrTest::Has,
    };
    Some(Attr { name, test: test(value), any_case })
}

/// `odd`, `even`, `3`, `2n+1`, `-n + 3`: every `a`th, from the `b`th.
fn an_plus_b(text: &str) -> Option<(i32, i32)> {
    let t = text.trim().to_ascii_lowercase();
    match t.as_str() {
        "odd" => return Some((2, 1)),
        "even" => return Some((2, 0)),
        _ => {}
    }
    // More than any page has siblings, and far from overflowing.
    let int = |v: &str| {
        let digits = v.strip_prefix(['+', '-']).unwrap_or(v);
        let ok = !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit());
        ok.then(|| v.parse::<i32>().unwrap_or(if v.starts_with('-') { i32::MIN } else { i32::MAX }))
            .map(|n| n.clamp(-1_000_000_000, 1_000_000_000))
    };
    let Some((a, b)) = t.split_once('n') else { return Some((0, int(&t)?)) };
    let a = match a {
        "" | "+" => 1,
        "-" => -1,
        a => int(a)?,
    };
    let b = b.trim();
    let b = match b.strip_prefix(['+', '-']) {
        // Spaces may go round the sign.
        Some(n) if n.trim_start().starts_with(|c: char| c.is_ascii_digit()) => {
            int(&format!("{}{}", &b[..1], n.trim_start()))?
        }
        None if b.is_empty() => 0,
        _ => return None,
    };
    Some((a, b))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The ids of the elements `selector` matches in `html`.
    fn ids(html: &str, selector: &str) -> String {
        let s = parse_selector(selector, false).unwrap_or_else(|e| panic!("{selector}: {e:?}"));
        let dom = Dom::parse(html);
        let parent = |i: usize| dom.nodes[i].parent;
        let page = Page { dom: &dom, matcher: &Matcher::default(), parent: &parent, state: &|_| 0 };
        let found = dom.descendants(DOCUMENT).filter(|&i| s.matches(&page, i));
        found.filter_map(|i| dom.attr(i, "id")).collect::<Vec<_>>().join(" ")
    }

    const LIST: &str = "<!DOCTYPE html><div id=box>text<p id=a class=x>1</p><!-- c --><p id=b>2</p>\
        <span id=c>3</span> <p id=d class='x y'></p><p id=e lang=en-GB title='One Two'>5</p></div><b id=f>6</b>";

    #[test]
    fn elements_by_their_place_among_their_siblings() {
        for (selector, want) in [
            ("p:first-child", "a"),
            ("p:last-child", "e"),
            ("span:first-of-type", "c"),
            ("p:last-of-type", "e"),
            ("#box > :only-of-type", "c"),
            ("b:only-child", ""),
            ("div :nth-child(odd)", "a c e"),
            ("div :nth-child(2n)", "b d"),
            ("div :nth-child(3)", "c"),
            ("div :nth-child(n + 4)", "d e"),
            ("div :nth-child( -N+2 )", "a b"),
            ("div :nth-child(-2n+3)", "a c"),
            ("div :nth-last-child(2)", "d"),
            ("p:nth-of-type(2n+1)", "a d"),
            ("p:nth-last-of-type(1)", "e"),
            ("div :nth-child(0)", ""),
            ("div :nth-child(n)", "a b c d e"),
            ("p:empty", "d"),
            (":root > body > :nth-child(2)", "f"),
        ] {
            assert_eq!(ids(LIST, selector), want, "{selector}");
        }
        for bad in ["p:nth-child(2n +)", "p:nth-child(+-1)", "p:nth-child(2 n)", "p:nth-child(1 of .x)"] {
            assert_eq!(parse_selector(bad, false), Err(Unmatched::Unread), "{bad}");
        }
    }

    #[test]
    fn siblings_and_what_they_are_not() {
        for (selector, want) in [
            ("p + p", "b e"),
            ("p+span", "c"),
            ("p ~ p", "b d e"),
            (".x ~ .x", "d"),
            ("span ~ p + p", "e"),
            ("div p:not(.x)", "b e"),
            ("p:not(.y, :first-child)", "b e"),
            ("p:not(:hover)", "a b d e"),
            ("div > *:not(p)", "c"),
            (":is(span, .y, ::before, :has(a))", "c d"),
            ("div:has(span)", "box"),
            ("body:has(.x) > div", "box"),
            ("div:has(> .y)", "box"),
            ("div:has(> b)", ""),
            ("p:has(+ span)", "b"),
            ("p:has(~ .y)", "a b"),
            ("p:has(~ span ~ p)", "a b"),
            ("p:not(:has(+ p))", "b e"),
            (":has(> body > div > .x) b", "f"),
            ("body:has(div > .x + p) > b", "f"),
            ("body:has(b > .x) > b", ""),
            // Looked for in the element, not round it.
            ("div:has(body p)", ""),
            ("div:has(i, span, :hover)", "box"),
            ("div :where(#a, #b) + *", "b c"),
            ("div :not(:is(p, :not(.zz)))", ""),
            // Not the element's ancestor, though it's looked for on the left.
            ("#a + #b", "b"),
            ("div + b", "f"),
        ] {
            assert_eq!(ids(LIST, selector), want, "{selector}");
        }
        for bad in ["p +", "+ p", "p + ~ p", "p > > p", "p:not()", "p:not(::before)", "p:not(a", "p:has(a"] {
            assert_eq!(parse_selector(bad, false), Err(Unmatched::Unread), "{bad}");
        }
        assert_eq!(parse_selector("a:is(:hover)", false), Err(Unmatched::Never));
        assert_eq!(parse_selector("div:has(:hover)", false), Err(Unmatched::Never));
        assert_eq!(parse_selector("a:visited", true), Err(Unmatched::Never));
    }

    #[test]
    fn attributes_by_their_values() {
        for (selector, want) in [
            ("[class='x']", "a"),
            ("[class~=x]", "a d"),
            ("[lang|=en]", "e"),
            ("[title^=One]", "e"),
            ("[title$=\"Two\"]", "e"),
            ("[title*='e T']", "e"),
            ("[title*='E t' i]", "e"),
            ("[title*='E t']", ""),
            ("[title^='']", ""),
            ("[id=\"a]b\"]", ""),
        ] {
            assert_eq!(ids(LIST, selector), want, "{selector}");
        }
        assert!(parse_selector("[a=b c]", false).is_err() && parse_selector("[=b]", false).is_err());
    }

    #[test]
    fn before_and_after_are_read_last_in_a_selector() {
        let of = |s: &str| parse_selector(s, false);
        let before = of("li.a::before").unwrap();
        assert_eq!(before.pseudo, Some(PseudoElement::Before));
        assert_eq!(before.parts.len(), 1);
        assert_eq!(before.specificity(), 102, "a pseudo-element counts as a type");
        // With one colon, as CSS 2 wrote them, and alone: any element's.
        assert_eq!(of("p:after").unwrap().pseudo, Some(PseudoElement::After));
        assert_eq!(of("::After").unwrap().pseudo, Some(PseudoElement::After));
        assert_eq!(of("p").unwrap().pseudo, None);
        // Not before something else, not in `:is()`, and no other.
        assert_eq!(of("p::before:hover"), Err(Unmatched::Unread));
        assert_eq!(of("p::before b"), Err(Unmatched::Unread));
        assert_eq!(of("p::marker"), Err(Unmatched::Unread));
        assert_eq!(of("p::first-line"), Err(Unmatched::Unread));
        assert!(of("div:is(p::before)").is_err());
    }

    #[test]
    fn specificity_counts_what_not_and_is_are_given() {
        let of = |s: &str| parse_selector(s, false).unwrap().specificity();
        assert_eq!(of("p:first-child"), 101);
        assert_eq!(of("p:only-child"), 101);
        assert_eq!(of("p:not(#a, .b)"), 10_001);
        assert_eq!(of(":is(p, .a .b)"), 200);
        assert_eq!(of(":where(#a) p"), 1);
        assert_eq!(of("[a^=b] + p"), 101);
    }

    #[test]
    fn a_selector_made_to_be_slow_is_left_out_or_stops() {
        let long = format!("p:not({})", vec!["a"; 100].join(","));
        assert_eq!(parse_selector(&long, false), Err(Unmatched::Unread));
        let deep = format!("{}p{}", ":not(".repeat(5000), ")".repeat(5000));
        assert_eq!(parse_selector(&deep, false), Err(Unmatched::Unread));
        // Each `~` tries every element before: 3000^7 ways, if it went on.
        let html = "<p>x</p>".repeat(3000);
        assert_eq!(ids(&html, "b ~ p ~ p ~ p ~ p ~ p ~ p ~ p"), "");
    }
}
