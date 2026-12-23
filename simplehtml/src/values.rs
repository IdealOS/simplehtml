//! Values that depend on more than themselves: custom properties and `var()`,
//! `calc()` and its kin, and the units that depend on the view or the root
//! element's font size.
//!
//! `var()` and those units are replaced in a declaration's text, for each
//! width band, before [`crate::style::Style::apply`] reads it. Everything here
//! is bounded: a page can't make a short sheet into a long value.

use std::borrow::Cow;
use std::collections::HashMap;
use std::rc::Rc;

use crate::style::{Calc, Length, MAX_LENGTH, MAX_PERCENT};

/// The longest value `var()` makes, in bytes: longer ones are invalid.
const MAX_VALUE: usize = 16 * 1024;
/// How deep `var()`s go through one another, and brackets in `calc()`.
const MAX_NESTING: usize = 24;
/// How many bytes of values one document may put `var()`s in.
pub const VAR_BUDGET: usize = 32 << 20;

/// What a declaration's value needs before it can be read.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Needs {
    /// It has a `var()`.
    pub vars: bool,
    /// It has a unit of the view's size (`vw`, `vh` and so on).
    pub view: bool,
    /// It has a `rem`.
    pub rem: bool,
}

impl Needs {
    pub fn any(self) -> bool {
        self.vars | self.view | self.rem
    }

    pub fn of(value: &str) -> Needs {
        // Nearly every value needs nothing: `var()` and the view's units have
        // a `v`, and `rem` is the rest.
        let b = value.as_bytes();
        let may = |i: usize| match b[i] | 0x20 {
            b'v' => true,
            b'r' => b.get(i + 1).is_some_and(|c| c | 0x20 == b'e'),
            _ => false,
        };
        if !(0..b.len()).any(may) {
            return Needs::default();
        }
        let mut n = Needs { vars: find_var(value).is_some(), ..Needs::default() };
        each_unit(value, |_, unit, _| match unit_kind(unit) {
            Some(Unit::Rem) => n.rem = true,
            Some(_) => n.view = true,
            None => {}
        });
        n
    }
}

/// An element's custom properties (`--name`): its own, over its parent's.
#[derive(Debug, Default)]
pub struct Vars {
    /// `None` hides the parent's: `initial`, or a value that can't be made.
    own: HashMap<String, Option<Rc<str>>>,
    parent: Option<Rc<Vars>>,
}

impl Vars {
    pub fn get(&self, name: &str) -> Option<Rc<str>> {
        let mut at = Some(self);
        while let Some(v) = at {
            if let Some(found) = v.own.get(name) {
                return found.clone();
            }
            at = v.parent.as_deref();
        }
        None
    }

    /// The custom properties of an element that declares `own` (name and
    /// value, the last of a name winning), under `parent`'s.
    pub fn declare(own: &[(&str, &str)], parent: &Rc<Vars>, budget: &mut usize) -> Vars {
        let mut made = Making {
            raw: own.iter().copied().collect(),
            parent,
            done: HashMap::new(),
            doing: Vec::new(),
            budget,
        };
        let names: Vec<&str> = made.raw.keys().copied().collect();
        for n in names {
            made.get(n);
        }
        let own = made.done.into_iter().map(|(n, v)| (n.to_string(), v)).collect();
        Vars { own, parent: Some(parent.clone()) }
    }
}

/// An element's custom properties as they're worked out: each may use others.
struct Making<'a> {
    raw: HashMap<&'a str, &'a str>,
    parent: &'a Vars,
    done: HashMap<&'a str, Option<Rc<str>>>,
    /// The ones being worked out: one that needs itself is invalid.
    doing: Vec<&'a str>,
    budget: &'a mut usize,
}

impl<'a> Making<'a> {
    fn get(&mut self, name: &str) -> Option<Rc<str>> {
        let Some((&name, &raw)) = self.raw.get_key_value(name) else { return self.parent.get(name) };
        if let Some(v) = self.done.get(name) {
            return v.clone();
        }
        if self.doing.contains(&name) || self.doing.len() >= MAX_NESTING {
            return None;
        }
        self.doing.push(name);
        let value: Option<Rc<str>> = match raw.trim() {
            v if v.eq_ignore_ascii_case("initial") => None,
            v if ["inherit", "unset", "revert"].iter().any(|k| v.eq_ignore_ascii_case(k)) => {
                self.parent.get(name)
            }
            v if find_var(v).is_none() => Some(v.into()),
            v => {
                let mut budget = *self.budget;
                let made = substitute(v, &mut |n| self.get(n), &mut budget, 0);
                *self.budget = budget.min(*self.budget);
                made.map(|v| v.trim().into())
            }
        };
        self.doing.pop();
        self.done.insert(name, value.clone());
        value
    }
}

