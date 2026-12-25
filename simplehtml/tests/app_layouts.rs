//! What first-party pages get for app layouts (IdealOS/m7#713): box shadows,
//! gradients, `aspect-ratio`, `object-fit`, `:hover` and `:focus`,
//! positioning and grid. Each is laid out with the fixed-width stand-in for
//! fonts (every character half the font size wide), and each is checked to
//! be left out of untrusted documents.

use simplehtml::layout::{
    FixedMeasure as Fixed, GradientShape, Intrinsics, Layout, Paint, Rect, check_widths, fitting_width,
    layout, layout_keeping,
};
use simplehtml::style::{
    AspectRatio, Breadth, ColorStop, Gradient, GradientKind, GridLine, Length, ObjectFit, Position,
    RadialSize, Shadow, Track,
};
use simplehtml::{Doc, Kind, Limits, NodeId, Rgba, normalize, normalize_first_party, normalize_web};

fn first_party(html: &str, width: f32) -> (Doc, Layout) {
    let doc = normalize_first_party(html);
    doc.validate(&simplehtml::Limits::of(doc.profile)).unwrap();
    let l = layout(&doc, width, &mut Fixed, &|_| None);
    l.check(&doc).unwrap();
    (doc, l)
}

/// The node with `id`.
fn by_id(doc: &Doc, id: &str) -> NodeId {
    doc.nodes.iter().position(|n| n.anchor.as_deref() == Some(id)).unwrap_or_else(|| panic!("#{id}"))
        as NodeId
}

fn shadows(l: &Layout) -> Vec<(Rect, [f32; 2], f32, f32, Rgba, bool)> {
    l.paints
        .iter()
        .filter_map(|p| match p {
            Paint::Shadow { rect, offset, blur, spread, color, inset, .. } => {
                Some((*rect, *offset, *blur, *spread, *color, *inset))
            }
            _ => None,
        })
        .collect()
}

// ---- box-shadow (simplehtml#12) ----

#[test]
fn box_shadows_parse_in_first_party_pages() {
    let doc = normalize_first_party(
        "<div id=a style='color: red; box-shadow: 1px 2px 3px 4px blue, inset 0 1em green'>a</div>\
         <div id=b style='box-shadow: 2px 3px'>b</div>\
         <div id=c style='box-shadow: 2px blue'>c</div>\
         <div id=d style='box-shadow: 1px 1px -3px red'>d</div>\
         <div id=e style='box-shadow: 1px 1px red; box-shadow: none'>e</div>",
    );
    let of = |id| doc.style(by_id(&doc, id), 0).shadows().to_vec();
    let blue = Rgba([0, 0, 255, 255]);
    assert_eq!(
        of("a"),
        [
            Shadow { x: 1.0, y: 2.0, blur: 3.0, spread: 4.0, color: Some(blue), inset: false },
            Shadow {
                x: 0.0,
                y: 16.0,
                blur: 0.0,
                spread: 0.0,
                color: Some(Rgba([0, 128, 0, 255])),
                inset: true
            },
        ]
    );
    // No colour is the text's.
    assert_eq!(of("b")[0].color, Some(Rgba::BLACK));
    assert!(of("c").is_empty(), "one length isn't a shadow");
    assert!(of("d").is_empty(), "a negative blur isn't either");
    assert!(of("e").is_empty());
    assert!(doc.styles.iter().all(|s| s.extras.as_ref().is_none_or(|x| !x.is_empty())));
}

#[test]
fn untrusted_documents_and_content_get_no_shadows() {
    let html = "<div style='box-shadow: 0 0 4px red'>a</div>";
    let doc = normalize(html);
    assert!(doc.styles.iter().all(|s| s.extras.is_none()));
    // Nor untrusted content in a first-party page, even by `inherit`.
    let doc = normalize_first_party(
        "<div style='box-shadow: 0 0 4px red'><div data-untrusted><p style='box-shadow: inherit'>x</p>\
         <p style='box-shadow: 1px 1px red'>y</p></div></div>",
    );
    doc.validate(&simplehtml::Limits::of(doc.profile)).unwrap();
    let untrusted: Vec<_> = doc.nodes.iter().enumerate().filter(|(_, n)| n.untrusted).collect();
    assert!(!untrusted.is_empty());
    for (i, _) in untrusted {
        assert!(doc.style(i as NodeId, 0).shadows().is_empty(), "node {i}");
    }
}

#[test]
fn shadows_are_painted_under_the_box_and_inset_ones_over_its_background() {
    let (_, l) = first_party(
        "<body style='margin:0'><div style='margin: 10px; width: 100px; height: 50px; background: #fff; \
         border: 2px solid #000; border-radius: 8px; opacity: 0.5; \
         box-shadow: 1px 2px 3px red, inset 4px 4px 2px blue, 5px 5px green'></div>",
        300.0,
    );
    let kinds: Vec<&str> = l
        .paints
        .iter()
        .map(|p| match p {
            Paint::Shadow { inset: false, .. } => "shadow",
            Paint::Shadow { inset: true, .. } => "inset",
            Paint::Fill { .. } => "fill",
            Paint::Border { .. } => "border",
            _ => "other",
        })
        .collect();
    // The first shadow on top: the last drawn.
    assert_eq!(kinds, ["shadow", "shadow", "fill", "inset", "border"]);
    let s = shadows(&l);
    let border_box = Rect { x: 10.0, y: 10.0, w: 104.0, h: 54.0 };
    assert_eq!(s[0].0, border_box);
    assert_eq!(s[0].1, [5.0, 5.0], "the last shadow first");
    assert_eq!(s[1].1, [1.0, 2.0]);
    assert_eq!(s[1].4, Rgba([255, 0, 0, 128]), "the box's opacity");
    // Inset: the padding box, and the corners the border leaves inside.
    assert_eq!(s[2].0, Rect { x: 12.0, y: 12.0, w: 100.0, h: 50.0 });
    let Some(Paint::Shadow { radius, .. }) =
        l.paints.iter().find(|p| matches!(p, Paint::Shadow { inset: true, .. }))
    else {
        unreachable!()
    };
    assert_eq!(radius.get(), [[6.0; 2]; 4]);
}

#[test]
fn shadows_change_no_layout() {
    let page = |shadow: &str| {
        let (_, l) = first_party(
            &format!("<div style='padding: 4px; box-shadow: {shadow}'>Some words here</div><p>Next</p>"),
            200.0,
        );
        (
            l.height,
            l.boxes
                .into_iter()
                .collect::<std::collections::BTreeMap<_, _>>()
                .into_iter()
                .map(|(k, r)| (k, r.x, r.y, r.w, r.h))
                .collect::<Vec<_>>(),
        )
    };
    assert_eq!(page("none"), page("0 20px 40px 30px black, inset 0 0 9px red"));
}

// ---- gradients (simplehtml#13) ----

/// A gradient paint's box, shape, stops and whether it repeats.
type Drawn = (Rect, GradientShape, Vec<(f32, Rgba)>, bool);

fn gradients(l: &Layout) -> Vec<Drawn> {
    l.paints
        .iter()
        .filter_map(|p| match p {
            Paint::Gradient { clip, shape, stops, repeating, .. } => {
                Some((*clip, *shape, stops.to_vec(), *repeating))
            }
            _ => None,
        })
        .collect()
}

#[test]
fn gradients_parse_in_first_party_pages() {
    let doc = normalize_first_party(
        "<div id=a style='background: linear-gradient(red, blue)'>a</div>\
         <div id=b style='background-image: linear-gradient(to top left, red 10%, blue 20px, blue)'>b</div>\
         <div id=c style='background: repeating-radial-gradient(circle 10px at left 20%, red, blue 50%)'>c</div>\
         <div id=d style='background: radial-gradient(ellipse farthest-side, red, blue)'>d</div>\
         <div id=e style='background: linear-gradient(0.25turn, red 10% 20%, blue)'>e</div>\
         <div id=f style='background: linear-gradient(red)'>f</div>\
         <div id=g style='background: linear-gradient(1px, red, blue)'>g</div>\
         <div id=h style='background: linear-gradient(red, blue); background: green'>h</div>\
         <div id=i style='background: #fc0 linear-gradient(red, blue)'>i</div>\
         <div id=j style='background: linear-gradient(red, 20%, blue)'>j</div>",
    );
    let of = |id| doc.style(by_id(&doc, id), 0).gradient().cloned();
    let (red, blue) = (Rgba([255, 0, 0, 255]), Rgba([0, 0, 255, 255]));
    let stop = |color, at| ColorStop { color, at };
    assert_eq!(
        of("a"),
        Some(Gradient {
            kind: GradientKind::Linear { angle: 180.0 },
            stops: vec![stop(red, None), stop(blue, None)],
            repeating: false
        })
    );
    let b = of("b").unwrap();
    assert_eq!(b.kind, GradientKind::Corner { right: false, bottom: false });
    assert_eq!(b.stops[1].at, Some(Length::Px(20.0)));
    let c = of("c").unwrap();
    assert!(c.repeating);
    assert_eq!(
        c.kind,
        GradientKind::Radial {
            circle: true,
            size: RadialSize::Given(Length::Px(10.0), Length::Px(10.0)),
            at: [Length::Percent(0.0), Length::Percent(20.0)]
        }
    );
    assert!(matches!(
        of("d").unwrap().kind,
        GradientKind::Radial { circle: false, size: RadialSize::FarthestSide, .. }
    ));
    let e = of("e").unwrap();
    assert_eq!(e.kind, GradientKind::Linear { angle: 90.0 });
    assert_eq!(e.stops.len(), 3, "a stop with two places is two");
    assert_eq!(of("f"), None, "one colour isn't a gradient");
    assert_eq!(of("g"), None, "a length isn't an angle");
    assert_eq!(of("h"), None, "a later background replaces it");
    assert_eq!(
        doc.style(by_id(&doc, "i"), 0).background,
        Rgba([255, 204, 0, 255]),
        "the colour under it stays"
    );
    assert!(of("i").is_some());
    // Colour hints aren't drawn yet: a gradient with one is left out.
    assert_eq!(of("j"), None);
}

