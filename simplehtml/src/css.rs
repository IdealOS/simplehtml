//! Style sheets from `<style>` blocks and `style` attributes: rules, their
//! selectors and declarations, and the `@media` conditions email uses to switch
//! layouts on narrow screens.
//!
//! A selector that can never match here (see [`crate::selector`]) is dropped,
//! and a rule left with no selectors is dropped. `@supports` asks what this
//! can draw, so a page's plainer rules are used where it can't.
//! Mistakes leave out only what they're in, as CSS's error recovery does.

use crate::selector::{Selector, parse_selector};
use crate::style;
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

/// The most rules kept from one document's sheets, and the most selectors in a rule.
const MAX_RULES: usize = 4000;
const MAX_SELECTORS: usize = 64;
/// What a page's rules may use.
#[derive(Clone, Copy, Debug, Default)]
pub struct Uses {
    /// `:hover` and `:focus` selectors (in a first-party page), which
    /// otherwise can't match.
    pub states: bool,
    /// Flexbox, grid and the rest of [`style::Style::apply_first_party`].
    pub page_styles: bool,
}

/// Parses a style sheet of a page that's neither first-party nor a web page.
#[cfg(test)]
pub fn parse_sheet(css: &str, rules: &mut Vec<Rule>) {
    parse_sheet_with(css, rules, Uses::default());
}

/// Parses a style sheet.
pub fn parse_sheet_with(css: &str, rules: &mut Vec<Rule>, uses: Uses) {
    let css = strip_comments(css);
    parse_rules(&css, None, rules, uses, 0);
}

/// How deep `@media` and `@supports` go in one another, and `@supports`'
/// brackets.
const MAX_NESTING: usize = 32;

/// `media` is the condition of an enclosing `@media`.
fn parse_rules(css: &str, media: Option<&Media>, rules: &mut Vec<Rule>, uses: Uses, depth: usize) {
    if depth > MAX_NESTING {
        return;
    }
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
            // `@supports(` and `@media(` need no space.
            let end = at.find(|c: char| c.is_whitespace() || c == '(').unwrap_or(at.len());
            let (keyword, condition) = at.split_at(end);
            if keyword.eq_ignore_ascii_case("media") {
                let inner = parse_media(condition);
                // Nested @media: the inner condition within the outer one.
                let both = match media {
                    Some(outer) => intersect(outer, &inner),
                    None => inner,
                };
                parse_rules(body, Some(&both), rules, uses, depth + 1);
            } else if keyword.eq_ignore_ascii_case("supports") && supports(condition, uses, 0) == Some(true) {
                parse_rules(body, media, rules, uses, depth + 1);
            }
            // Other at-rules (@font-face, @keyframes, @page) are skipped.
            continue;
        }
        let selectors: Vec<Selector> = split_outside(prelude, ',')
            .into_iter()
            .filter_map(|s| parse_selector(s, uses.states).ok())
            .take(MAX_SELECTORS)
            .collect();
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

/// Whether an `@supports` condition holds: whether what it asks about is
/// drawn here. `None` if it isn't valid.
fn supports(condition: &str, uses: Uses, depth: usize) -> Option<bool> {
    let word = |t: &str, w: &str| {
        let rest = t.get(..w.len()).filter(|s| s.eq_ignore_ascii_case(w)).map(|_| t[w.len()..].to_string());
        rest.filter(|r| r.starts_with(|c: char| c.is_whitespace() || c == '('))
    };
    let c = condition.trim();
    if depth > MAX_NESTING {
        return None;
    }
    if let Some(rest) = word(c, "not") {
        let (holds, rest) = supports_one(rest.trim(), uses, depth)?;
        return rest.trim().is_empty().then_some(!holds);
    }
    let (mut holds, mut rest) = supports_one(c, uses, depth)?;
    // All `and` or all `or`: mixed, they need brackets.
    let mut joined = None;
    loop {
        let t = rest.trim();
        if t.is_empty() {
            return Some(holds);
        }
        let (and, next) = match (word(t, "and"), word(t, "or")) {
            (Some(n), _) => (true, n),
            (_, Some(n)) => (false, n),
            _ => return None,
        };
        if joined.is_some_and(|j| j != and) {
            return None;
        }
        joined = Some(and);
        let (more, after) = supports_one(next.trim(), uses, depth)?;
        holds = if and { holds && more } else { holds || more };
        rest = after;
    }
}