/// `value` with its `var()`s replaced by what `get` gives for their names, or
/// by their fallbacks. `None` if one has neither, which makes the declaration
/// invalid.
pub fn with_vars(value: &str, vars: &Vars, budget: &mut usize) -> Option<String> {
    substitute(value, &mut |n| vars.get(n), budget, 0)
}

/// The names of the custom properties `value`'s `var()`s ask for.
pub fn var_names(value: &str) -> impl Iterator<Item = &str> {
    let mut rest = value;
    std::iter::from_fn(move || {
        let inner = &rest[find_var(rest)? + 4..];
        rest = inner;
        let end = inner.find([',', ')']).unwrap_or(inner.len());
        Some(inner[..end].trim())
    })
}

fn substitute(
    value: &str,
    get: &mut dyn FnMut(&str) -> Option<Rc<str>>,
    budget: &mut usize,
    depth: usize,
) -> Option<String> {
    if depth > MAX_NESTING || value.len() > MAX_VALUE || *budget < value.len() {
        return None;
    }
    *budget -= value.len();
    let mut out = String::with_capacity(value.len());
    let mut rest = value;
    while let Some(at) = find_var(rest) {
        out.push_str(&rest[..at]);
        let inner = &rest[at + 4..];
        let close = closing(inner)?;
        let (name, fallback) = match inner[..close].split_once(',') {
            Some((n, f)) => (n.trim(), Some(f)),
            None => (inner[..close].trim(), None),
        };
        if !name.starts_with("--") {
            return None;
        }
        match (get(name), fallback) {
            (Some(v), _) => out.push_str(&v),
            (None, Some(f)) => out.push_str(substitute(f, get, budget, depth + 1)?.trim()),
            (None, None) => return None,
        }
        if out.len() > MAX_VALUE {
            return None;
        }
        rest = &inner[close + 1..];
    }
    out.push_str(rest);
    *budget = budget.saturating_sub(out.len());
    (out.len() <= MAX_VALUE).then_some(out)
}

/// Where the next `var(` starts, if it isn't the end of a longer name.
fn find_var(v: &str) -> Option<usize> {
    let b = v.as_bytes();
    (0..b.len().saturating_sub(3)).find(|&i| {
        b[i + 3] == b'('
            && b[i..i + 3].eq_ignore_ascii_case(b"var")
            && (i == 0 || !(b[i - 1].is_ascii_alphanumeric() || b[i - 1] == b'-' || b[i - 1] == b'_'))
    })
}

/// The index in `inner` (the text after a `(`) of the bracket that closes it.
fn closing(inner: &str) -> Option<usize> {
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

enum Unit {
    Width,
    Height,
    Least,
    Most,
    Rem,
}

fn unit_kind(unit: &str) -> Option<Unit> {
    let is = |names: &[&str]| names.iter().any(|n| unit.eq_ignore_ascii_case(n));
    Some(match unit.len() {
        2 if is(&["vw", "vi"]) => Unit::Width,
        2 if is(&["vh", "vb"]) => Unit::Height,
        3 if is(&["rem"]) => Unit::Rem,
        3 if is(&["svw", "lvw", "dvw"]) => Unit::Width,
        3 if is(&["svh", "lvh", "dvh"]) => Unit::Height,
        4 if is(&["vmin"]) => Unit::Least,
        4 if is(&["vmax"]) => Unit::Most,
        _ => return None,
    })
}

/// Calls `f` with each number that has a unit, outside quotes and names: the
/// number, the unit, and where they are.
fn each_unit(v: &str, mut f: impl FnMut(&str, &str, std::ops::Range<usize>)) {
    let b = v.as_bytes();
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        if c == b'"' || c == b'\'' {
            i += 1;
            while i < b.len() && b[i] != c {
                i += 1;
            }
            i += 1;
        } else if c.is_ascii_alphabetic() || matches!(c, b'_' | b'#') || c >= 0x80 {
            // A name, or a colour: `h2rem` holds no `2rem`.
            let start = i;
            while i < b.len()
                && (b[i].is_ascii_alphanumeric() || matches!(b[i], b'-' | b'_' | b'#') || b[i] >= 0x80)
            {
                i += 1;
            }
            // Nor does an address.
            if b.get(i) == Some(&b'(') && b[start..i].eq_ignore_ascii_case(b"url") {
                i = closing(&v[i + 1..]).map_or(b.len(), |c| i + 1 + c);
            }
        } else if c.is_ascii_digit() || (c == b'.' && b.get(i + 1).is_some_and(u8::is_ascii_digit)) {
            let start = i;
            while i < b.len() && (b[i].is_ascii_digit() || b[i] == b'.') {
                i += 1;
            }
            let unit = i;
            while i < b.len() && b[i].is_ascii_alphabetic() {
                i += 1;
            }
            if i > unit {
                f(&v[start..unit], &v[unit..i], start..i);
            }
        } else {
            i += 1;
        }
    }
}

