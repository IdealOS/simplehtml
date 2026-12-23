//! Style sheets from `<style>` blocks and `style` attributes: rules, their
//! selectors and declarations, and the `@media` conditions email uses to switch
//! layouts on narrow screens.
//!
//! Selectors: type, `*`, `.class`, `#id`, `[attr]` and `[attr=value]`,
//! combined with descendant (` `) and child (`>`) combinators, and the
//! states `:hover` and `:focus` (`:focus-visible` is taken as `:focus`),
//! which only first-party pages use. `:root` is the `html` element. `:link` and `:any-link` are taken as
//! `[href]`; `:visited` never matches, as no page may learn where its reader
//! has been. A selector with anything else (other
//! pseudo-classes, sibling combinators) can never match here, so it is
//! dropped, and a rule left with no selectors is dropped.
//! Mistakes leave out only what they're in, as CSS's error recovery does.

use crate::dom::{DOCUMENT, Dom};
use crate::values::Needs;

/// One declaration: `name: value [!important]`, the name lower case.
#[derive(Clone, Debug, PartialEq)]
pub struct Decl {
    pub name: String,
    pub value: String,
    pub important: bool,
    /// What the value needs before it can be read.
    pub needs: Needs,
}

/// The widths a rule applies at: any of these ranges, in CSS pixels, inclusive.
/// No ranges means it never applies (a print rule, an unknown feature).
#[derive(Clone, Debug, PartialEq)]
pub struct Media(pub Vec<(u32, u32)>);

impl Media {
    pub const ALL: (u32, u32) = (0, u32::MAX);

    pub fn applies(&self, width: u32) -> bool {
        self.0.iter().any(|&(lo, hi)| lo <= width && width <= hi)
    }
}

#[derive(Clone, Debug)]
pub struct Rule {
    pub selectors: Vec<Selector>,
    pub decls: Vec<Decl>,
    /// `None` outside any `@media`.
    pub media: Option<Media>,
}

/// A selector: compounds from left to right, each with the combinator that
/// joins it to the one before (the first one's is unused).
#[derive(Clone, Debug, PartialEq)]
pub struct Selector {
    pub parts: Vec<(Combinator, Compound)>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Combinator {
    Descendant,
    Child,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Compound {
    /// Lower case; `None` for `*` or no type.
    pub tag: Option<String>,
    pub id: Option<String>,
    pub classes: Vec<String>,
    /// Attribute name (lower case) and the value it must equal, if any.
    pub attrs: Vec<(String, Option<String>)>,
    /// What else it must be.
    pub pseudos: Vec<Pseudo>,
    /// The states it must be in: [`HOVER`] and [`FOCUS`] bits.
    pub states: u8,
}

/// A pseudo-class that depends on where an element is in the page.
#[derive(Clone, Debug, PartialEq)]
pub enum Pseudo {
    /// `:root`: the `html` element.
    Root,
}

impl Pseudo {
    fn matches(&self, dom: &Dom, el: usize) -> bool {
        match self {
            Pseudo::Root => dom.nodes[el].parent == Some(DOCUMENT),
        }
    }
}

/// `:hover`: the pointer is over the element, or over something in it.
pub const HOVER: u8 = 1;
/// `:focus`: the element has the keyboard's focus.
pub const FOCUS: u8 = 2;

impl Compound {
    /// Whether element `el` matches it, whatever state it's in.
    pub fn matches_ignoring_state(&self, dom: &Dom, el: usize) -> bool {
        compound_matches(dom, el, self, &|_| self.states)
    }
}

/// The most rules kept from one document's sheets, and the most selectors in a rule.
const MAX_RULES: usize = 4000;
const MAX_SELECTORS: usize = 64;
/// Compounds in one selector: deeper ones are dropped (they'd be slow to match).
const MAX_COMPOUNDS: usize = 8;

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
        for (_, c) in &self.parts[..self.parts.len().saturating_sub(1)] {
            if let Some(t) = &c.tag {
                bits |= key_bit(b't', t);
            }
            if let Some(id) = &c.id {
                bits |= key_bit(b'#', id);
            }
            for class in &c.classes {
                bits |= key_bit(b'.', class);
            }
        }
        bits
    }

