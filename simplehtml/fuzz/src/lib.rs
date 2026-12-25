//! What the fuzz targets share: the checks every page must pass, and the
//! generators that turn fuzz bytes into HTML and trees.
//!
//! Every target ends in [`check`], which panics where
//! [`simplehtml::layout::check_widths`] finds something broken: the checks the
//! regression tests (`tests/regressions/`) run too.

use libfuzzer_sys::arbitrary::{Result, Unstructured};
use simplehtml::layout::check_widths;
use simplehtml::style::{
    BackgroundSize, Border, BorderStyle, Calc, DecorationStyle, Display, Family, Length, LineHeight,
    ListStyle, OverflowWrap, Side, Style, TextAlign, TextOverflow, TextTransform, VerticalAlign, WhiteSpace,
};
use simplehtml::{Doc, Image, ImageSrc, Kind, Limits, Node, NodeId, Rgba, Role, VERSION};

pub mod email;

/// Widths every page is laid out at, besides the ones the input picks.
const WIDTHS: [f32; 3] = [1.0, 360.0, 600.0];

/// Up to four widths from the input, after [`WIDTHS`].
pub fn widths(u: &mut Unstructured) -> Vec<f32> {
    let mut out = WIDTHS.to_vec();
    for _ in 0..u.int_in_range(0..=4).unwrap_or(0) {
        out.push(match u.int_in_range(0..=3).unwrap_or(0) {
            0 => u.int_in_range(1..=2400).unwrap_or(1) as f32,
            1 => u.int_in_range(1..=20_000).unwrap_or(1) as f32,
            _ => u.int_in_range(100..=1000).unwrap_or(100) as f32 + 0.5,
        });
    }
    out
}

/// Panics, for the fuzzer to report, if `doc` or any of its layouts at
/// `widths` breaks what must hold ([`check_widths`]). `image_size` gives
/// images' natural sizes.
pub fn check(doc: &Doc, widths: &[f32], image_size: &dyn Fn(NodeId) -> Option<(f32, f32)>) {
    if let Err(e) = check_widths(doc, widths, image_size) {
        panic!("{e}");
    }
    // Its buttons' commands carried out, as a click does, and laid out again.
    if !doc.commands.is_empty() {
        let mut pressed = doc.clone();
        let mut changed = false;
        for &(button, _) in &doc.commands {
            changed |= pressed.run_command(button);
        }
        if changed && let Err(e) = check_widths(&pressed, &widths[widths.len() - 1..], image_size) {
            panic!("after its commands: {e}");
        }
        if pressed.dismiss()
            && let Err(e) = check_widths(&pressed, &widths[widths.len() - 1..], image_size)
        {
            panic!("after Escape: {e}");
        }
    }
}

/// Prints an input to stderr, when `FUZZ_SHOW` is set, to see a crash. The
/// text is made only then.
pub fn show(input: impl FnOnce() -> String) {
    if std::env::var_os("FUZZ_SHOW").is_some() {
        eprintln!("{}", input());
    }
}

/// Writes HTML to the file `FUZZ_SAVE` names, when it's set, as a regression
/// test (`tests/regressions/`, by `regress.sh`): a comment saying where it
/// came from and the widths to check it at, then the page.
pub fn save_html(target: &str, html: &str, widths: &[f32]) {
    if let Some(path) = std::env::var_os("FUZZ_SAVE") {
        let widths: Vec<String> = widths.iter().map(|w| w.to_string()).collect();
        let text = format!("<!-- fuzz target {target}; widths: {} -->\n{html}\n", widths.join(" "));
        std::fs::write(path, text).expect("FUZZ_SAVE");
    }
}

/// Writes a tree to the file `FUZZ_SAVE` names, when it's set, as a
/// regression test: the widths to check it at, its pictures' natural sizes
/// by node, and the tree.
pub fn save_tree(doc: &Doc, widths: &[f32], image_sizes: &[Option<(f32, f32)>]) {
    if let Some(path) = std::env::var_os("FUZZ_SAVE") {
        let saved = serde_json::json!({ "widths": widths, "image_sizes": image_sizes, "doc": doc });
        std::fs::write(path, serde_json::to_string_pretty(&saved).unwrap() + "\n").expect("FUZZ_SAVE");
    }
}