/// The sizes the units of the view and the root stand for, in a width band.
#[derive(Clone, Copy, Debug)]
pub struct Sizes {
    /// The view's width: the band's narrowest, so nothing made to fit the
    /// view is wider than it.
    pub width: f32,
    pub height: f32,
    /// The root element's font size.
    pub rem: f32,
    /// Whether `vw` is a share of the containing block instead.
    pub share: bool,
}

/// `value` with the units that depend on `sizes` written in `px`.
pub fn with_sizes<'v>(value: &'v str, sizes: &Sizes) -> Cow<'v, str> {
    let mut out = String::new();
    let mut done = 0;
    each_unit(value, |n, unit, at| {
        let (Some(kind), Ok(n)) = (unit_kind(unit), n.parse::<f32>()) else { return };
        let of = match kind {
            Unit::Rem => sizes.rem,
            Unit::Width => sizes.width,
            Unit::Height => sizes.height,
            Unit::Least => sizes.width.min(sizes.height),
            Unit::Most => sizes.width.max(sizes.height),
        };
        out.push_str(&value[done..at.start]);
        match kind {
            Unit::Width if sizes.share => out.push_str(&format!("{n}%")),
            _ => {
                let part = if matches!(kind, Unit::Rem) { 1.0 } else { 100.0 };
                out.push_str(&format!("{}px", (n * of / part).min(MAX_LENGTH)));
            }
        }
        done = at.end;
    });
    if done == 0 {
        return Cow::Borrowed(value);
    }
    out.push_str(&value[done..]);
    Cow::Owned(out)
}

/// What a `calc()` expression comes to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Sum {
    Number(f32),
    Length(Calc),
}

/// Reads `calc()`, `min()`, `max()`, `clamp()` or `env()`, with `px` for its
/// lengths; `None` for anything else, or an expression layout can't work out
/// (two different percentages compared).
pub fn calc(v: &str, px: &dyn Fn(&str) -> Option<f32>) -> Option<Sum> {
    let v = v.trim();
    if !v.ends_with(')') || !v.starts_with(|c: char| c.is_ascii_alphabetic() || c == '-') {
        return None;
    }
    let mut r = Reader { rest: v, px };
    let sum = r.value(0)?;
    if !r.rest.trim().is_empty() {
        return None;
    }
    let ok = |v: f32| v.is_finite();
    match sum {
        Sum::Number(n) => ok(n).then_some(sum),
        Sum::Length(c) => [c.percent, c.px, c.min, c.max].into_iter().all(ok).then_some(sum),
    }
}

/// A `calc()` that's a length, as simply as it can be said.
pub fn length(c: Calc) -> Length {
    if c.percent == 0.0 {
        return Length::Px(c.of(0.0));
    }
    if c.px == 0.0 && c.min <= -MAX_LENGTH && c.max >= MAX_LENGTH {
        return Length::Percent(c.percent.clamp(-MAX_PERCENT, MAX_PERCENT));
    }
    let px = |v: f32| v.clamp(-MAX_LENGTH, MAX_LENGTH);
    Length::Calc(Calc {
        percent: c.percent.clamp(-MAX_PERCENT, MAX_PERCENT),
        px: px(c.px),
        min: px(c.min),
        max: px(c.max),
    })
}