    /// Specificity as one number that orders as CSS's (ids, classes, types) does.
    pub fn specificity(&self) -> u32 {
        let (mut a, mut b, mut c) = (0u32, 0u32, 0u32);
        for (_, p) in &self.parts {
            a += p.id.is_some() as u32;
            let states = p.states.count_ones() as usize;
            b += (p.classes.len() + p.attrs.len() + p.pseudos.len() + states) as u32;
            c += p.tag.is_some() as u32;
        }
        a.min(99) * 10_000 + b.min(99) * 100 + c.min(99)
    }

    /// Whether element `el` matches. `parents` walks up from an element;
    /// `state` gives the states an element is in.
    pub fn matches(
        &self,
        dom: &Dom,
        el: usize,
        parent: &dyn Fn(usize) -> Option<usize>,
        state: &dyn Fn(usize) -> u8,
    ) -> bool {
        let Some(((_, last), rest)) = self.parts.split_last() else { return false };
        if !compound_matches(dom, el, last, state) {
            return false;
        }
        // Each part's combinator says how it joins to the part before it.
        let join = self.parts.last().map(|p| p.0).unwrap_or(Combinator::Descendant);
        match_rest(dom, el, rest, join, parent, state)
    }

    /// The states any of its compounds asks for.
    pub fn states(&self) -> u8 {
        self.parts.iter().fold(0, |s, (_, c)| s | c.states)
    }
}

/// Matches `rest` (the compounds left of the one `el` matched) against `el`'s
/// ancestors; `join` is the combinator between `rest`'s last compound and `el`.
fn match_rest(
    dom: &Dom,
    el: usize,
    rest: &[(Combinator, Compound)],
    join: Combinator,
    parent: &dyn Fn(usize) -> Option<usize>,
    state: &dyn Fn(usize) -> u8,
) -> bool {
    let Some(((next_join, want), before)) = rest.split_last() else { return true };
    let mut up = parent(el);
    while let Some(p) = up {
        if compound_matches(dom, p, want, state) && match_rest(dom, p, before, *next_join, parent, state) {
            return true;
        }
        if join == Combinator::Child {
            return false;
        }
        up = parent(p);
    }
    false
}

fn compound_matches(dom: &Dom, el: usize, c: &Compound, state: &dyn Fn(usize) -> u8) -> bool {
    if c.states != 0 && c.states & !state(el) != 0 {
        return false;
    }
    if let Some(tag) = &c.tag {
        match dom.tag(el) {
            Some(t) if &**t == tag.as_str() => {}
            _ => return false,
        }
    } else if dom.tag(el).is_none() {
        return false;
    }
    if let Some(id) = &c.id
        && dom.attr(el, "id") != Some(id.as_str())
    {
        return false;
    }
    if !c.classes.is_empty() {
        let have = dom.attr(el, "class").unwrap_or("");
        if !c.classes.iter().all(|want| have.split_ascii_whitespace().any(|h| h == want)) {
            return false;
        }
    }
    c.attrs.iter().all(|(name, value)| match (dom.attr(el, name), value) {
        (None, _) => false,
        (Some(_), None) => true,
        (Some(have), Some(want)) => have == want,
    }) && c.pseudos.iter().all(|p| p.matches(dom, el))
}

/// Parses a style sheet. Its `:hover` and `:focus` selectors are dropped,
/// as they can't match: see [`parse_sheet_with_states`].
#[cfg(test)]
pub fn parse_sheet(css: &str, rules: &mut Vec<Rule>) {
    parse_sheet_with_states(css, rules, false);
}

/// Parses a style sheet, keeping `:hover` and `:focus` selectors when
/// `states` (in a first-party page).
pub fn parse_sheet_with_states(css: &str, rules: &mut Vec<Rule>, states: bool) {
    let css = strip_comments(css);
    parse_rules(&css, None, rules, states);
}