/// Natural sizes for images, from the input: none, or a size by node.
pub fn image_sizes(u: &mut Unstructured) -> Vec<Option<(f32, f32)>> {
    let mut out = Vec::new();
    for _ in 0..u.int_in_range(0..=8).unwrap_or(0) {
        out.push(if u.arbitrary().unwrap_or(false) {
            Some((u.int_in_range(0..=4000).unwrap_or(0) as f32, u.int_in_range(0..=4000).unwrap_or(0) as f32))
        } else {
            None
        });
    }
    out
}

// --- Trees -------------------------------------------------------------------

fn pick<T: Copy>(u: &mut Unstructured, from: &[T]) -> Result<T> {
    Ok(*u.choose(from)?)
}

/// A number for a length: usually a plausible one, sometimes anything at all,
/// as a tree from a misbehaving worker could hold.
fn number(u: &mut Unstructured, plausible: std::ops::RangeInclusive<i32>) -> Result<f32> {
    Ok(match u.int_in_range(0..=9)? {
        0 => u.arbitrary::<f32>()?,
        1 => pick(u, &[0.0, -0.0, 0.5, -1.0, 1e-30, 9999.5, 10_000.0, 10_001.0])?,
        _ => u.int_in_range(plausible)? as f32,
    })
}

fn length(u: &mut Unstructured) -> Result<Length> {
    Ok(match u.int_in_range(0..=4)? {
        0 => Length::Auto,
        1 => Length::Percent(number(u, -10..=200)?),
        2 => Length::Calc(Calc {
            percent: number(u, -100..=200)?,
            px: number(u, -500..=500)?,
            min: number(u, 0..=600)?,
            max: number(u, -10..=1200)?,
        }),
        _ => Length::Px(number(u, -50..=1200)?),
    })
}

const ALIGNS: [simplehtml::style::Align; 4] = [
    simplehtml::style::Align::Stretch,
    simplehtml::style::Align::Start,
    simplehtml::style::Align::End,
    simplehtml::style::Align::Center,
];

use simplehtml::style::{Breadth, Track};

fn grid_breadth(u: &mut Unstructured) -> Result<Breadth> {
    Ok(match u.int_in_range(0..=5)? {
        0 => Breadth::Px(number(u, 0..=400)?),
        1 => Breadth::Percent(number(u, 0..=120)?),
        2 => Breadth::Fr(number(u, 0..=4)?),
        3 => Breadth::Auto,
        4 => Breadth::MinContent,
        _ => Breadth::MaxContent,
    })
}

fn grid_track(u: &mut Unstructured) -> Result<Track> {
    let max = grid_breadth(u)?;
    let min = match grid_breadth(u)? {
        Breadth::Fr(_) => Breadth::Auto,
        b => b,
    };
    Ok(Track { min, max })
}

fn rgba(u: &mut Unstructured) -> Result<Rgba> {
    Ok(Rgba(u.arbitrary()?))
}

/// Flexbox's properties, any of them, within what [`Doc::validate`] checks.
fn flex(u: &mut Unstructured) -> Result<simplehtml::style::Flex> {
    use simplehtml::style::{Align, FlexDirection, Justify};
    let align = [Align::Stretch, Align::Start, Align::End, Align::Center];
    Ok(simplehtml::style::Flex {
        direction: pick(
            u,
            &[
                FlexDirection::Row,
                FlexDirection::RowReverse,
                FlexDirection::Column,
                FlexDirection::ColumnReverse,
            ],
        )?,
        wrap: u.arbitrary()?,
        justify: pick(
            u,
            &[
                Justify::Start,
                Justify::End,
                Justify::Center,
                Justify::SpaceBetween,
                Justify::SpaceAround,
                Justify::SpaceEvenly,
            ],
        )?,
        align_items: pick(u, &align)?,
        row_gap: u.int_in_range(0..=50)? as f32,
        column_gap: u.int_in_range(0..=50)? as f32,
        grow: number(u, 0..=5)?,
        shrink: number(u, 0..=5)?,
        basis: if u.arbitrary()? { Length::Auto } else { Length::Px(number(u, 0..=500)?) },
        align_self: if u.arbitrary()? { Some(pick(u, &align)?) } else { None },
    })
}