struct Reader<'v, 'p> {
    rest: &'v str,
    px: &'p dyn Fn(&str) -> Option<f32>,
}

impl Reader<'_, '_> {
    fn sum(&mut self, depth: usize) -> Option<Sum> {
        let mut total = self.product(depth)?;
        loop {
            let t = self.rest.trim_start();
            // `+` and `-` need spaces round them: `1 -1` isn't a sum.
            let minus = match t.as_bytes() {
                [b'+', b' ' | b'\t' | b'\n' | b'\r' | b'(', ..] => false,
                [b'-', b' ' | b'\t' | b'\n' | b'\r' | b'(', ..] => true,
                _ => return Some(total),
            };
            self.rest = &t[1..];
            let more = self.product(depth)?;
            total = add(total, if minus { times(more, -1.0) } else { more })?;
        }
    }

    fn product(&mut self, depth: usize) -> Option<Sum> {
        let mut total = self.value(depth)?;
        loop {
            let t = self.rest.trim_start();
            match t.as_bytes().first() {
                Some(b'*') => {
                    self.rest = &t[1..];
                    total = match (total, self.value(depth)?) {
                        (a, Sum::Number(n)) | (Sum::Number(n), a) => times(a, n),
                        _ => return None,
                    };
                }
                Some(b'/') => {
                    self.rest = &t[1..];
                    let Sum::Number(n) = self.value(depth)? else { return None };
                    if n == 0.0 {
                        return None;
                    }
                    total = times(total, 1.0 / n);
                }
                _ => return Some(total),
            }
        }
    }

    fn value(&mut self, depth: usize) -> Option<Sum> {
        if depth > MAX_NESTING {
            return None;
        }
        self.rest = self.rest.trim_start();
        let b = self.rest.as_bytes();
        let digits = b.strip_prefix(b"-").or(b.strip_prefix(b"+")).unwrap_or(b);
        if digits.first().is_some_and(|c| c.is_ascii_digit() || *c == b'.') {
            let sign = b.len() - digits.len();
            let end = digits.iter().position(|c| !(c.is_ascii_alphanumeric() || matches!(c, b'.' | b'%')));
            let (t, rest) = self.rest.split_at(sign + end.unwrap_or(digits.len()));
            self.rest = rest;
            if let Some(p) = t.strip_suffix('%') {
                return Some(Sum::Length(Calc { percent: p.parse().ok()?, ..Calc::px(0.0) }));
            }
            return match t.parse::<f32>() {
                Ok(n) => Some(Sum::Number(n)),
                Err(_) => (self.px)(t).map(|v| Sum::Length(Calc::px(v))),
            };
        }
        let open = self.rest.find('(')?;
        let name = self.rest[..open].to_ascii_lowercase();
        self.rest = &self.rest[open + 1..];
        match name.as_str() {
            "" | "calc" | "-webkit-calc" | "-moz-calc" => {
                let v = self.sum(depth + 1)?;
                self.close()?;
                Some(v)
            }
            "min" | "max" => {
                let mut v = self.sum(depth + 1)?;
                while self.comma() {
                    v = pick(v, self.sum(depth + 1)?, name == "max")?;
                }
                self.close()?;
                Some(v)
            }
            "clamp" => {
                let lo = self.sum(depth + 1)?;
                self.comma().then_some(())?;
                let v = self.sum(depth + 1)?;
                self.comma().then_some(())?;
                let hi = self.sum(depth + 1)?;
                self.close()?;
                pick(pick(v, hi, false)?, lo, true)
            }
            // What the device's own edges cover (a notch): nothing here.
            "env" => {
                let end = closing(self.rest)?;
                self.rest = &self.rest[end + 1..];
                Some(Sum::Length(Calc::px(0.0)))
            }
            _ => None,
        }
    }

    fn comma(&mut self) -> bool {
        let t = self.rest.trim_start();
        let comma = t.strip_prefix(',');
        self.rest = comma.unwrap_or(t);
        comma.is_some()
    }

    fn close(&mut self) -> Option<()> {
        self.rest = self.rest.trim_start().strip_prefix(')')?;
        Some(())
    }
}

