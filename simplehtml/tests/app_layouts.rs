//! What first-party pages get for app layouts (IdealOS/m7#713): box shadows,
//! gradients, `aspect-ratio`, `object-fit`, `:hover` and `:focus`,
//! positioning and grid. Each is laid out with the fixed-width stand-in for
//! fonts (every character half the font size wide), and each is checked to
//! be left out of untrusted documents.

use simplehtml::layout::{FixedMeasure as Fixed, Layout, Paint, Rect, layout};
use simplehtml::style::Shadow;
use simplehtml::{Doc, NodeId, Rgba, normalize, normalize_first_party};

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
    assert_eq!(*radius, [6.0; 2]);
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