#[test]
fn untrusted_documents_and_content_get_no_gradients() {
    let doc = normalize("<div style='background: linear-gradient(red, blue)'>a</div>");
    assert!(doc.styles.iter().all(|s| s.extras.is_none()));
    let doc = normalize_first_party(
        "<div style='background: linear-gradient(red, blue)'><div data-untrusted>\
         <p style='background: inherit'>x</p><p style='background: radial-gradient(red, blue)'>y</p></div></div>",
    );
    doc.validate(&simplehtml::Limits::of(doc.profile)).unwrap();
    for (i, n) in doc.nodes.iter().enumerate() {
        if n.untrusted {
            assert!(doc.style(i as NodeId, 0).gradient().is_none(), "node {i}");
        }
    }
}

#[test]
fn a_gradient_is_painted_over_the_background_colour_and_under_the_border() {
    let (_, l) = first_party(
        "<body style='margin:0'><div style='margin: 10px; width: 100px; height: 50px; \
         border: 2px solid #000; border-radius: 8px; opacity: 0.5; \
         background: #fff linear-gradient(to right, red, blue)'></div>",
        300.0,
    );
    let kinds: Vec<&str> = l
        .paints
        .iter()
        .map(|p| match p {
            Paint::Fill { .. } => "fill",
            Paint::Gradient { .. } => "gradient",
            Paint::Border { .. } => "border",
            _ => "other",
        })
        .collect();
    assert_eq!(kinds, ["fill", "gradient", "border"]);
    let g = &gradients(&l)[0];
    assert_eq!(g.0, Rect { x: 10.0, y: 10.0, w: 104.0, h: 54.0 }, "it fills the border box");
    // Along the padding box, left to right.
    assert_eq!(g.1, GradientShape::Linear { from: [12.0, 37.0], to: [112.0, 37.0] });
    assert_eq!(g.2, [(0.0, Rgba([255, 0, 0, 128])), (1.0, Rgba([0, 0, 255, 128]))], "the box's opacity");
}

/// The `background` shorthand sets the colour too: a gradient (or a
/// picture) with no colour has none drawn under it, as CSS's initial
/// transparent, unless a later `background-color` gives one. Untrusted
/// content, which draws no gradients, keeps the colour, as a browser
/// without them would; a picture there still resets it.
#[test]
fn a_background_shorthand_without_a_colour_resets_it() {
    let page = "<style>.c{background:#fff}.g{background:linear-gradient(red,blue)}\
                .k{background-color:#fc0}.u{background:url(cid:p) no-repeat}</style>\
                <body style='margin:0'><div class='c g' style='height:10px'></div>\
                <div class='c g k' style='height:10px'></div><div id=u class='c u'>u</div>";
    let kinds = |l: &Layout| -> Vec<&str> {
        l.paints
            .iter()
            .filter_map(|p| match p {
                Paint::Fill { .. } => Some("fill"),
                Paint::Gradient { .. } => Some("gradient"),
                _ => None,
            })
            .collect()
    };
    let (doc, l) = first_party(page, 300.0);
    assert_eq!(kinds(&l), ["gradient", "fill", "gradient"]);
    assert_eq!(doc.style(by_id(&doc, "u"), 0).background, Rgba::TRANSPARENT);
    let doc = normalize(page);
    let l = layout(&doc, 300.0, &mut Fixed, &|_| None);
    assert_eq!(kinds(&l), ["fill", "fill"], "untrusted: the colours, no gradients");
    assert_eq!(doc.style(by_id(&doc, "u"), 0).background, Rgba::TRANSPARENT);
}

#[test]
fn gradient_stops_are_fixed_up_as_css_says() {
    let one = |bg: &str| {
        let (_, l) = first_party(
            &format!(
                "<body style='margin:0'><div style='width: 100px; height: 100px; background: {bg}'></div>"
            ),
            300.0,
        );
        gradients(&l).remove(0)
    };
    let (r, g, b) = (Rgba([255, 0, 0, 255]), Rgba([0, 128, 0, 255]), Rgba([0, 0, 255, 255]));
    // Unplaced stops share the room; a stop before the one before moves up
    // to it; the ends move to the first stop and the last.
    let (_, shape, stops, _) = one("linear-gradient(red 20px, green, blue 60px, red 40px)");
    assert_eq!(shape, GradientShape::Linear { from: [50.0, 20.0], to: [50.0, 60.0] });
    assert_eq!(stops, [(0.0, r), (0.5, g), (1.0, b), (1.0, r)]);
    // A 45° line reaches the corners: 100√2 long.
    let (_, shape, _, _) = one("linear-gradient(45deg, red, blue)");
    let GradientShape::Linear { from, to } = shape else { unreachable!() };
    assert!((from[0] - 0.0).abs() < 0.01 && (from[1] - 100.0).abs() < 0.01, "{from:?}");
    assert!((to[0] - 100.0).abs() < 0.01 && (to[1] - 0.0).abs() < 0.01, "{to:?}");
    // A radial one's centre stays offset 0; its ellipse is the last stop.
    let (_, shape, stops, _) = one("radial-gradient(circle 40px, red, blue 50%)");
    assert_eq!(shape, GradientShape::Radial { center: [50.0, 50.0], radii: [20.0, 20.0] });
    assert_eq!(stops, [(0.0, r), (1.0, b)]);
    // Repeating, one repeat, turned to start at the centre.
    let (_, shape, stops, repeating) = one("repeating-radial-gradient(circle, red 5px, blue 15px)");
    assert!(repeating);
    assert_eq!(shape, GradientShape::Radial { center: [50.0, 50.0], radii: [10.0, 10.0] });
    assert_eq!(stops.first().unwrap().0, 0.0);
    assert_eq!(stops.last().unwrap().0, 1.0);
    assert_eq!(stops.len(), 4);
    // All at one place: a sharp edge, or the colours' average.
    let (_, _, stops, _) = one("repeating-linear-gradient(red 10px, blue 10px)");
    assert_eq!(stops[0].1, stops[1].1);
}

#[test]
fn gradients_change_no_layout() {
    let page = |bg: &str| {
        let (_, l) =
            first_party(&format!("<div style='background: {bg}; padding: 4px'>Some text here</div>"), 200.0);
        l.boxes.values().map(|b| (b.x, b.y, b.w, b.h)).collect::<Vec<_>>()
    };
    assert_eq!(page("#eee"), page("linear-gradient(red, blue)"));
}

// ---- aspect-ratio (simplehtml#14; boxes against Chrome in tests/ahem/aspect-ratio.html) ----

#[test]
fn aspect_ratios_parse_in_first_party_pages() {
    let doc = normalize_first_party(
        "<div id=a style='aspect-ratio: 16 / 9'>a</div>\
         <div id=b style='aspect-ratio: 2'>b</div>\
         <div id=c style='aspect-ratio: auto 4/3'>c</div>\
         <div id=d style='aspect-ratio: 1/1 auto'>d</div>\
         <div id=e style='aspect-ratio: 2; aspect-ratio: auto'>e</div>\
         <div id=f style='aspect-ratio: 2; aspect-ratio: -1'>f</div>\
         <div id=g style='aspect-ratio: 0 / 1'>g</div>\
         <div id=h style='aspect-ratio: 1e9'>h</div>",
    );
    let of = |id| doc.style(by_id(&doc, id), 0).aspect_ratio();
    assert_eq!(of("a"), Some(AspectRatio { ratio: 16.0 / 9.0, auto: false }));
    assert_eq!(of("b"), Some(AspectRatio { ratio: 2.0, auto: false }));
    assert_eq!(of("c"), Some(AspectRatio { ratio: 4.0 / 3.0, auto: true }));
    assert_eq!(of("d"), Some(AspectRatio { ratio: 1.0, auto: true }));
    assert_eq!(of("e"), None);
    assert_eq!(of("f"), Some(AspectRatio { ratio: 2.0, auto: false }), "a bad value is dropped");
    assert_eq!(of("g"), None, "a zero makes it auto");
    assert_eq!(of("h").unwrap().ratio, simplehtml::style::MAX_ASPECT_RATIO);
}