/// A style with any of its fields changed, within what [`Doc::validate`] checks.
fn style(u: &mut Unstructured) -> Result<Style> {
    use Display::*;
    let display = pick(
        u,
        &[
            None,
            Block,
            Inline,
            InlineBlock,
            ListItem,
            Table,
            TableRowGroup,
            TableRow,
            TableCell,
            TableCaption,
            TableColumn,
            Flex,
        ],
    )?;
    let mut s = Style { display, ..Style::default() };
    for _ in 0..u.int_in_range(0..=12)? {
        match u.int_in_range(0..=48)? {
            0 => s.color = rgba(u)?,
            1 => s.background = rgba(u)?,
            2 => {
                s.family = pick(
                    u,
                    &[
                        Family::Sans,
                        Family::Serif,
                        Family::Mono,
                        Family::Arial,
                        Family::Times,
                        Family::Courier,
                        Family::Georgia,
                        Family::Calibri,
                        Family::Cambria,
                    ],
                )?
            }
            3 => s.font_size = u.int_in_range(6..=96)? as f32,
            4 => s.font_weight = u.int_in_range(100..=900)?,
            5 => s.italic = u.arbitrary()?,
            6 => {
                s.line_height = match u.int_in_range(0..=2)? {
                    0 => LineHeight::Normal,
                    1 => LineHeight::Px(number(u, 0..=200)?),
                    _ => LineHeight::Factor(number(u, 0..=4)?),
                }
            }
            7 => {
                let px = u.int_in_range(-20..=40)? as f32;
                if u.arbitrary()? { s.word_spacing = px } else { s.letter_spacing = px }
            }
            8 => {
                s.text_align = pick(
                    u,
                    &[
                        TextAlign::Start,
                        TextAlign::Left,
                        TextAlign::Right,
                        TextAlign::Center,
                        TextAlign::Justify,
                    ],
                )?
            }
            9 => {
                use VerticalAlign::*;
                s.vertical_align = pick(u, &[Baseline, Top, Middle, Bottom, Sub, Super])?
            }
            10 => s.underline = u.arbitrary()?,
            11 => {
                use TextTransform::*;
                s.text_transform = pick(u, &[None, Uppercase, Lowercase, Capitalize])?
            }
            12 => {
                use WhiteSpace::*;
                s.white_space = pick(u, &[Normal, NoWrap, Pre, PreWrap, PreLine])?
            }
            13 => s.text_indent = length(u)?,
            14 => s.margin[u.int_in_range(0..=3)?] = length(u)?,
            15 => s.padding[u.int_in_range(0..=3)?] = length(u)?,
            16 => {
                s.border[u.int_in_range(0..=3)?] = Border {
                    width: number(u, 0..=40)?,
                    style: pick(
                        u,
                        &[BorderStyle::None, BorderStyle::Solid, BorderStyle::Dashed, BorderStyle::Dotted],
                    )?,
                    color: if u.arbitrary()? { Some(rgba(u)?) } else { Option::None },
                }
            }
            17 => {
                // One corner, either way, or every corner the same.
                let r = u.int_in_range(0..=100)? as f32;
                let r = if u.arbitrary()? { Length::Percent(r) } else { Length::Px(r) };
                if u.arbitrary()? {
                    let (i, axis) = (u.int_in_range(0..=3)?, u.int_in_range(0..=1)?);
                    let mut c = s.border_radius.corner(i);
                    c[axis] = r;
                    s.border_radius = s.border_radius.with_corner(i, c);
                } else {
                    s.border_radius = simplehtml::style::Radii::each(r);
                }
            }
            18 => s.width = length(u)?,
            19 => s.height = length(u)?,
            20 => s.min_width = length(u)?,
            21 => s.max_width = length(u)?,
            22 => {
                use ListStyle::*;
                s.list_style = pick(
                    u,
                    &[None, Disc, Circle, Square, Decimal, LowerAlpha, UpperAlpha, LowerRoman, UpperRoman],
                )?
            }
            23 => s.visible = u.arbitrary()?,
            24 => s.overflow_hidden = u.arbitrary()?,
            25 => s.border_collapse = u.arbitrary()?,
            26 => s.border_spacing = u.int_in_range(0..=50)? as f32,
            27 => s.flex = Some(Box::new(flex(u)?)),
            28 => s.min_height = length(u)?,
            29 => s.max_height = length(u)?,
            30 => {
                use OverflowWrap::*;
                s.overflow_wrap = pick(u, &[Normal, BreakWord, Anywhere])?
            }
            31 => s.break_all = u.arbitrary()?,
            32 => s.float = pick(u, &[Side::None, Side::Left, Side::Right])?,
            33 => s.clear = pick(u, &[Side::None, Side::Left, Side::Right, Side::Both])?,
            34 => s.background_image = u.arbitrary()?,
            35 => {
                s.background_size = match u.int_in_range(0..=3)? {
                    0 => BackgroundSize::Auto,
                    1 => BackgroundSize::Cover,
                    2 => BackgroundSize::Contain,
                    _ => BackgroundSize::Size(length(u)?, length(u)?),
                }
            }
            36 => s.background_position = [length(u)?, length(u)?],
            37 => s.background_repeat = [u.arbitrary()?, u.arbitrary()?],
            38 => s.decoration_color = if u.arbitrary()? { Some(rgba(u)?) } else { Option::None },
            39 => {
                s.decoration_style = pick(
                    u,
                    &[
                        DecorationStyle::Solid,
                        DecorationStyle::Double,
                        DecorationStyle::Dotted,
                        DecorationStyle::Dashed,
                        DecorationStyle::Wavy,
                    ],
                )?
            }
            // Ellipsis cuts lines only with overflow hidden: often both (#804).
            40 => {
                s.text_overflow = if u.arbitrary()? { TextOverflow::Ellipsis } else { TextOverflow::Clip };
                s.overflow_hidden |= u.arbitrary::<bool>()?;
                s.contents = u.ratio(1, 4)?;
            }
            // First-party pages' box shadows (simplehtml#12).
            41 => {
                let extras = s.extras.get_or_insert_with(Default::default);
                for _ in 0..u.int_in_range(1..=3)? {
                    extras.shadows.push(simplehtml::style::Shadow {
                        x: u.int_in_range(-40..=40)? as f32,
                        y: u.int_in_range(-40..=40)? as f32,
                        blur: u.int_in_range(0..=200)? as f32,
                        spread: u.int_in_range(-40..=40)? as f32,
                        color: if u.arbitrary()? { Some(rgba(u)?) } else { Option::None },
                        inset: u.arbitrary()?,
                    });
                }
            }
            42 => {
                use simplehtml::style::{ColorStop, Gradient, GradientKind, RadialSize};
                let len = |u: &mut Unstructured| -> Result<Length> {
                    Ok(if u.arbitrary()? {
                        Length::Px(u.int_in_range(-500..=500)? as f32)
                    } else {
                        Length::Percent(u.int_in_range(-100..=200)? as f32)
                    })
                };
                let kind = match u.int_in_range(0..=2)? {
                    0 => GradientKind::Linear { angle: u.int_in_range(0..=359)? as f32 },
                    1 => GradientKind::Corner { right: u.arbitrary()?, bottom: u.arbitrary()? },
                    _ => GradientKind::Radial {
                        circle: u.arbitrary()?,
                        size: match u.int_in_range(0..=4)? {
                            0 => RadialSize::ClosestSide,
                            1 => RadialSize::FarthestSide,
                            2 => RadialSize::ClosestCorner,
                            3 => RadialSize::FarthestCorner,
                            _ => {
                                let r = Length::Px(u.int_in_range(0..=400)? as f32);
                                RadialSize::Given(r, r)
                            }
                        },
                        at: [len(u)?, len(u)?],
                    },
                };
                let mut stops = Vec::new();
                for _ in 0..u.int_in_range(2..=6)? {
                    let at = if u.arbitrary()? { Some(len(u)?) } else { Option::None };
                    stops.push(ColorStop { color: rgba(u)?, at });
                }
                s.extras.get_or_insert_with(Default::default).gradient =
                    Some(Gradient { kind, stops, repeating: u.arbitrary()? });
            }
            43 => {
                let ratio = match u.int_in_range(0..=3)? {
                    0 => 1.0 / simplehtml::style::MAX_ASPECT_RATIO,
                    1 => simplehtml::style::MAX_ASPECT_RATIO,
                    _ => u.int_in_range(1..=400)? as f32 / u.int_in_range(1..=400)? as f32,
                };
                s.extras.get_or_insert_with(Default::default).aspect_ratio =
                    Some(simplehtml::style::AspectRatio { ratio, auto: u.arbitrary()? });
            }
            44 => {
                use simplehtml::style::ObjectFit;
                let x = s.extras.get_or_insert_with(Default::default);
                x.object_fit = Some(pick(
                    u,
                    &[ObjectFit::Contain, ObjectFit::Cover, ObjectFit::None, ObjectFit::ScaleDown],
                )?);
                if u.arbitrary()? {
                    x.object_position = Some([length(u)?, length(u)?]);
                }
            }
            45 => {
                use simplehtml::style::Position;
                let x = s.extras.get_or_insert_with(Default::default);
                x.position = Some(pick(u, &[Position::Relative, Position::Absolute])?);
                if u.arbitrary()? {
                    x.inset = Some([length(u)?, length(u)?, length(u)?, length(u)?]);
                }
            }
            46 => {
                use simplehtml::style::{AutoRepeat, GridTemplate, MAX_TRACKS};
                let track = |u: &mut Unstructured| -> Result<Track> { grid_track(u) };
                let n = u.int_in_range(0..=6)?;
                let columns = (0..n).map(|_| track(u)).collect::<Result<Vec<_>>>()?;
                let rows = (0..u.int_in_range(0..=3)?).map(|_| track(u)).collect::<Result<Vec<_>>>()?;
                let repeat_columns = if u.ratio(1, 3)? {
                    // Sizes it can count, as parsing makes them.
                    let fixed = Track { min: Breadth::Px(number(u, 1..=400)?), max: grid_breadth(u)? };
                    Some(AutoRepeat {
                        fit: u.arbitrary()?,
                        at: u.int_in_range(0..=n as u16)?,
                        tracks: vec![fixed],
                    })
                } else {
                    Option::None
                };
                let x = s.extras.get_or_insert_with(Default::default);
                x.display_grid = true;
                x.grid = Some(Box::new(GridTemplate {
                    columns: columns.into_iter().take(MAX_TRACKS).collect(),
                    rows,
                    repeat_columns,
                    repeat_rows: Option::None,
                    auto_columns: track(u)?,
                    auto_rows: track(u)?,
                    justify_items: pick(u, &ALIGNS)?,
                    areas: if u.ratio(1, 3)? {
                        let name = |n: u8| simplehtml::style::GridName(n as u32 % 4);
                        (0..u.int_in_range(0..=3)?)
                            .map(|_| {
                                let lines = |u: &mut Unstructured| -> Result<[u16; 2]> {
                                    let from: u16 = u.int_in_range(1..=4)?;
                                    Ok([from, from + u.int_in_range(1..=3)?])
                                };
                                Ok(simplehtml::style::GridArea {
                                    name: name(u.arbitrary()?),
                                    start: name(u.arbitrary()?),
                                    end: name(u.arbitrary()?),
                                    rows: lines(u)?,
                                    columns: lines(u)?,
                                })
                            })
                            .collect::<Result<_>>()?
                    } else {
                        Vec::new()
                    },
                    column_names: Vec::new(),
                    row_names: Vec::new(),
                }));
            }
            47 => {
                use simplehtml::style::{GridLine, GridPlace};
                let line = |u: &mut Unstructured| -> Result<GridLine> {
                    Ok(match u.int_in_range(0..=3)? {
                        0 => GridLine::Auto,
                        1 => GridLine::Span(u.int_in_range(1..=5)?),
                        2 => GridLine::Named(simplehtml::style::GridName(u.int_in_range(0..=3)?)),
                        _ => {
                            let n: i16 = u.int_in_range(-6..=6)?;
                            GridLine::Line(if n == 0 { 1 } else { n })
                        }
                    })
                };
                let place = GridPlace {
                    column: [line(u)?, line(u)?],
                    row: [line(u)?, line(u)?],
                    justify_self: if u.arbitrary()? { Some(pick(u, &ALIGNS)?) } else { Option::None },
                };
                s.extras.get_or_insert_with(Default::default).grid_place = Some(place);
            }
            _ => s.rtl = u.arbitrary()?,
        }
    }
    Ok(s)
}