/// `media` is the condition of an enclosing `@media`.
fn parse_rules(css: &str, media: Option<&Media>, rules: &mut Vec<Rule>, states: bool) {
    let mut rest = css;
    loop {
        rest = rest.trim_start_matches(|c: char| c.is_whitespace() || c == ';');
        // `<!--` and `-->` may wrap a sheet; CSS ignores them.
        if let Some(r) = rest.strip_prefix("<!--").or_else(|| rest.strip_prefix("-->")) {
            rest = r;
            continue;
        }
        if rest.is_empty() || rules.len() >= MAX_RULES {
            return;
        }
        let Some(open) = find_outside(rest, |c| c == '{' || c == ';') else { return };
        let prelude = rest[..open].trim();
        if rest.as_bytes()[open] == b';' {
            // An at-rule with no block (`@import`, `@charset`): skipped.
            rest = &rest[open + 1..];
            continue;
        }
        let body_start = open + 1;
        let close = matching_brace(rest, open).unwrap_or(rest.len());
        let body = &rest[body_start..close.max(body_start)];
        rest = rest.get(close + 1..).unwrap_or("");

        if let Some(at) = prelude.strip_prefix('@') {
            let (keyword, condition) = at.split_once(|c: char| c.is_whitespace()).unwrap_or((at, ""));
            if keyword.eq_ignore_ascii_case("media") {
                let inner = parse_media(condition);
                // Nested @media: the inner condition within the outer one.
                let both = match media {
                    Some(outer) => intersect(outer, &inner),
                    None => inner,
                };
                parse_rules(body, Some(&both), rules, states);
            }
            // Other at-rules (@font-face, @supports, @keyframes, @page) are skipped.
            continue;
        }
        let selectors: Vec<Selector> =
            prelude.split(',').filter_map(|s| parse_selector(s, states)).take(MAX_SELECTORS).collect();
        if selectors.is_empty() {
            continue;
        }
        let decls = parse_decls(body);
        if !decls.is_empty() {
            rules.push(Rule { selectors, decls, media: media.cloned() });
        }
    }
}

/// Declarations as a `style` attribute or a rule's block holds them.
pub fn parse_decls(block: &str) -> Vec<Decl> {
    let mut out = Vec::new();
    for part in split_outside(block, ';') {
        let Some((name, value)) = part.split_once(':') else { continue };
        let name = name.trim();
        let mut value = value.trim();
        // A custom property (`--name`) keeps its case, and may be empty.
        let custom = name.len() > 2 && name.starts_with("--");
        let name = if custom { name.to_string() } else { name.to_ascii_lowercase() };
        let ok = |c: char| c.is_ascii_alphanumeric() || c == '-' || (custom && (c == '_' || !c.is_ascii()));
        if name.is_empty() || (value.is_empty() && !custom) || !name.chars().all(ok) {
            continue;
        }
        let mut important = false;
        if let Some(bang) = value.rfind('!')
            && value[bang + 1..].trim().eq_ignore_ascii_case("important")
        {
            important = true;
            value = value[..bang].trim_end();
        }
        out.push(Decl { name, value: value.to_string(), important, needs: Needs::of(value) });
    }
    out
}