#[test]
fn untrusted_documents_and_content_get_no_aspect_ratio() {
    let html = "<div style='width: 100px; aspect-ratio: 1'></div>";
    let doc = normalize(html);
    assert!(doc.styles.iter().all(|s| s.extras.is_none()));
    let l = layout(&doc, 300.0, &mut Fixed, &|_| None);
    assert_eq!(l.boxes.values().map(|b| b.h).fold(0.0, f32::max), 0.0, "an empty box, no height");
    let doc = normalize_first_party(
        "<div style='aspect-ratio: 1'><div data-untrusted><p style='aspect-ratio: inherit'>x</p></div></div>",
    );
    for (i, n) in doc.nodes.iter().enumerate() {
        if n.untrusted {
            assert!(doc.style(i as NodeId, 0).aspect_ratio().is_none(), "node {i}");
        }
    }
}

#[test]
fn a_picture_without_its_size_yet_keeps_the_room_its_ratio_gives() {
    // A screenshot strip: the room is there before the pictures are.
    let html = "<body style='margin:0'><img id=a src='https://example.com/a.png' \
                style='display:block; width: 100%; aspect-ratio: 16 / 9' alt=''>";
    let (doc, l) = first_party(html, 320.0);
    let a = l.boxes[&by_id(&doc, "a")];
    assert_eq!((a.w, a.h), (320.0, 180.0));
    // Once it's here, `auto` keeps its own shape; without `auto`, the ratio wins.
    for (ratio, want) in [("auto 16 / 9", 320.0), ("16 / 9", 180.0)] {
        let html = html.replace("16 / 9", ratio);
        let doc = normalize_first_party(&html);
        let id = by_id(&doc, "a");
        let l = layout(&doc, 320.0, &mut Fixed, &|n| (n == id).then_some((50.0, 50.0)));
        assert_eq!(l.boxes[&id].h, want, "{ratio}");
    }
}

// ---- object-fit (simplehtml#15; pixels against Chrome in simplehtml-paint/tests/chromium/object-fit.html) ----

/// Image `a`'s paints, its picture 200 x 100, in a 100 x 100 box.
fn fitted(style: &str) -> Vec<Paint> {
    let doc = normalize_first_party(&format!(
        "<body style='margin:0'><img id=a src='https://example.com/a.png' \
         style='display:block; width: 100px; height: 100px; {style}' alt=''>"
    ));
    let id = by_id(&doc, "a");
    let l = layout(&doc, 300.0, &mut Fixed, &|n| (n == id).then_some((200.0, 100.0)));
    l.check(&doc).unwrap();
    l.paints
}

#[test]
fn object_fit_places_the_picture_in_its_box() {
    let image = |paints: &[Paint]| {
        paints.iter().find_map(|p| match p {
            Paint::Image { rect, .. } => Some(*rect),
            _ => None,
        })
    };
    let clipped = |paints: &[Paint]| paints.iter().any(|p| matches!(p, Paint::Clip { .. }));
    let rect = |x, y, w, h| Some(Rect { x, y, w, h });
    for (style, want, clip) in [
        ("", rect(0.0, 0.0, 100.0, 100.0), false),
        ("object-fit: fill", rect(0.0, 0.0, 100.0, 100.0), false),
        ("object-fit: contain", rect(0.0, 25.0, 100.0, 50.0), false),
        ("object-fit: cover", rect(-50.0, 0.0, 200.0, 100.0), true),
        ("object-fit: none", rect(-50.0, 0.0, 200.0, 100.0), true),
        ("object-fit: scale-down", rect(0.0, 25.0, 100.0, 50.0), false),
        ("object-fit: cover; object-position: left top", rect(0.0, 0.0, 200.0, 100.0), true),
        ("object-fit: contain; object-position: 0 100%", rect(0.0, 50.0, 100.0, 50.0), false),
        ("object-fit: none; object-position: 10px 20%", rect(10.0, 0.0, 200.0, 100.0), true),
        ("object-fit: contain; padding: 10px", rect(10.0, 35.0, 100.0, 50.0), false),
    ] {
        let paints = fitted(style);
        assert_eq!(image(&paints), want, "{style}");
        assert_eq!(clipped(&paints), clip, "{style}");
    }
    // Clipped to the content box.
    let paints = fitted("object-fit: cover; padding: 5px; border: 2px solid red");
    assert!(paints.contains(&Paint::Clip { rect: Rect { x: 7.0, y: 7.0, w: 100.0, h: 100.0 } }));
}

#[test]
fn object_fit_waits_for_the_picture_and_is_first_party_only() {
    // No picture yet: its box, as before.
    let doc = normalize_first_party(
        "<img src='https://example.com/a.png' style='width:100px;height:50px;object-fit:cover' alt=''>",
    );
    let l = layout(&doc, 300.0, &mut Fixed, &|_| None);
    assert!(!l.paints.iter().any(|p| matches!(p, Paint::Clip { .. })));
    let doc =
        normalize("<img src='https://example.com/a.png' style='object-fit:cover; object-position: left'>");
    assert!(doc.styles.iter().all(|s| s.extras.is_none()));
    let doc = normalize_first_party(
        "<img style='object-fit: cover; object-fit: bogus; object-position: 1px 2px; object-position: nonsense'>",
    );
    let s = doc.styles.iter().find(|s| s.extras.is_some()).unwrap();
    assert_eq!(s.object_fit(), Some(ObjectFit::Cover));
    assert_eq!(s.object_position(), [Length::Px(1.0), Length::Px(2.0)]);
}

// ---- :hover and :focus (simplehtml#16) ----