const WORDS: [&str; 15] = [
    "a",
    "word",
    "longerwordwithoutanybreaks",
    " ",
    "  ",
    "\n",
    "\t",
    "שלום",
    "日本語のテキスト",
    "x\u{00AD}y",
    "\u{200B}",
    "1,234.56",
    // Places a line breaks inside a word (UAX 14, #803): hyphens, soft
    // hyphens, a slash, CJK before closing punctuation.
    "self-con\u{00AD}tained/path-like",
    "です。」次",
    // A line mixing directions, numbers and brackets is reordered (UAX 9, #805).
    "abc مرحبا (12) שלום.",
];

fn text(u: &mut Unstructured) -> Result<String> {
    let mut t = String::new();
    for _ in 0..u.int_in_range(0..=12)? {
        t.push_str(pick(u, &WORDS)?);
        if u.arbitrary()? {
            t.push(' ');
        }
    }
    Ok(t)
}

fn kind(u: &mut Unstructured) -> Result<Kind> {
    Ok(match u.int_in_range(0..=11)? {
        0..=4 => Kind::Element,
        5..=7 => Kind::Text(text(u)?),
        8 => Kind::Break,
        9 => Kind::Image(Image {
            src: ImageSrc::None,
            alt: text(u)?,
            width: if u.arbitrary()? { Some(u.int_in_range(0..=20_000)?) } else { None },
            height: if u.arbitrary()? { Some(u.int_in_range(0..=20_000)?) } else { None },
            background: u.arbitrary()?,
        }),
        10 => Kind::Cell { colspan: u.int_in_range(1..=20)?, rowspan: u.int_in_range(1..=20)? },
        _ => match u.int_in_range(0..=4)? {
            0 => Kind::Column { span: u.int_in_range(1..=20)? },
            1 => Kind::Details { open: u.arbitrary()? },
            2 => Kind::Dialog { open: u.arbitrary()?, modal: u.arbitrary()? },
            3 => Kind::Popover { open: u.arbitrary()?, manual: u.arbitrary()? },
            _ => Kind::Placeholder(text(u)?),
        },
    })
}