/// The bracketed condition `t` starts with, and what's after it.
fn supports_one(t: &str, uses: Uses, depth: usize) -> Option<(bool, String)> {
    let open = t.find('(')?;
    let inner = &t[open + 1..];
    let close = closing_paren(inner)?;
    let (inner, rest) = (inner[..close].trim(), inner[close + 1..].to_string());
    let holds = match t[..open].trim() {
        "" => match inner.split_once(':') {
            Some((name, value)) if !name.contains('(') => {
                let value = value.trim();
                !value.is_empty() && style::supports(name.trim(), value, uses.page_styles)
            }
            _ => supports(inner, uses, depth + 1)?,
        },
        f if f.eq_ignore_ascii_case("selector") => parse_selector(inner, uses.states).is_ok(),
        // `font-tech()` and the like.
        _ => false,
    };
    Some((holds, rest))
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

/// The index in `inner` (the text after a `(`) of the bracket that closes it.
pub fn closing_paren(inner: &str) -> Option<usize> {
    let (mut depth, mut quote) = (0usize, None);
    for (i, c) in inner.char_indices() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(c),
            (None, '(') => depth += 1,
            (None, ')') if depth == 0 => return Some(i),
            (None, ')') => depth -= 1,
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

pub fn split_outside(text: &str, sep: char) -> Vec<&str> {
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
    use crate::dom::Dom;
    use crate::selector::{Combinator, FOCUS, HOVER, Matcher, Page};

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
            "a:visited, p { color: red } u || .body { x: y } p::before { content: 'x' } a:hover::after { x: y }",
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
            s[0].matches(
                &Page { dom: &dom, matcher: &Matcher::default(), parent: &parent, state: &|_| 0 },
                el,
            )
        };
        assert!(matches("to") && !matches("no"));
    }

    #[test]
    fn hover_and_focus_are_states_a_compound_asks_for() {
        let mut rules = Vec::new();
        parse_sheet_with(
            ".card:hover .title, a:focus-visible, button:hover:focus { color: red }",
            &mut rules,
            Uses { states: true, page_styles: true },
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
        let matcher = Matcher::default();
        let hovered = |on: Option<usize>| {
            let state = |e: usize| if Some(e) == on { HOVER } else { 0 };
            s[0].matches(&Page { dom: &dom, matcher: &matcher, parent: &parent, state: &state }, p)
        };
        assert!(!hovered(None) && hovered(Some(card)) && !hovered(Some(p)));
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
    fn supports_asks_what_is_drawn() {
        let on = |c: &str, page_styles| {
            let mut rules = Vec::new();
            let css = format!("@supports {c} {{ p {{ color: red }} }}");
            parse_sheet_with(&css, &mut rules, Uses { states: false, page_styles });
            !rules.is_empty()
        };
        for (c, web, mail) in [
            ("(color: red)", true, true),
            ("(display: grid)", true, false),
            ("not (display: grid)", false, true),
            ("(display:grid) and (width: calc(1px * 2))", true, false),
            ("(position: sticky) or (display: flex)", true, false),
            ("(position: sticky)", false, false),
            ("(--a: b)", true, true),
            ("(width: var(--a))", true, true),
            ("(nothing: x)", false, false),
            ("((color: red) and (not (color: nope)))", true, true),
            ("selector(a:first-child) and (not selector(a:has(b)))", true, true),
            ("(color: red) and (color: red) or (color: red)", false, false),
            ("color: red", false, false),
            ("(color: red) nonsense", false, false),
        ] {
            assert_eq!((on(c, true), on(c, false)), (web, mail), "{c}");
        }
        let rules = sheet("@supports(color:red){@media(max-width:9px){p{color:red}}} a{color:red}");
        assert_eq!((rules.len(), rules[0].media.clone()), (2, Some(Media(vec![(0, 9)]))));
        assert!(!on(&"(".repeat(9999), true));
        assert!(!on(&format!("{}color:red{}", "(".repeat(999), ")".repeat(999)), true));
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
        let check = |sel: &str| {
            let page = Page { dom: &dom, matcher: &Matcher::default(), parent: &parent, state: &|_| 0 };
            parse_selector(sel, false).unwrap().matches(&page, a)
        };
        assert!(check(".x a"));
        assert!(check("div td > a#go[href]"));
        assert!(check("*"));
        assert!(!check("div > a"));
        assert!(!check(".y a"));
        assert!(check("[href='#']"));
        assert!(!check("[href=x]"));
    }
}