/// The colour node `id`'s text is painted in.
fn text_color(l: &Layout, text: &str) -> Rgba {
    l.paints
        .iter()
        .find_map(|p| match p {
            Paint::Text { text: t, color, .. } if t.trim() == text => Some(*color),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no text {text:?}"))
}

fn fill_colors(l: &Layout) -> Vec<Rgba> {
    l.paints
        .iter()
        .filter_map(|p| match p {
            Paint::Fill { color, .. } => Some(*color),
            _ => None,
        })
        .collect()
}

const STORE: &str = "<style>\
    .card { padding: 8px; background: #fff }\
    .card:hover { background: #eef; box-shadow: 0 2px 4px #000; padding: 40px }\
    .list:hover .title { color: green }\
    .card:hover .title { color: blue }\
    .title { color: black }\
    a:focus { color: red; text-decoration: underline }\
    </style><div class=list><div class=card id=one><p class=title>One</p><p id=deep><b>Deep</b></p></div>\
    <div class=card id=two><p class=title>Two</p></div></div><a href='https://x.test/' id=go>Go</a>";

#[test]
fn hovering_an_element_restyles_it_and_what_is_in_it() {
    let (mut doc, base) = first_party(STORE, 400.0);
    let (blue, green, black) = (Rgba([0, 0, 255, 255]), Rgba([0, 128, 0, 255]), Rgba::BLACK);
    assert_eq!(text_color(&base, "One"), black);
    // The pointer over a word deep in the first card: it, and the list it's in, are hovered.
    let deep = by_id(&doc, "deep") + 2;
    assert!(matches!(doc.nodes[deep as usize].kind, simplehtml::Kind::Text(_)));
    assert_eq!(doc.hover_target(deep), Some(by_id(&doc, "one")));
    doc.set_state(Some(deep), None);
    doc.validate(&simplehtml::Limits::of(doc.profile)).unwrap();
    let l = layout(&doc, 400.0, &mut Fixed, &|_| None);
    l.check(&doc).unwrap();
    assert_eq!(text_color(&l, "One"), blue, "the hovered card's rule is more specific");
    assert_eq!(text_color(&l, "Two"), green, "the list is hovered too");
    assert!(fill_colors(&l).contains(&Rgba([0xee, 0xee, 0xff, 255])));
    assert_eq!(l.paints.iter().filter(|p| matches!(p, Paint::Shadow { .. })).count(), 1);
    // Only paint changes: padding in a :hover rule moves nothing.
    let boxes = |l: &Layout| l.boxes.values().map(|b| (b.x, b.y, b.w, b.h)).collect::<Vec<_>>();
    assert_eq!(boxes(&l), boxes(&base));
    // The pointer gone: as before.
    doc.set_state(None, None);
    let l = layout(&doc, 400.0, &mut Fixed, &|_| None);
    assert_eq!(l.paints, base.paints);
}

#[test]
fn focusing_a_link_restyles_it() {
    let (mut doc, _) = first_party(STORE, 400.0);
    let go = by_id(&doc, "go");
    assert!(doc.styles_focus(go));
    assert!(!doc.styles_focus(by_id(&doc, "one")));
    doc.set_state(None, Some(go));
    let l = layout(&doc, 400.0, &mut Fixed, &|_| None);
    assert_eq!(text_color(&l, "Go"), Rgba([255, 0, 0, 255]));
    // A solid underline is a thin fill.
    let red = Rgba([255, 0, 0, 255]);
    assert!(
        l.paints
            .iter()
            .any(|p| matches!(p, Paint::Fill { rect, color, .. } if *color == red && rect.h <= 2.0))
    );
}

#[test]
fn a_kept_layout_shows_the_new_state() {
    let (mut doc, _) = first_party(STORE, 400.0);
    let mut kept = simplehtml::layout::Intrinsics::default();
    let mut lay =
        |doc: &Doc| simplehtml::layout::layout_keeping(doc, 400.0, &mut Fixed, &|_| None, &mut kept);
    let before = lay(&doc);
    let _ = lay(&doc);
    doc.set_state(Some(by_id(&doc, "two")), None);
    let hovered = lay(&doc);
    let fresh = layout(&doc, 400.0, &mut Fixed, &|_| None);
    assert_eq!(hovered.paints, fresh.paints);
    assert_ne!(hovered.paints, before.paints);
    doc.set_state(None, None);
    assert_eq!(lay(&doc).paints, before.paints);
}

#[test]
fn untrusted_documents_and_content_have_no_states() {
    let doc = normalize(STORE);
    assert!(doc.states.is_empty());
    let doc = normalize_first_party(
        "<style>p:hover { color: red } .u p { color: blue }</style><p>mine</p>\
         <div data-untrusted class=u><p>theirs</p><style>p:hover { color: green }</style></div>",
    );
    assert_eq!(doc.states.len(), 1, "only the page's own paragraph");
    // A tree from elsewhere whose state changes layout is refused.
    let (mut doc, _) = first_party(STORE, 400.0);
    let (_, base, set) = doc.states[0].changes[0];
    let mut s = doc.styles[doc.sets[set as usize][0] as usize].clone();
    s.padding[0] = Length::Px(99.0);
    doc.styles.push(s);
    let mut bad = doc.sets[base as usize].clone();
    bad[0] = (doc.styles.len() - 1) as u16;
    doc.sets.push(bad);
    doc.states[0].changes[0].2 = (doc.sets.len() - 1) as u16;
    assert!(doc.validate(&simplehtml::Limits::of(doc.profile)).is_err());
    // And demoted, it has none.
    let (mut doc, _) = first_party(STORE, 400.0);
    doc.set_state(Some(by_id(&doc, "one")), None);
    doc.demote();
    assert!(doc.states.is_empty());
    doc.validate(&simplehtml::Limits::of(doc.profile)).unwrap();
}

// ---- position ----

#[test]
fn positions_and_offsets_parse_in_first_party_pages() {
    let doc = normalize_first_party(
        "<div id=a style='position: relative; top: 4px; left: 2em'>a</div>\
         <div id=b style='position: absolute; inset: 1px 2px'>b</div>\
         <div id=c style='position: absolute; inset: 1px 2px 3px'>c</div>\
         <div id=d style='position: fixed; right: 10%'>d</div>\
         <div id=e style='position: relative; position: static; bottom: auto'>e</div>\
         <div id=f style='position: absolute; top: 1px; top: nonsense'>f</div>\
         <div id=g style='position: relative'><p id=h style='position: inherit; left: inherit'>h</p></div>",
    );
    let of = |id| {
        let s = doc.style(by_id(&doc, id), 0);
        (s.position(), s.inset())
    };
    let (auto, px, pc) = (Length::Auto, Length::Px, Length::Percent);
    assert_eq!(of("a"), (Some(Position::Relative), [px(4.0), auto, auto, px(32.0)]));
    assert_eq!(of("b"), (Some(Position::Absolute), [px(1.0), px(2.0), px(1.0), px(2.0)]));
    assert_eq!(of("c"), (Some(Position::Absolute), [px(1.0), px(2.0), px(3.0), px(2.0)]));
    assert_eq!(of("d"), (None, [auto, pc(10.0), auto, auto]), "fixed isn't laid out");
    assert_eq!(of("e"), (None, [auto; 4]));
    assert_eq!(of("f"), (Some(Position::Absolute), [px(1.0), auto, auto, auto]), "a bad value is dropped");
    assert_eq!(of("h"), (Some(Position::Relative), [auto; 4]));
}

#[test]
fn positioned_boxes_are_drawn_by_z_index() {
    // Each box is a colour: the order the colours are drawn in.
    let drawn = |html: &str| -> String {
        let (_, l) = first_party(html, 300.0);
        let name = |c: Rgba| match c.0 {
            [255, 0, 0, _] => "r",
            [0, 128, 0, _] => "g",
            [0, 0, 255, _] => "b",
            [255, 255, 0, _] => "y",
            [128, 128, 128, _] => "flow",
            _ => "?",
        };
        let fills = l.paints.iter().filter_map(|p| match p {
            Paint::Fill { color, .. } => Some(name(*color)),
            _ => None,
        });
        fills.collect::<Vec<_>>().join(" ")
    };
    let abs = |color: &str, more: &str, inside: &str| {
        format!(
            "<div style='position:absolute;top:0;left:0;width:9px;height:9px;background:{color};{more}'>{inside}</div>"
        )
    };
    let flow = "<div style='height:5px;background:gray'></div>";
    let page = |boxes: &[String]| format!("{}{flow}", boxes.concat());
    // In page order with none, or the same.
    assert_eq!(drawn(&page(&[abs("red", "", ""), abs("green", "", "")])), "flow r g");
    assert_eq!(drawn(&page(&[abs("red", "z-index:3", ""), abs("green", "z-index:3", "")])), "flow r g");
    // The higher over the lower, wherever they are in the page; none is 0.
    assert_eq!(
        drawn(&page(&[abs("red", "z-index:2", ""), abs("green", "z-index:1", ""), abs("blue", "", "")])),
        "flow b g r"
    );
    // Under zero: under what's in the flow, too.
    assert_eq!(drawn(&page(&[abs("red", "", ""), abs("green", "z-index:-1", "")])), "g flow r");
    // One with a z-index keeps what's in it together: yellow's 99 is inside red's 1, under green's 2.
    let inner = abs("yellow", "z-index:99", "");
    assert_eq!(drawn(&page(&[abs("red", "z-index:1", &inner), abs("green", "z-index:2", "")])), "flow r y g");
    // One without doesn't: yellow's 99 is over green's 2.
    assert_eq!(drawn(&page(&[abs("red", "", &inner), abs("green", "z-index:2", "")])), "flow r g y");
    // Nonsense changes nothing, and `auto` takes one away.
    assert_eq!(
        drawn(&page(&[abs("red", "z-index:5;z-index:1.5", ""), abs("green", "z-index:5;z-index:auto", "")])),
        "flow g r"
    );
    // Not for a box that isn't positioned.
    let plain = "<div style='height:5px;background:blue;z-index:-1'></div>";
    assert_eq!(drawn(&format!("{flow}{plain}")), "flow b");
}

#[test]
fn untrusted_documents_and_content_are_not_positioned() {
    let html = "<div style='position: absolute; top: 50px; left: 50px; width: 10px; height: 10px'></div>";
    let l = layout(&normalize(html), 300.0, &mut Fixed, &|_| None);
    assert!(l.boxes.values().all(|b| b.y == 8.0), "in the flow: {:?}", l.boxes);
    let doc = normalize_first_party(
        "<div style='position: relative'><div data-untrusted>\
         <p style='position: absolute; top: 9px'>x</p><p style='position: inherit'>y</p></div></div>",
    );
    let theirs: Vec<NodeId> =
        (0..doc.nodes.len() as NodeId).filter(|&n| doc.nodes[n as usize].untrusted).collect();
    assert!(!theirs.is_empty() && theirs.iter().all(|&n| doc.style(n, 0).position().is_none()));
}

#[test]
fn an_absolute_box_is_out_of_the_flow_and_over_its_containing_block() {
    let (doc, l) = first_party(
        "<style>body { margin: 0 } div { height: 20px }</style>\
         <section id=card style='position: relative; margin: 10px; padding: 5px'>\
         <div id=one>one</div><div id=badge style='position: absolute; top: 0; right: 0; width: 8px'></div>\
         <div id=two>two</div></section><div id=after>after</div>",
        200.0,
    );
    let at = |id| l.boxes[&by_id(&doc, id)];
    assert_eq!(at("card").h, 50.0, "the badge takes no room");
    assert_eq!(at("two").y, 35.0);
    assert_eq!(at("badge"), Rect { x: 182.0, y: 10.0, w: 8.0, h: 20.0 }, "in the card's padding box");
    assert_eq!(at("after").y, 70.0);
}

#[test]
fn an_absolute_box_with_auto_offsets_stays_where_it_would_have_been() {
    let (doc, l) = first_party(
        "<style>body { margin: 0 }</style><div style='position: relative; padding: 4px'>\
         <div id=first style='height: 30px'></div>\
         <div id=floating style='position: absolute; width: 10px; height: 10px'></div></div>",
        100.0,
    );
    let r = l.boxes[&by_id(&doc, "floating")];
    assert_eq!((r.x, r.y), (4.0, 34.0));
}

#[test]
fn a_hidden_absolute_box_is_not_laid_out() {
    let (doc, l) = first_party(
        "<div style='position: relative'><div style='display: none'>\
         <div id=a style='position: absolute; width: 5px; height: 5px'></div></div>\
         <details><summary>s</summary><div id=b style='position: absolute; width: 5px; height: 5px'></div></details>\
         <div id=c style='position: absolute; display: none; width: 5px; height: 5px'></div></div>",
        200.0,
    );
    // (The hidden ones may have been dropped from the tree.)
    let laid = |id: &str| doc.nodes.iter().position(|n| n.anchor.as_deref() == Some(id));
    for id in ["a", "b", "c"] {
        assert!(laid(id).is_none_or(|n| !l.boxes.contains_key(&(n as NodeId))), "#{id}");
    }
    assert!(l.boxes.values().all(|b| b.w != 5.0));
}

#[test]
fn positioned_boxes_are_painted_over_the_flow_in_page_order() {
    let (_, l) = first_party(
        "<style>body { margin: 0 } div { height: 10px }</style>\
         <div style='position: relative; top: 5px; background: #ff0000'></div>\
         <div style='background: #00ff00'></div>\
         <div style='position: relative; overflow: hidden; height: 20px'>\
         <div style='position: absolute; top: 15px; height: 30px; width: 10px; background: #0000ff'></div></div>",
        100.0,
    );
    let (red, green, blue) = (Rgba([255, 0, 0, 255]), Rgba([0, 255, 0, 255]), Rgba([0, 0, 255, 255]));
    assert_eq!(fill_colors(&l), vec![green, red, blue], "the moved box over the one after it");
    // The blue box is still cut to its clipping containing block.
    let clipped =
        l.paints.iter().position(|p| matches!(p, Paint::Fill { color, .. } if *color == blue)).unwrap();
    assert!(matches!(l.paints[clipped - 1], Paint::Clip { rect } if rect.h == 20.0), "{:?}", l.paints);
}

// ---- dialogs and popovers (m7 #1043) ----

const DIALOGS: &str = "<style>body { margin: 0 } p { margin: 0; height: 20px }</style>\
    <p id=before>a</p>\
    <button id=open command=show-modal commandfor=d>Open</button>\
    <button id=pop command=toggle-popover commandfor=menu>Menu</button>\
    <dialog id=d style='width: 100px; padding: 0; border: 0'><p>in</p><button id=shut command=close>Close</button></dialog>\
    <div id=menu popover style='width: 60px; padding: 0; border: 0'><p>item</p></div>\
    <div id=other popover style='width: 40px'><p>x</p></div>\
    <div id=keep popover=manual style='width: 40px'><p>y</p></div>\
    <p id=after>b</p>";

fn laid(doc: &Doc, width: f32) -> Layout {
    layout(doc, width, &mut Fixed, &|_| None)
}

#[test]
fn dialogs_and_popovers_are_kept_only_in_first_party_content() {
    let doc = normalize_first_party(DIALOGS);
    assert!(matches!(doc.nodes[by_id(&doc, "d") as usize].kind, Kind::Dialog { open: false, modal: false }));
    assert!(matches!(
        doc.nodes[by_id(&doc, "menu") as usize].kind,
        Kind::Popover { open: false, manual: false }
    ));
    assert!(matches!(doc.nodes[by_id(&doc, "keep") as usize].kind, Kind::Popover { manual: true, .. }));
    let c = doc.command(by_id(&doc, "open")).unwrap();
    assert!(c.is_built_in() && c.name == "show-modal" && c.target.as_deref() == Some("d"));
    let mail = normalize(DIALOGS);
    assert!(mail.nodes.iter().all(|n| !matches!(n.kind, Kind::Dialog { .. } | Kind::Popover { .. })));
    assert!(mail.commands.is_empty());
    let inner =
        normalize_first_party("<div data-untrusted><dialog open>x</dialog><div popover>y</div></div>");
    assert!(inner.nodes.iter().all(|n| !matches!(n.kind, Kind::Dialog { .. } | Kind::Popover { .. })));
}

#[test]
fn commands_open_and_close_dialogs_and_popovers() {
    let mut doc = normalize_first_party(DIALOGS);
    let kind = |doc: &Doc, id| doc.nodes[by_id(doc, id) as usize].kind.clone();
    assert!(doc.run_command(by_id(&doc, "open")));
    assert_eq!(kind(&doc, "d"), Kind::Dialog { open: true, modal: true });
    assert!(!doc.run_command(by_id(&doc, "open")), "already open");
    // `close` with no commandfor is for the dialog it's in.
    assert!(doc.run_command(by_id(&doc, "shut")));
    assert_eq!(kind(&doc, "d"), Kind::Dialog { open: false, modal: false });
    assert!(doc.run_command(by_id(&doc, "pop")));
    assert_eq!(kind(&doc, "menu"), Kind::Popover { open: true, manual: false });
    assert!(doc.run_command(by_id(&doc, "pop")));
    assert_eq!(kind(&doc, "menu"), Kind::Popover { open: false, manual: false });
    // Showing an auto popover hides the other auto ones, not manual ones.
    for (id, open) in [("other", true), ("keep", true)] {
        let i = by_id(&doc, id) as usize;
        doc.nodes[i].kind = match doc.nodes[i].kind {
            Kind::Popover { manual, .. } => Kind::Popover { open, manual },
            ref k => k.clone(),
        };
    }
    doc.run_command(by_id(&doc, "pop"));
    assert_eq!(kind(&doc, "other"), Kind::Popover { open: false, manual: false });
    assert_eq!(kind(&doc, "keep"), Kind::Popover { open: true, manual: true });
    assert!(doc.hide_popovers());
    assert_eq!(kind(&doc, "menu"), Kind::Popover { open: false, manual: false });
    assert_eq!(kind(&doc, "keep"), Kind::Popover { open: true, manual: true });
    doc.run_command(by_id(&doc, "open"));
    assert!(doc.dismiss(), "Escape closes the modal");
    assert!(!doc.dismiss(), "and then there's nothing to close");
}

#[test]
fn closed_ones_take_no_room_and_open_ones_go_on_top() {
    let mut doc = normalize_first_party(DIALOGS);
    let before = laid(&doc, 400.0);
    assert!(before.top_layer.is_empty());
    assert!(
        !before.boxes.contains_key(&by_id(&doc, "d")) && !before.boxes.contains_key(&by_id(&doc, "menu"))
    );
    let after_y = before.boxes[&by_id(&doc, "after")].y;
    doc.viewport = Some([300.0, 200.0]);
    doc.run_command(by_id(&doc, "open"));
    let l = laid(&doc, 400.0);
    assert_eq!(l.boxes[&by_id(&doc, "after")].y, after_y, "the page stays where it was");
    assert_eq!(l.top_layer.len(), 1);
    let t = &l.top_layer[0];
    assert!(t.modal && t.node == by_id(&doc, "d"));
    // 100 wide, centred across 400; a 20px row and a button, in the middle of the view.
    assert_eq!((t.rect.x, t.rect.w), (150.0, 100.0));
    assert!((t.rect.y - (300.0 + (200.0 - t.rect.h) / 2.0)).abs() < 0.01 && t.rect.h > 40.0, "{:?}", t.rect);
    let shut = l.boxes[&by_id(&doc, "shut")];
    assert!(
        shut.y >= t.rect.y + 20.0 && shut.y + shut.h <= t.rect.y + t.rect.h + 0.01,
        "{shut:?} in {:?}",
        t.rect
    );
    // Under a modal only its own buttons can be chosen.
    let links: Vec<NodeId> = l.links.iter().map(|a| a.node).collect();
    assert_eq!(links, vec![by_id(&doc, "shut")]);
    // The backdrop, then the dialog, come last.
    let backdrop = l.paints.iter().position(|p| matches!(p, Paint::Fill { color, .. } if color.0[3] == 26));
    assert!(backdrop.is_some_and(|i| i > l.paints.len() / 2), "{:?}", l.paints);
    // A shown popover: no backdrop, as wide as asked.
    doc.dismiss();
    doc.run_command(by_id(&doc, "pop"));
    let l = laid(&doc, 400.0);
    assert_eq!(l.top_layer.len(), 1);
    assert!(!l.top_layer[0].modal);
    assert_eq!((l.top_layer[0].rect.x, l.top_layer[0].rect.w), (170.0, 60.0));
}

#[test]
fn an_open_dialog_that_isnt_modal_is_in_the_flow() {
    let (doc, l) = first_party(
        "<style>body { margin: 0 } p { margin: 0; height: 20px }</style><p>a</p>\
         <dialog open id=d style='padding: 0; border: 0'><p>in</p></dialog><p id=after>b</p>",
        400.0,
    );
    assert!(l.top_layer.is_empty());
    assert_eq!(l.boxes[&by_id(&doc, "d")].y, 20.0);
    assert_eq!(l.boxes[&by_id(&doc, "after")].y, 40.0);
}

#[test]
fn an_open_modal_is_drawn_over_positioned_boxes() {
    let mut doc = normalize_first_party(
        "<style>body { margin: 0 } p { margin: 0; height: 20px }</style>\
         <div style='position: relative; height: 40px'>\
           <div style='position: absolute; top: 0; left: 0; width: 10px; height: 10px; background: #f00'></div></div>\
         <button id=open command=show-modal commandfor=d>Open</button>\
         <dialog id=d style='width: 100px; background: #0f0'><p>in</p></dialog>",
    );
    doc.run_command(by_id(&doc, "open"));
    let l = layout(&doc, 400.0, &mut Fixed, &|_| None);
    l.check(&doc).unwrap();
    let at = |c: Rgba| l.paints.iter().position(|p| matches!(p, Paint::Fill { color, .. } if *color == c));
    let (badge, dialog) = (at(Rgba([255, 0, 0, 255])).unwrap(), at(Rgba([0, 255, 0, 255])).unwrap());
    assert!(badge < dialog, "the dialog over the positioned box: {:?}", l.paints);
}

// ---- grid ----

#[test]
fn grid_areas_and_line_names_parse() {
    use simplehtml::style::{GridLine, GridName};
    let doc = normalize_first_party(
        "<div id=a style=\"display: grid; grid-template-areas: 'head head' 'side main' '. main'\">a</div>\
         <div id=b style=\"display: grid; grid-template: 'top top' 30px 'left right' 1fr / 120px minmax(0, 1fr)\">b</div>\
         <div id=c style='display: grid; grid-template-columns: [full-start] 40px [content-start wide] 1fr [content-end] 40px [full-end]'>c</div>\
         <div id=d style=\"display: grid; grid-template-areas: 'a b' 'b a'\">d</div>\
         <div id=e style=\"display: grid; grid-template-areas: 'a b' 'a'\">e</div>\
         <div id=f style=\"display: grid; grid-template-areas: 'a a' 'b b'; grid-template-areas: none\">f</div>\
         <div id=g style='grid-area: Main'>g</div>\
         <div id=h style='grid-column: content-start / full-end; grid-row: 2'>h</div>",
    );
    let style = |id| doc.style(by_id(&doc, id), 0);
    let name = GridName::of;
    let a = style("a").grid().unwrap();
    let area = |n: &str| a.areas.iter().find(|x| x.name == name(n)).map(|x| (x.rows, x.columns));
    assert_eq!(area("head"), Some(([1, 2], [1, 3])));
    assert_eq!(area("side"), Some(([2, 3], [1, 2])));
    assert_eq!(area("main"), Some(([2, 4], [2, 3])));
    assert_eq!((a.areas.len(), a.areas_size()), (3, (2, 3)));
    // An area's edges are lines named for it, each for its own end.
    assert_eq!((a.line(name("main"), false, false), a.line(name("main"), false, true)), (Some(2), Some(3)));
    assert_eq!(
        (a.line(name("main-end"), true, false), a.line(name("nowhere"), true, false)),
        (Some(4), None)
    );
    // `grid-template`: the areas, each row's size, then the columns.
    let b = style("b").grid().unwrap();
    assert_eq!((b.areas.len(), b.rows.len(), b.columns.len()), (3, 2, 2));
    assert_eq!(b.rows[0], Track { min: Breadth::Px(30.0), max: Breadth::Px(30.0) });
    // Named lines; `NAME-start` and `NAME-end` are also `NAME`'s two ends.
    let c = style("c").grid().unwrap();
    assert_eq!(c.columns.len(), 3);
    assert_eq!(
        (c.line(name("wide"), false, false), c.line(name("full-end"), false, true)),
        (Some(2), Some(4))
    );
    assert_eq!(
        (c.line(name("content"), false, false), c.line(name("content"), false, true)),
        (Some(2), Some(3))
    );
    // Areas that aren't rectangles, or rows of different lengths, are none.
    assert!(style("d").grid().is_none_or(|g| g.areas.is_empty()));
    assert!(style("e").grid().is_none_or(|g| g.areas.is_empty()));
    assert!(style("f").grid().is_none_or(|g| g.areas.is_empty()));
    // Names are told apart whatever their case.
    let g = style("g").grid_place();
    assert_eq!(g.row, [GridLine::Named(name("main")); 2]);
    assert_eq!(g.column, [GridLine::Named(name("Main")); 2]);
    let h = style("h").grid_place();
    assert_eq!(h.column, [GridLine::Named(name("content-start")), GridLine::Named(name("full-end"))]);
    assert_eq!(h.row, [GridLine::Line(2), GridLine::Auto]);
}

#[test]
fn grid_templates_and_places_parse_in_first_party_pages() {
    let doc = normalize_first_party(
        "<div id=a style='display: grid; grid-template-columns: [start] 100px repeat(2, 1fr) minmax(min-content, 30%) [end]'>a</div>\
         <div id=b style='display: grid; grid-template-columns: repeat(auto-fit, minmax(120px, 1fr)) 40px'>b</div>\
         <div id=c style='display: grid; display: block; grid-template-columns: 1fr'>c</div>\
         <div id=d style='grid-column: 2 / span 3; grid-row: -1'>d</div>\
         <div id=e style='grid-area: 1 / 2 / 3 / 4; justify-self: end'>e</div>\
         <div id=f style='display: grid; grid-template-columns: 1fr minmax(1fr, 2fr)'>f</div>",
    );
    let style = |id| doc.style(by_id(&doc, id), 0);
    let fr = |n| Track { min: Breadth::Auto, max: Breadth::Fr(n) };
    let a = style("a").grid().unwrap();
    assert_eq!(
        a.columns,
        vec![
            Track { min: Breadth::Px(100.0), max: Breadth::Px(100.0) },
            fr(1.0),
            fr(1.0),
            Track { min: Breadth::MinContent, max: Breadth::Percent(30.0) }
        ]
    );
    let b = style("b").grid().unwrap();
    let r = b.repeat_columns.as_ref().unwrap();
    assert!(r.fit && r.at == 0 && r.tracks == vec![Track { min: Breadth::Px(120.0), max: Breadth::Fr(1.0) }]);
    assert_eq!(b.columns.len(), 1);
    assert!(style("c").grid().is_none(), "display: block after grid");
    assert_eq!(style("d").grid_place().column, [GridLine::Line(2), GridLine::Span(3)]);
    assert_eq!(style("d").grid_place().row, [GridLine::Line(-1), GridLine::Auto]);
    let e = style("e").grid_place();
    assert_eq!(
        (e.row, e.column),
        ([GridLine::Line(1), GridLine::Line(3)], [GridLine::Line(2), GridLine::Line(4)])
    );
    assert!(style("f").grid().unwrap().columns.is_empty(), "a share can't be a least size");
}

#[test]
fn untrusted_documents_and_content_get_no_grid() {
    let html = "<div style='display: grid; grid-template-columns: 50px 50px'><p>a</p><p>b</p></div>";
    let l = layout(&normalize(html), 300.0, &mut Fixed, &|_| None);
    let mut ys: Vec<f32> = l.boxes.values().map(|b| b.y).collect();
    ys.dedup();
    assert!(l.boxes.values().all(|b| b.w > 100.0), "blocks, as wide as the page: {:?}", l.boxes);
    let doc =
        normalize_first_party("<div data-untrusted><div style='display: grid; grid-column: 2'>x</div></div>");
    assert!(doc.styles.iter().all(|s| s.grid().is_none() && s.grid_place() == Default::default()));
}

#[test]
fn items_go_in_the_next_free_cells_unless_placed() {
    let (doc, l) = first_party(
        "<style>body { margin: 0 } div div { height: 10px }</style>\
         <div style='display: grid; grid-template-columns: repeat(3, 50px); gap: 5px'>\
         <div id=a></div><div id=b style='grid-column: span 2'></div><div id=c style='grid-row: 1; grid-column: 3'></div>\
         <div id=d></div><div id=e style='grid-column: 1 / -1'></div></div>",
        400.0,
    );
    let at = |id| {
        let r = l.boxes[&by_id(&doc, id)];
        (r.x, r.y, r.w)
    };
    assert_eq!(at("c"), (110.0, 0.0, 50.0), "placed first");
    assert_eq!(at("a"), (0.0, 0.0, 50.0));
    assert_eq!(at("b"), (0.0, 15.0, 105.0), "doesn't fit beside a, under c's");
    assert_eq!(at("d"), (110.0, 15.0, 50.0));
    assert_eq!(at("e"), (0.0, 30.0, 160.0), "all the lines given");
}

#[test]
fn auto_fill_makes_as_many_columns_as_fit() {
    for (width, columns) in [(100.0, 1), (250.0, 2), (420.0, 3), (440.0, 4), (1000.0, 9)] {
        let (doc, l) = first_party(
            "<style>body { margin: 0 }</style><div style='display: grid; gap: 10px; \
             grid-template-columns: repeat(auto-fill, minmax(100px, 1fr))'>\
             <div id=a>a</div><div>b</div><div>c</div><div>d</div><div>e</div><div>f</div><div>g</div><div>h</div><div>i</div></div>",
            width,
        );
        let w = l.boxes[&by_id(&doc, "a")].w;
        let expect = (width.max(100.0) - 10.0 * (columns - 1) as f32) / columns as f32;
        assert_eq!(w, expect, "at {width}px");
    }
}

#[test]
fn an_inline_grid_is_as_wide_as_its_columns() {
    let (doc, l) = first_party(
        "<span id=g style='display: inline-grid; grid-template-columns: auto 30px; column-gap: 4px'>\
         <b>word</b><i></i></span>",
        400.0,
    );
    // "word" at 8px a character, then the gap and 30px.
    assert_eq!(l.boxes[&by_id(&doc, "g")].w, 32.0 + 4.0 + 30.0);
}

// ---- host elements (m7 #1042) ----

const HOSTS: &str = "<style>body { margin: 0 } p { margin: 0; height: 20px }</style>\
    <p>Before</p>\
    <div id=install data-host=install-button style='width: 120px'>\
      <a href='https://example.com/get'>Get it</a><p>fallback</p></div>\
    <span id=inline data-host=stars>★★★</span>\
    <div id=bad data-host='not ok!'>x</div>\
    <p>After</p>";

#[test]
fn hosts_are_named_in_first_party_pages_only() {
    let doc = normalize_first_party(HOSTS);
    let names: Vec<(&str, &str)> = doc
        .hosts
        .iter()
        .map(|h| (doc.nodes[h.node as usize].anchor.as_deref().unwrap(), h.name.as_str()))
        .collect();
    assert_eq!(names, [("install", "install-button"), ("inline", "stars")], "a bad name isn't one");
    assert_eq!(doc.host(by_id(&doc, "install")), Some("install-button"));
    doc.validate(&simplehtml::Limits::of(doc.profile)).unwrap();
    assert!(normalize(HOSTS).hosts.is_empty(), "none in mail");
    let mut demoted = doc.clone();
    demoted.set_hosted([by_id(&doc, "install")]);
    demoted.demote();
    assert!(demoted.hosts.is_empty() && demoted.hosted.is_empty());
}

#[test]
fn a_drawn_hosts_fallback_sizes_its_box_but_isnt_drawn() {
    let mut doc = normalize_first_party(HOSTS);
    let install = by_id(&doc, "install");
    let shown = layout(&doc, 400.0, &mut Fixed, &|_| None);
    shown.check(&doc).unwrap();
    let rect = shown.boxes[&install];
    assert_eq!(
        shown.hosts.iter().map(|h| (h.node, h.rect)).collect::<Vec<_>>(),
        [(install, rect)],
        "inline: no box"
    );
    assert_eq!(rect.w, 120.0);
    let texts = |l: &Layout| l.paints.iter().filter(|p| matches!(p, Paint::Text { .. })).count();
    assert_eq!(shown.links.len(), 1, "its fallback's link, while it's drawn");

    doc.set_hosted([install, by_id(&doc, "bad")].into_iter().chain([999]));
    assert_eq!(doc.hosted, [install], "only hosts");
    let hosted = layout(&doc, 400.0, &mut Fixed, &|_| None);
    hosted.check(&doc).unwrap();
    assert_eq!(hosted.boxes[&install], rect, "the same box");
    assert_eq!(hosted.height, shown.height);
    assert_eq!(hosted.hosts, shown.hosts);
    assert!(hosted.links.is_empty(), "no link in what isn't drawn");
    assert_eq!(texts(&hosted), texts(&shown) - 2, "its two runs of text gone");
}

#[test]
fn positioned_boxes_and_dialogs_in_a_drawn_hosts_fallback_arent_drawn() {
    let mut doc = normalize_first_party(
        "<style>body { margin: 0 }</style><div style='position: relative; height: 50px'>\
         <div id=h data-host=x style='height: 20px'>\
           <div style='position: absolute; top: 0; left: 0; width: 5px; height: 5px; background: #f00'></div>\
           <dialog id=d>in</dialog><button id=open command=show-modal commandfor=d>Open</button></div></div>",
    );
    doc.run_command(by_id(&doc, "open"));
    let red = Rgba([255, 0, 0, 255]);
    let fills = |l: &Layout| {
        l.paints.iter().filter(|p| matches!(p, Paint::Fill { color, .. } if *color == red)).count()
    };
    let shown = layout(&doc, 300.0, &mut Fixed, &|_| None);
    assert_eq!((fills(&shown), shown.top_layer.len()), (1, 1));
    doc.set_hosted([by_id(&doc, "h")]);
    let hosted = layout(&doc, 300.0, &mut Fixed, &|_| None);
    hosted.check(&doc).unwrap();
    assert_eq!((fills(&hosted), hosted.top_layer.len()), (0, 0));
}

// ---- forms (m7 #1044) ----

const FORM: &str = "<style>body { margin: 0 }</style>\
    <form id=f action=--save>\
      <input type=hidden name=id value=42>\
      <input id=q name=q value='hello' placeholder='Search'>\
      <input id=mail type=email name=mail>\
      <input id=pw type=password name=pw>\
      <input id=news type=checkbox name=news checked>\
      <input id=spam type=checkbox name=spam value=yes>\
      <input id=a type=radio name=size value=s><input id=b type=radio name=size value=l checked>\
      <textarea id=t name=notes>\nLine one\nLine two</textarea>\
      <select id=s name=color><option>Red<option value=g selected>Green</select>\
      <button id=go>Save</button><button id=other type=button>Other</button>\
    </form>";

#[test]
fn a_first_party_form_keeps_its_controls_as_the_markup_starts_them() {
    use simplehtml::ControlKind as K;
    let doc = normalize_first_party(FORM);
    doc.validate(&simplehtml::Limits::of(doc.profile)).unwrap();
    let form = by_id(&doc, "f");
    assert_eq!(doc.form(form).map(|f| f.action.as_str()), Some("--save"));
    let kinds: Vec<K> = doc.controls.iter().map(|c| c.kind).collect();
    assert_eq!(
        kinds,
        [K::Text, K::Email, K::Checkbox, K::Checkbox, K::Radio, K::Radio, K::TextArea, K::Select, K::Submit],
        "no password field, and a type=button isn't a submit"
    );
    assert!(doc.nodes.iter().all(|n| n.anchor.as_deref() != Some("pw")), "the password field is dropped");
    assert_eq!(
        doc.form_values(form),
        [
            ("id", "42"),
            ("q", "hello"),
            ("mail", ""),
            ("news", "on"),
            ("size", "l"),
            ("notes", "Line one\nLine two"),
            ("color", "g")
        ]
    );
    assert_eq!(doc.control(by_id(&doc, "q")).unwrap().placeholder.as_deref(), Some("Search"));
    // Each control but the button is a host named for its kind; the button
    // sends the form's action.
    assert_eq!(doc.host(by_id(&doc, "news")), Some("checkbox"));
    assert_eq!(doc.host(by_id(&doc, "s")), Some("select"));
    assert_eq!(doc.command(by_id(&doc, "go")).map(|c| c.name.as_str()), Some("--save"));
    assert!(doc.command(by_id(&doc, "other")).is_none());
}

#[test]
fn untrusted_pages_and_forms_without_an_action_keep_no_controls() {
    let doc = normalize(FORM);
    assert!(doc.forms.is_empty() && doc.controls.is_empty());
    assert!(doc.nodes.iter().all(|n| n.anchor.as_deref() != Some("q")), "dropped, as before");
    let doc = normalize_first_party(
        "<form action='https://example.com/send'><input id=q name=q><button>Go</button></form>",
    );
    assert!(doc.forms.is_empty() && doc.controls.is_empty() && doc.commands.is_empty());
    let mut demoted = normalize_first_party(FORM);
    demoted.demote();
    assert!(demoted.forms.is_empty() && demoted.controls.is_empty());
}

/// A web page's forms name the address they'd be sent to, and their buttons
/// are hosts too: such a page has no commands.
#[test]
fn a_web_pages_form_keeps_its_address_its_controls_and_its_buttons() {
    use simplehtml::{ControlKind as K, FormMethod};
    let web = |html: &str| {
        let doc = simplehtml::normalize_web(
            html,
            Some("https://shop.example/find/all?page=2"),
            &Default::default(),
        );
        doc.validate(&simplehtml::Limits::of(doc.profile)).unwrap();
        doc
    };
    let doc = web("<form id=f action='/search' method=GET>\
           <input type=hidden name=lang value=en>\
           <input id=q type=search name=q placeholder='Search'>\
           <input id=pw type=password name=pw><input type=file name=up>\
           <select id=s name=sort><option value=new>Newest<option value=old>Oldest</select>\
           <input id=go type=submit name=go value='Find it'>\
           <button id=b name=how value=fast><b>Quick</b> search</button>\
           <button id=r type=reset>Clear</button>\
         </form>\
         <form id=p method=post><textarea id=t name=note></textarea><button id=send></button></form>\
         <form id=d method=dialog><input id=dq name=q></form>\
         <form id=m action='mailto:a@example.com'><input id=mq name=q></form>");
    let (f, p) = (doc.form(by_id(&doc, "f")).unwrap(), doc.form(by_id(&doc, "p")).unwrap());
    assert_eq!((f.action.as_str(), f.method), ("https://shop.example/search", FormMethod::Get));
    assert_eq!(f.hidden, [("lang".to_string(), "en".to_string())]);
    // No action: the page's own address.
    assert_eq!((p.action.as_str(), p.method), ("https://shop.example/find/all?page=2", FormMethod::Post));
    assert_eq!(doc.forms.len(), 2, "not a dialog's form, or one sent by mail");
    let kinds: Vec<K> = doc.controls.iter().map(|c| c.kind).collect();
    assert_eq!(kinds, [K::Search, K::Select, K::Button, K::Button, K::TextArea, K::Button]);
    assert!(doc.nodes.iter().all(|n| !matches!(n.anchor.as_deref(), Some("pw" | "dq" | "mq"))));
    // A button is a host the embedder draws, saying what the page's does.
    let button = |id: &str| doc.control(by_id(&doc, id)).unwrap();
    assert_eq!(doc.host(by_id(&doc, "go")), Some("submit"));
    assert_eq!(
        (button("go").placeholder.as_deref(), button("go").value.as_str()),
        (Some("Find it"), "Find it")
    );
    assert_eq!(
        (button("b").placeholder.as_deref(), button("b").value.as_str()),
        (Some("Quick search"), "fast")
    );
    assert_eq!(button("send").placeholder.as_deref(), Some("Submit"));
    assert!(doc.commands.is_empty());
    // A button is sent only when it's the one chosen.
    assert_eq!(doc.form_values(by_id(&doc, "f")), [("lang", "en"), ("q", ""), ("sort", "new")]);
    // Its boxes have room for a widget.
    let l = layout(&doc, 600.0, &mut Fixed, &|_| None);
    l.check(&doc).unwrap();
    for id in ["q", "s", "go", "b"] {
        let r = l.boxes[&by_id(&doc, id)];
        assert!(r.w >= 20.0 && r.h >= 10.0, "{id}: {r:?}");
    }
    assert_eq!(l.hosts.len(), doc.controls.len());
    // Mail keeps none, and a page shown as mail loses them.
    let mail = simplehtml::normalize_at(
        "<form action='https://a.example/'><input name=q></form>",
        None,
        &Default::default(),
    );
    assert!(mail.forms.is_empty() && mail.controls.is_empty());
    let mut demoted = doc.clone();
    demoted.demote();
    assert!(demoted.forms.is_empty() && demoted.controls.is_empty());
    demoted.validate(&simplehtml::Limits::of(demoted.profile)).unwrap();
    // A form whose address isn't the web's is refused.
    let mut bad = doc.clone();
    bad.forms[0].action = "file:///etc/passwd".into();
    assert!(bad.validate(&simplehtml::Limits::of(bad.profile)).is_err());
}

#[test]
fn controls_are_boxes_their_host_draws_in() {
    let mut doc = normalize_first_party(FORM);
    let l = layout(&doc, 600.0, &mut Fixed, &|_| None);
    l.check(&doc).unwrap();
    let size = |id: &str| {
        let r = l.boxes[&by_id(&doc, id)];
        (r.w, r.h)
    };
    assert_eq!(size("q"), (160.0, 24.0));
    assert_eq!(size("news"), (13.0, 13.0));
    assert_eq!(size("t"), (240.0, 48.0));
    assert_eq!(l.hosts.len(), 8, "every control but the button");
    let texts = |l: &Layout| l.paints.iter().filter(|p| matches!(p, Paint::Text { .. })).count();
    let all: Vec<NodeId> = doc.hosts.iter().map(|h| h.node).collect();
    doc.set_hosted(all);
    let hosted = layout(&doc, 600.0, &mut Fixed, &|_| None);
    assert!(texts(&hosted) < texts(&l), "the textarea's text is fallback");
    assert_eq!(hosted.height, l.height);
}

// ---- Web pages (Profile::Web) ----

fn web(html: &str) -> Doc {
    let doc = normalize_web(html, Some("https://example.com/a/"), &Limits::default());
    doc.validate(&Limits::default()).unwrap();
    doc
}

const LAYOUTS: &str = "<style>.r { display: flex } .g { display: grid; grid-template-columns: 1fr 1fr }\
     .p { position: relative; height: 50px } .q { position: absolute; right: 0; top: 10px }</style>\
     <div class=r><div id=a>aa</div><div id=b>bb</div></div>\
     <div class=g><div id=c>cc</div><div id=d>dd</div></div>\
     <div class=p><div id=e class=q>ee</div></div>";

/// Where each text on the page is.
fn texts(doc: &Doc) -> Vec<(String, f32, f32)> {
    let l = layout(doc, 400.0, &mut Fixed, &|_| None);
    l.check(doc).unwrap();
    l.paints
        .iter()
        .filter_map(|p| match p {
            Paint::Text { x, y, text, .. } => Some((text.to_string(), *x, *y)),
            _ => None,
        })
        .collect()
}

#[test]
fn web_pages_are_laid_out_as_first_party_ones_are() {
    let (as_web, own, mail) =
        (texts(&web(LAYOUTS)), texts(&normalize_first_party(LAYOUTS)), texts(&normalize(LAYOUTS)));
    assert_eq!(as_web, own);
    // Flex and grid items side by side, where mail has them one under another.
    assert_eq!((as_web[0].2, as_web[2].2), (as_web[1].2, as_web[3].2));
    assert!(mail[0].2 < mail[1].2 && mail[2].2 < mail[3].2);
}

#[test]
fn web_pages_get_nothing_else_of_first_party_ones() {
    let html = "<style>a:hover { color: red } #x { display: flex }</style>\
        <a href='app:mail'>app</a><a href='next'>next</a>\
        <button commandfor=d command='--erase'>go</button>\
        <dialog id=d>closed</dialog><div popover id=p>popover</div>\
        <div data-host=install>host</div>\
        <form action='--go'><input name=q><button>send</button></form>\
        <div data-untrusted><div id=x>x</div></div>";
    // Even with limits that name schemes, which only a first-party page's own
    // links can use.
    let limits = Limits { link_schemes: &["app:"], image_schemes: &["app:"], ..Limits::default() };
    let doc = normalize_web(html, Some("https://example.com/a/"), &limits);
    doc.validate(&Limits::default()).unwrap();
    assert!(doc.commands.is_empty() && doc.states.is_empty());
    // Its form is a web page's: sent to an address, as a browser reads
    // `--go`, never a command to the app. Its controls are its only hosts.
    assert_eq!(doc.forms.len(), 1);
    assert_eq!(doc.forms[0].action, "https://example.com/a/--go");
    let hosts: Vec<&str> = doc.hosts.iter().map(|h| h.name.as_str()).collect();
    assert_eq!(hosts, ["text", "submit"]);
    assert_eq!(doc.links, ["https://example.com/a/next"]);
    assert!(!doc.nodes.iter().any(|n| matches!(n.kind, Kind::Dialog { .. } | Kind::Popover { .. })));
    // `data-untrusted` is a first-party page's to use: here it means nothing.
    assert!(!doc.nodes.iter().any(|n| n.untrusted));
    assert_eq!(doc.style(by_id(&doc, "x"), 0).display, simplehtml::style::Display::Flex);
    assert!((0..doc.nodes.len() as NodeId).all(|id| !doc.first_party(id)));
}

#[test]
fn a_web_page_demoted_is_mail() {
    let mut doc = web(LAYOUTS);
    doc.demote();
    doc.validate(&Limits::default()).unwrap();
    assert_eq!(texts(&doc), texts(&normalize(LAYOUTS)));
}

#[test]
fn absolute_boxes_dont_widen_the_page() {
    // Nor the widths `fitting_width` keeps for the layout after it, which
    // had the absolute box as wide as what's absolute in it.
    let html = "<style>* { margin: 0 }</style><div style='position: relative'>\
        <div id=a style='position: absolute'>a<div style='position: absolute; width: 900px'>b</div></div></div>";
    for doc in [normalize_first_party(html), web(html)] {
        let mut kept = Intrinsics::default();
        assert_eq!(fitting_width(&doc, 300.0, &mut Fixed, &|_| None, &mut kept), 300.0);
        let l = layout_keeping(&doc, 300.0, &mut Fixed, &|_| None, &mut kept);
        assert_eq!(l.boxes[&by_id(&doc, "a")].w, 8.0);
        check_widths(&doc, &[1.0, 300.0], &|_| None).unwrap();
    }
}