/// Any tree [`Doc::validate`] accepts, or one it should: nodes of any kind
/// under any other (text with children, cells outside tables), styles with
/// any display, and lengths with any value.
pub fn doc(u: &mut Unstructured) -> Result<Doc> {
    let limits = Limits::default();
    let mut bands = vec![0];
    for _ in 0..u.int_in_range(0..=2)? {
        let next = bands.last().copied().unwrap_or(0) + u.int_in_range(1..=1200)?;
        bands.push(next);
    }
    let styles: Vec<Style> = (0..u.int_in_range(1..=8)?).map(|_| style(u)).collect::<Result<_>>()?;
    let sets: Vec<Vec<u16>> = (0..u.int_in_range(1..=8)?)
        .map(|_| (0..bands.len()).map(|_| u.int_in_range(0..=styles.len() as u16 - 1)).collect())
        .collect::<Result<_>>()?;
    let links = vec!["https://example.com/".to_string()];
    let count = u.int_in_range(1..=200usize)?;
    let mut nodes: Vec<Node> = Vec::with_capacity(count);
    let mut depth: Vec<usize> = Vec::with_capacity(count);
    for i in 0..count {
        let kind = if i == 0 { Kind::Element } else { kind(u)? };
        nodes.push(Node {
            kind,
            role: pick(
                u,
                &[Role::Generic, Role::Paragraph, Role::Table, Role::LayoutTable, Role::Cell, Role::List],
            )?,
            style: u.int_in_range(0..=sets.len() as u16 - 1)?,
            children: Vec::new(),
            link: if u.ratio(1, 8)? { Some(0) } else { None },
            // Now and then the id a command is for.
            anchor: if u.ratio(1, 8)? { Some("x".into()) } else { None },
            label: None,
            title: None,
            a11y_hidden: false,
            untrusted: false,
        });
        if i == 0 {
            depth.push(0);
            continue;
        }
        // Mostly one of the last few nodes, for trees deeper than random ones.
        let parent = if u.ratio(3, 4)? {
            i - 1 - u.int_in_range(0..=(i - 1).min(3))?
        } else {
            u.int_in_range(0..=i - 1)?
        };
        let parent = if depth[parent] >= limits.depth { 0 } else { parent };
        nodes[parent].children.push(i as NodeId);
        depth.push(depth[parent] + 1);
    }
    let hosts_at = if count > 1 && u.ratio(1, 8)? {
        let mut at: Vec<NodeId> = (0..u.int_in_range(1..=3)?)
            .map(|_| u.int_in_range(1..=count as NodeId - 1))
            .collect::<Result<_>>()?;
        at.sort_unstable();
        at.dedup();
        at
    } else {
        Vec::new()
    };
    let hosted = u.arbitrary::<bool>()?;
    let hosted_form = u.arbitrary::<bool>()?;
    let mut doc = Doc {
        version: VERSION,
        // First-party or a web page, mostly, so its styles (flexbox) are laid out.
        profile: pick(
            u,
            &[simplehtml::Profile::FirstParty, simplehtml::Profile::Web, simplehtml::Profile::Untrusted],
        )?,
        title: None,
        lang: None,
        bands,
        styles,
        sets,
        // States (:hover, :focus) come from normalize, which the css
        // target fuzzes: a tree's must keep to subtrees and paint.
        states: Vec::new(),
        // Now and then a command on a node, as a first-party page's button
        // has (layout ignores it here, in an untrusted tree).
        commands: if count > 1 && u.ratio(1, 8)? {
            let id = u.int_in_range(1..=count as NodeId - 1)?;
            // A custom command, or one that opens or closes a dialog or popover.
            let name = *u.choose(&["--copy", "show-modal", "close", "toggle-popover", "hide-popover"])?;
            let target = if u.arbitrary()? { Some("x") } else { None };
            simplehtml::Command::new(name, target).map(|c| vec![(id, c)]).unwrap_or_default()
        } else {
            Vec::new()
        },
        nodes,
        links,
        truncated: false,
        // Now and then a host element (#1042), in a first-party tree only
        // (validate refuses one elsewhere), drawn by the embedder half the
        // time: its fallback sizes its box but isn't drawn.
        hosts: Vec::new(),
        hosted: Vec::new(),
        forms: Vec::new(),
        controls: Vec::new(),
        viewport: if u.arbitrary()? {
            Some([u.int_in_range(-100..=20_000)? as f32, u.int_in_range(0..=4000)? as f32])
        } else {
            None
        },
    };
    // A web page's only hosts are its form's controls, its buttons among them.
    let web = doc.profile == simplehtml::Profile::Web;
    if doc.profile == simplehtml::Profile::FirstParty || web && hosted_form && !hosts_at.is_empty() {
        // Now and then the first is a form, and each host one of its
        // controls (#1044), as normalize makes them.
        let form = hosts_at.first().copied().filter(|_| hosted_form);
        let kinds = [
            simplehtml::ControlKind::Text,
            simplehtml::ControlKind::Checkbox,
            if web { simplehtml::ControlKind::Button } else { simplehtml::ControlKind::Select },
        ];
        doc.hosts = hosts_at
            .iter()
            .enumerate()
            .map(|(i, &node)| {
                let name = if form.is_some() { kinds[i % 3].host_name().unwrap_or("x") } else { "x" };
                simplehtml::Host { node, name: name.into() }
            })
            .collect();
        if let Some(form) = form {
            let (action, method) = match web {
                true => ("https://example.com/go", simplehtml::FormMethod::Post),
                false => ("--go", simplehtml::FormMethod::Get),
            };
            doc.forms =
                vec![simplehtml::Form { node: form, action: action.into(), method, hidden: Vec::new() }];
            doc.controls = hosts_at
                .iter()
                .enumerate()
                .map(|(i, &node)| simplehtml::Control {
                    node,
                    form,
                    kind: kinds[i % 3],
                    name: "q".into(),
                    value: String::new(),
                    checked: false,
                    placeholder: None,
                    options: Vec::new(),
                    multiple: false,
                })
                .collect();
        }
        if hosted {
            doc.set_hosted(hosts_at);
        }
    }
    Ok(doc)
}