fn parse_selector(text: &str, states: bool) -> Option<Selector> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    let mut parts = Vec::new();
    let mut join = Combinator::Descendant;
    let mut chars = text.char_indices().peekable();
    let mut current = Compound::default();
    let mut has_current = false;
    while let Some(&(i, c)) = chars.peek() {
        match c {
            c if c.is_whitespace() || c == '>' => {
                if has_current {
                    parts.push((join, std::mem::take(&mut current)));
                    has_current = false;
                    join = Combinator::Descendant;
                }
                if c == '>' {
                    join = Combinator::Child;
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
                    return None;
                }
                if c == '.' {
                    current.classes.push(name.to_string());
                } else {
                    current.id = Some(name.to_string());
                }
                has_current = true;
            }
            '[' => {
                let close = text[i..].find(']')? + i;
                let inside = &text[i + 1..close];
                let (name, value) = match inside.split_once('=') {
                    Some((n, v)) => {
                        // `~=`, `^=` and the like aren't supported.
                        if n.ends_with(['~', '|', '^', '$', '*']) {
                            return None;
                        }
                        let v = v.trim().trim_matches(|c| c == '"' || c == '\'');
                        (n.trim(), Some(v.to_string()))
                    }
                    None => (inside.trim(), None),
                };
                if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
                {
                    return None;
                }
                current.attrs.push((name.to_ascii_lowercase(), value));
                has_current = true;
                while chars.peek().is_some_and(|&(j, _)| j <= close) {
                    chars.next();
                }
            }
            c if c.is_alphanumeric() || c == '-' || c == '_' => {
                if has_current {
                    // A type after something else in one compound isn't valid.
                    return None;
                }
                current.tag = Some(take_ident(text, &mut chars).to_ascii_lowercase());
                has_current = true;
            }
            ':' => {
                chars.next();
                // `::` starts a pseudo-element, which never matches.
                let name = take_ident(text, &mut chars);
                let is = |n: &str| name.eq_ignore_ascii_case(n);
                if is("link") || is("any-link") {
                    current.attrs.push(("href".to_string(), None));
                } else if is("root") {
                    current.pseudos.push(Pseudo::Root);
                } else if states && is("hover") {
                    current.states |= HOVER;
                } else if states && (is("focus") || is("focus-visible")) {
                    current.states |= FOCUS;
                } else {
                    return None;
                }
                has_current = true;
            }
            // Other pseudo-classes, pseudo-elements, `+`, `~` and anything else.
            _ => return None,
        }
    }
    if has_current {
        parts.push((join, current));
    } else if !parts.is_empty() {
        // A trailing combinator.
        return None;
    }
    (!parts.is_empty() && parts.len() <= MAX_COMPOUNDS).then_some(Selector { parts })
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

/// A media query list. Width features and `prefers-color-scheme` are
/// understood; screens are assumed light, and any other feature never matches.
pub fn parse_media(list: &str) -> Media {
    let mut ranges = Vec::new();
    for query in list.split(',') {
        if let Some(r) = parse_query(&query.to_ascii_lowercase()) {
            ranges.push(r);
        }
    }
    Media(ranges)
}

fn parse_query(q: &str) -> Option<(u32, u32)> {
    let (mut lo, mut hi) = Media::ALL;
    let q = q.trim();
    if q.is_empty() {
        return Some(Media::ALL);
    }
    let mut rest = q;
    loop {
        rest = rest.trim_start();
        if rest.is_empty() {
            break;
        }
        if let Some(r) = rest.strip_prefix('(') {
            let close = r.find(')')?;
            let feature = &r[..close];
            rest = &r[close + 1..];
            let (name, value) = feature.split_once(':').map(|(n, v)| (n.trim(), v.trim()))?;
            match name {
                "max-width" | "max-device-width" => hi = hi.min(px(value)?),
                "min-width" | "min-device-width" => lo = lo.max(px(value)?),
                "prefers-color-scheme" if value == "light" => {}
                _ => return None,
            }
            continue;
        }
        let word_end = rest.find(|c: char| c.is_whitespace() || c == '(').unwrap_or(rest.len());
        let word = &rest[..word_end];
        rest = &rest[word_end..];
        match word {
            "and" | "only" | "screen" | "all" => {}
            // `not`, `print`, `speech`, and anything unknown.
            _ => return None,
        }
    }
    (lo <= hi).then_some((lo, hi))
}

/// A width in a media feature, as whole CSS pixels (`em` taken as 16 px).
fn px(value: &str) -> Option<u32> {
    let (num, unit) = split_number(value)?;
    let px = match unit {
        "px" | "" => num,
        "em" | "rem" => num * 16.0,
        _ => return None,
    };
    (px.is_finite() && px >= 0.0).then(|| px.min(100_000.0) as u32)
}

/// A number and the unit after it: `12.5px` is `(12.5, "px")`.
pub fn split_number(text: &str) -> Option<(f32, &str)> {
    let text = text.trim();
    let end = text
        .char_indices()
        .find(|&(i, c)| !(c.is_ascii_digit() || c == '.' || ((c == '-' || c == '+') && i == 0)))
        .map(|(i, _)| i)
        .unwrap_or(text.len());
    let num: f32 = text[..end].parse().ok()?;
    num.is_finite().then_some((num, &text[end..]))
}