fn add(a: Sum, b: Sum) -> Option<Sum> {
    Some(match (a, b) {
        (Sum::Number(a), Sum::Number(b)) => Sum::Number(a + b),
        (Sum::Length(a), Sum::Length(b)) => {
            // Two that are each held within limits come to no one share.
            let (a, b) = if b.fixed() { (a, b) } else { (b, a) };
            if b.fixed() {
                let by = b.of(0.0);
                let limit = |l: f32| if l.abs() >= MAX_LENGTH { l } else { l + by };
                Sum::Length(Calc { percent: a.percent, px: a.px + by, min: limit(a.min), max: limit(a.max) })
            } else if !a.limited() && !b.limited() {
                Sum::Length(Calc { percent: a.percent + b.percent, px: a.px + b.px, ..a })
            } else {
                return None;
            }
        }
        _ => return None,
    })
}

fn times(v: Sum, by: f32) -> Sum {
    match v {
        Sum::Number(n) => Sum::Number(n * by),
        Sum::Length(c) => {
            let (min, max) = if by < 0.0 { (c.max, c.min) } else { (c.min, c.max) };
            // Limits there aren't stay as far as they go.
            let limit = |l: f32| {
                if l.abs() >= MAX_LENGTH { MAX_LENGTH.copysign(l * by) } else { l * by }
            };
            Sum::Length(Calc { percent: c.percent * by, px: c.px * by, min: limit(min), max: limit(max) })
        }
    }
}