// --- Corpus pages ------------------------------------------------------------

/// A corpus page's tree, by name: simplehtml's test corpus (`tests/corpus/`,
/// normalized) and the email perf corpus (`tests/perf/`, HTML normalized and
/// trees as maild keeps them), read once, for targets that lay real pages out.
pub fn pages() -> &'static [(String, Doc)] {
    static PAGES: std::sync::OnceLock<Vec<(String, Doc)>> = std::sync::OnceLock::new();
    PAGES.get_or_init(|| {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests");
        let mut paths = Vec::new();
        for dir in ["corpus", "perf"] {
            files(&root.join(dir), &mut paths);
        }
        paths.sort();
        let pages: Vec<(String, Doc)> = paths
            .into_iter()
            .map(|path| {
                let name = path.strip_prefix(&root).unwrap().with_extension("").display().to_string();
                let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{name}: {e}"));
                let doc = if path.extension().is_some_and(|e| e == "json") {
                    serde_json::from_str(&text).unwrap_or_else(|e| panic!("{name}: {e}"))
                } else {
                    simplehtml::normalize(&text)
                };
                (name, doc)
            })
            .collect();
        assert!(!pages.is_empty(), "no corpus pages under {}", root.display());
        pages
    })
}

fn files(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for e in entries.flatten() {
        let path = e.path();
        if path.is_dir() {
            files(&path, out);
        } else if path.extension().is_some_and(|e| e == "html" || e == "json") {
            out.push(path);
        }
    }
}