fn intersect(a: &Media, b: &Media) -> Media {
    let mut out = Vec::new();
    for &(alo, ahi) in &a.0 {
        for &(blo, bhi) in &b.0 {
            let (lo, hi) = (alo.max(blo), ahi.min(bhi));
            if lo <= hi {
                out.push((lo, hi));
            }
        }
    }
    Media(out)
}

fn strip_comments(css: &str) -> String {
    let mut out = String::with_capacity(css.len());
    let mut rest = css;
    while let Some(start) = rest.find("/*") {
        out.push_str(&rest[..start]);
        match rest[start + 2..].find("*/") {
            Some(end) => rest = &rest[start + 2 + end + 2..],
            None => return out,
        }
        out.push(' ');
    }
    out.push_str(rest);
    out
}

/// The first byte index where `pred` holds, outside strings and parentheses.
fn find_outside(text: &str, pred: impl Fn(char) -> bool) -> Option<usize> {
    let mut quote = None;
    let mut depth = 0u32;
    for (i, c) in text.char_indices() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(c),
            (None, '(') => depth += 1,
            (None, ')') => depth = depth.saturating_sub(1),
            (None, c) if depth == 0 && pred(c) => return Some(i),
            _ => {}
        }
    }
    None
}

/// The index of the `}` matching the `{` at `open`.
fn matching_brace(text: &str, open: usize) -> Option<usize> {
    let mut depth = 0u32;
    let mut quote = None;
    for (i, c) in text[open..].char_indices() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(c),
            (None, '{') => depth += 1,
            (None, '}') => {
                depth -= 1;
                if depth == 0 {
                    return Some(open + i);
                }
            }
            _ => {}
        }
    }
    None
}