/// The larger or the smaller of two.
fn pick(a: Sum, b: Sum, larger: bool) -> Option<Sum> {
    let of = |a: f32, b: f32| if larger { a.max(b) } else { a.min(b) };
    Some(match (a, b) {
        (Sum::Number(a), Sum::Number(b)) => Sum::Number(of(a, b)),
        (Sum::Length(a), Sum::Length(b)) => {
            let (a, b) = if b.fixed() { (a, b) } else { (b, a) };
            if b.fixed() {
                let l = b.of(0.0);
                if a.fixed() {
                    return Some(Sum::Length(Calc::px(of(a.of(0.0), l))));
                }
                Sum::Length(Calc { min: of(a.min, l), max: of(a.max, l), ..a })
            } else if a.percent == b.percent && !a.limited() && !b.limited() {
                Sum::Length(Calc { px: of(a.px, b.px), ..a })
            } else if a.px == b.px && !a.limited() && !b.limited() {
                Sum::Length(Calc { percent: of(a.percent, b.percent), ..a })
            } else {
                return None;
            }
        }
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vars(own: &[(&str, &str)], parent: &Rc<Vars>) -> Rc<Vars> {
        Rc::new(Vars::declare(own, parent, &mut VAR_BUDGET.clone()))
    }

    fn put(value: &str, v: &Vars) -> Option<String> {
        with_vars(value, v, &mut VAR_BUDGET.clone())
    }

    #[test]
    fn var_takes_the_nearest_value_or_its_fallback() {
        let root = vars(&[("--a", "red"), ("--b", " 2px  solid var(--a) ")], &Rc::default());
        let v = vars(&[("--a", "blue"), ("--gone", "initial")], &root);
        assert_eq!(put("var(--a)", &v).as_deref(), Some("blue"));
        assert_eq!(
            put("var( --b )", &v).as_deref(),
            Some("2px  solid red"),
            "worked out where it's declared"
        );
        assert_eq!(put("1px VAR(--no, var(--no2, 3px)) 4px", &v).as_deref(), Some("1px 3px 4px"));
        assert_eq!(put("rgb(var(--no, 1, 2, 3))", &v).as_deref(), Some("rgb(1, 2, 3)"));
        assert_eq!(put("a var(--no,) b", &v).as_deref(), Some("a  b"), "an empty fallback is one");
        assert_eq!(put("var(--no)", &v), None);
        assert_eq!(put("var(--gone)", &v), None);
        assert_eq!(put("var(--A)", &v), None, "names keep their case");
        assert_eq!(put("var(--a", &v), None);
        assert_eq!(put("myvar(--a)", &v).as_deref(), Some("myvar(--a)"));
    }

    #[test]
    fn vars_that_need_themselves_or_grow_without_end_are_invalid() {
        let none = Rc::default();
        let v = vars(&[("--a", "var(--b)"), ("--b", "var(--a)"), ("--c", "var(--c)"), ("--d", "1")], &none);
        assert_eq!([put("var(--a)", &v), put("var(--c)", &v)], [None, None]);
        assert_eq!(put("var(--d)", &v).as_deref(), Some("1"));
        // Each ten of the one before: 10^20 bytes, if they were made.
        let own: Vec<(String, String)> = (0..20)
            .map(|i| (format!("--v{}", i + 1), format!("var(--v{i})").repeat(10)))
            .chain([("--v0".to_string(), "x".to_string())])
            .collect();
        let own: Vec<(&str, &str)> = own.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
        let v = vars(&own, &none);
        assert_eq!(put("var(--v2)", &v).map(|v| v.len()), Some(100));
        assert_eq!(put("var(--v20)", &v), None);
        let deep = format!("{}1{}", "var(--no,".repeat(5000), ")".repeat(5000));
        assert_eq!(put(&deep, &v), None);
    }

    #[test]
    fn units_of_the_view_and_root_become_px() {
        let s = Sizes { width: 1000.0, height: 800.0, rem: 10.0, share: false };
        let of = |v: &str| with_sizes(v, &s).into_owned();
        assert_eq!(of("calc(50vw - 1.6rem) -2VH .5dvw"), "calc(500px - 16px) -16px 5px");
        assert_eq!(of("1vmin 1vmax 1lvh"), "8px 10px 8px");
        assert_eq!(of("#12rem h2rem 'a 1rem' url(1vw.png) 3em"), "#12rem h2rem 'a 1rem' url(1vw.png) 3em");
        assert_eq!(with_sizes("100vw", &Sizes { share: true, ..s }), "100%");
        assert_eq!(Needs::of("2px"), Needs::default());
        assert_eq!(Needs::of("var(--a) 1rem 2vw"), Needs { vars: true, view: true, rem: true });
    }

    fn len(v: &str) -> Option<Length> {
        match calc(v, &|t| crate::style::px(t, 20.0))? {
            Sum::Length(c) => Some(length(c)),
            Sum::Number(_) => None,
        }
    }

    #[test]
    fn calc_works_out_what_it_can_and_leaves_shares_to_layout() {
        assert_eq!(len("calc(2em + 10px * 3 - (4px / 2))"), Some(Length::Px(68.0)));
        assert_eq!(len("calc(100% / 4)"), Some(Length::Percent(25.0)));
        assert_eq!(len("max(1em, 30px, 5px)"), Some(Length::Px(30.0)));
        assert_eq!(len("env(safe-area-inset-top, 20px)"), Some(Length::Px(0.0)));
        assert_eq!(calc("calc(1.5 * 2)", &|_| None), Some(Sum::Number(3.0)));
        let at = |v: &str, of: f32| match len(v) {
            Some(Length::Calc(c)) => c.of(of),
            l => panic!("{v}: {l:?}"),
        };
        assert_eq!(at("calc(100% - 40px)", 500.0), 460.0);
        assert_eq!(at("calc(-1 * (100% - 40px))", 500.0), -460.0);
        assert_eq!([at("min(100%, 600px)", 500.0), at("min(100%, 600px)", 900.0)], [500.0, 600.0]);
        assert_eq!(at("min(100% - 2em, 600px)", 500.0), 460.0);
        let c = "clamp(200px, 50%, 400px)";
        assert_eq!([at(c, 100.0), at(c, 600.0), at(c, 2000.0)], [200.0, 300.0, 400.0]);
        assert_eq!(at("calc(min(100%, 600px) / -2 + 10px)", 900.0), -290.0);
        for bad in
            ["calc(1px + 1)", "calc(1px * 1px)", "calc(1px / 0)", "calc(1px +1px)", "calc(1px", "calc()"]
        {
            assert_eq!(len(bad), None, "{bad}");
        }
        assert_eq!(len("calc(1px) 2px)"), None);
        assert_eq!(len("max(50%, 20% + 9px)"), None, "which is larger depends on the room");
        assert_eq!(len(&format!("{}1px{}", "calc(".repeat(9999), ")".repeat(9999))), None);
    }
}