/// A window being resized, from the input: 2 to 16 widths, each a few pixels
/// from the last (an edge dragged), a jump (a window snapped or maximized,
/// often across a media query band), or a fraction of a pixel off (a scaled
/// screen). Starts at Mail's reading pane width or anywhere.
pub fn resize_widths(u: &mut Unstructured) -> Vec<f32> {
    let mut w: f32 =
        if u.arbitrary().unwrap_or(true) { 600.0 } else { u.int_in_range(1..=2400).unwrap_or(600) as f32 };
    let mut out = vec![w];
    for _ in 0..u.int_in_range(1..=15).unwrap_or(1) {
        w = match u.int_in_range(0..=7).unwrap_or(0) {
            0..=4 => (w + u.int_in_range(-24..=24).unwrap_or(0) as f32).clamp(1.0, 20_000.0),
            5 => u.int_in_range(1..=2400).unwrap_or(1) as f32,
            6 => (w + u.int_in_range(-8..=8).unwrap_or(0) as f32 * 0.25).clamp(1.0, 20_000.0),
            _ => u.int_in_range(1..=20_000).unwrap_or(1) as f32,
        };
        out.push(w);
    }
    out
}

/// Natural sizes for a page's pictures, from the input: each image node
/// decoded at some size, or not yet (`None`), as pictures arrive while a
/// message is open. Indexed by node.
pub fn page_image_sizes(u: &mut Unstructured, doc: &Doc) -> Vec<Option<(f32, f32)>> {
    let mut out = vec![None; doc.nodes.len()];
    for (i, n) in doc.nodes.iter().enumerate() {
        if matches!(n.kind, Kind::Image(_)) && u.arbitrary().unwrap_or(false) {
            out[i] = Some((
                u.int_in_range(0..=2000).unwrap_or(0) as f32,
                u.int_in_range(0..=2000).unwrap_or(0) as f32,
            ));
        }
    }
    while out.last() == Some(&None) {
        out.pop();
    }
    out
}