fn split_outside(text: &str, sep: char) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut rest = text;
    while let Some(i) = find_outside(rest, |c| c == sep) {
        parts.push(&rest[..i]);
        rest = &rest[i + 1..];
    }
    parts.push(rest);
    parts
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sheet(css: &str) -> Vec<Rule> {
        let mut rules = Vec::new();
        parse_sheet(css, &mut rules);
        rules
    }

    #[test]
    fn rules_selectors_and_declarations() {
        let rules = sheet(
            "/* hi */ p, .a.b { color: red; margin:0 !important } \
             td > a#go[href] { font-weight: bold }",
        );
        assert_eq!(rules.len(), 2);
        assert_eq!(rules[0].selectors.len(), 2);
        assert_eq!(
            rules[0].decls,
            vec![
                Decl { name: "color".into(), value: "red".into(), important: false, needs: Needs::default() },
                Decl { name: "margin".into(), value: "0".into(), important: true, needs: Needs::default() },
            ]
        );
        let s = &rules[1].selectors[0];
        assert_eq!(s.parts.len(), 2);
        assert_eq!(s.parts[1].0, Combinator::Child);
        assert_eq!(s.parts[1].1.id.as_deref(), Some("go"));
        assert_eq!(s.specificity(), 10_000 + 100 + 2);
    }

    #[test]
    fn selectors_that_cant_match_here_are_dropped_not_the_rule() {
        let rules = sheet(
            "a:visited, p { color: red } u + .body { x: y } p::before { content: 'x' } a:hover::after { x: y }",
        );
        assert_eq!(rules.len(), 1, "only the rule with a usable selector stays");
        assert_eq!(rules[0].selectors.len(), 1);
        assert_eq!(rules[0].selectors[0].parts[0].1.tag.as_deref(), Some("p"));
    }

    #[test]
    fn link_matches_what_has_an_address() {
        let rules =
            sheet("a:link, .x :any-link { color: red } a:visited, a::link, a:link(x) { color: blue }");
        assert_eq!(rules.len(), 1);
        let s = &rules[0].selectors;
        assert_eq!((s[0].specificity(), s[1].specificity()), (101, 200), "it counts as a class does");
        let dom = Dom::parse("<a id=to href=x>x</a><a id=no>x</a>");
        let parent = |n: usize| dom.nodes[n].parent;
        let matches = |id: &str| {
            let el = dom.descendants(crate::dom::DOCUMENT).find(|&i| dom.attr(i, "id") == Some(id)).unwrap();
            s[0].matches(&dom, el, &parent, &|_| 0)
        };
        assert!(matches("to") && !matches("no"));
    }

    #[test]
    fn hover_and_focus_are_states_a_compound_asks_for() {
        let mut rules = Vec::new();
        parse_sheet_with_states(
            ".card:hover .title, a:focus-visible, button:hover:focus { color: red }",
            &mut rules,
            true,
        );
        let mut without = Vec::new();
        parse_sheet(".card:hover .title { color: red }", &mut without);
        assert!(without.is_empty(), "dropped where they can't match");
        let s = &rules[0].selectors;
        assert_eq!(s.len(), 3);
        assert_eq!(s[0].parts[0].1.states, HOVER);
        assert_eq!(s[0].parts[1].1.states, 0);
        assert_eq!(s[0].states(), HOVER);
        assert_eq!(s[1].states(), FOCUS);
        assert_eq!(s[2].states(), HOVER | FOCUS);
        // A state counts as a class does.
        assert_eq!(s[0].specificity(), 300);
        let dom = Dom::parse("<div class=card><p class=title>x</p></div>");
        let p =
            dom.descendants(crate::dom::DOCUMENT).find(|&i| dom.attr(i, "class") == Some("title")).unwrap();
        let card = dom.nodes[p].parent.unwrap();
        let parent = |n: usize| dom.nodes[n].parent;
        assert!(!s[0].matches(&dom, p, &parent, &|_| 0));
        assert!(s[0].matches(&dom, p, &parent, &|e| if e == card { HOVER } else { 0 }));
        assert!(!s[0].matches(&dom, p, &parent, &|e| if e == p { HOVER } else { 0 }));
    }

    #[test]
    fn media_queries_become_width_ranges() {
        let rules = sheet(
            "@media only screen and (max-width: 600px) { .col { width: 100% } } \
             @media (min-width: 30em) and (max-width: 900px), print { p { x: y } } \
             @media print { p { color: red } } \
             @media (prefers-color-scheme: dark) { p { color: white } }",
        );
        assert_eq!(rules.len(), 4);
        assert_eq!(rules[0].media, Some(Media(vec![(0, 600)])));
        assert_eq!(rules[1].media, Some(Media(vec![(480, 900)])));
        assert_eq!(rules[2].media, Some(Media(vec![])), "print never applies");
        assert_eq!(rules[3].media, Some(Media(vec![])), "screens are light for now");
        assert!(rules[0].media.as_ref().unwrap().applies(600));
        assert!(!rules[0].media.as_ref().unwrap().applies(601));
    }

    #[test]
    fn mistakes_leave_out_only_what_theyre_in() {
        let rules = sheet(
            "@import url(x.css); p { color: red; : ; bad; margin: } @font-face { src: x } b { x: \"};{\" }",
        );
        assert_eq!(rules.len(), 2);
        assert_eq!(rules[0].decls.len(), 1);
        assert_eq!(rules[1].decls[0].value, "\"};{\"");
        // Unclosed blocks end at the end of the sheet.
        assert_eq!(sheet("p { color: red").len(), 1);
        assert_eq!(sheet("<!-- p { color: red } -->").len(), 1);
    }

    #[test]
    fn matching_walks_up_for_descendant_and_one_step_for_child() {
        let dom =
            Dom::parse("<div class='x'><table><tr><td><a id='go' href='#'>go</a></td></tr></table></div>");
        let mut parents = vec![None; dom.nodes.len()];
        for (i, n) in dom.nodes.iter().enumerate() {
            parents[i] = n.parent;
        }
        let parent = |i: usize| parents[i];
        let a = (0..dom.nodes.len()).find(|&i| dom.tag(i).is_some_and(|t| &**t == "a")).unwrap();
        let check = |sel: &str| parse_selector(sel, false).unwrap().matches(&dom, a, &parent, &|_| 0);
        assert!(check(".x a"));
        assert!(check("div td > a#go[href]"));
        assert!(check("*"));
        assert!(!check("div > a"));
        assert!(!check(".y a"));
        assert!(check("[href='#']"));
        assert!(!check("[href=x]"));
    }
}
