//! Normalizing: what's kept, what's dropped, the cascade, and the limits.

use std::time::{Duration, Instant};

use simplehtml::style::{Display, Length, TextAlign};
use simplehtml::{
    Doc, ImageSrc, Kind, Limits, NodeId, Profile, Rgba, Role, normalize, normalize_at, normalize_with,
};

/// The first node whose text is `text`, or that holds it.
fn find_text(doc: &Doc, text: &str) -> NodeId {
    doc.nodes.iter().position(|n| matches!(&n.kind, Kind::Text(t) if t.trim() == text)).expect(text) as NodeId
}

fn parent_of(doc: &Doc, id: NodeId) -> NodeId {
    doc.nodes.iter().position(|n| n.children.contains(&id)).expect("a parent") as NodeId
}

fn texts(doc: &Doc) -> String {
    doc.nodes
        .iter()
        .filter_map(|n| match &n.kind {
            Kind::Text(t) => Some(t.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("|")
}

#[test]
fn scripts_forms_and_embedded_content_are_dropped() {
    let doc = normalize(
        "<p>a<script>evil()</script><noscript>shown</noscript></p>\
         <form action='x'><input value='no'><textarea>no</textarea><button>Go</button></form>\
         <iframe src='https://x'></iframe><object><p>fallback</p></object>\
         <svg aria-label='Logo'><text>no</text></svg><svg><text>no</text></svg>\
         <p onclick='evil()' style='color: red'>b</p>",
    );
    assert_eq!(texts(&doc), "a|shown|Go|fallback|b");
    let placeholders: Vec<&str> = doc
        .nodes
        .iter()
        .filter_map(|n| match &n.kind {
            Kind::Placeholder(l) => Some(l.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(placeholders, ["Embedded content from x", "Logo"]);
}

#[test]
fn video_audio_and_embeds_become_cards_that_link_to_them() {
    let doc = normalize_at(
        "<iframe src='https://www.youtube-nocookie.com/embed/abc_12-X?rel=0' title='A talk'></iframe>\
         <iframe src='https://player.vimeo.com/video/123'></iframe>\
         <iframe src='javascript:evil()'></iframe><embed src='/flash.swf'>\
         <video controls poster='p.jpg'><source src='/v/clip.mp4' type='video/mp4'>Your browser can't</video>\
         <audio src='https://cdn.example/ep1.mp3'></audio>\
         <video><p>no source: fallback</p></video>",
        Some("https://blog.example/post/"),
        &Limits::default(),
    );
    let cards: Vec<(&str, Option<&str>)> = doc
        .nodes
        .iter()
        .filter_map(|n| match &n.kind {
            Kind::Placeholder(l) => Some((l.as_str(), n.link.map(|i| doc.links[i as usize].as_str()))),
            _ => None,
        })
        .collect();
    assert_eq!(
        cards,
        [
            ("Video: A talk (youtube.com)", Some("https://www.youtube.com/watch?v=abc_12-X")),
            ("Video from vimeo.com", Some("https://vimeo.com/123")),
            ("Embedded content", None),
            ("Embedded content from blog.example", Some("https://blog.example/flash.swf")),
            ("Video from blog.example", Some("https://blog.example/v/clip.mp4")),
            ("Audio from cdn.example", Some("https://cdn.example/ep1.mp3")),
        ]
    );
    assert!(texts(&doc).contains("no source: fallback"));
    assert!(!texts(&doc).contains("browser can't"));
}

#[test]
fn only_safe_link_schemes_are_kept() {
    let doc = normalize(
        "<a href='https://a.example'>1</a><a href='  java\tscript:alert(1)'>2</a>\
         <a href='mailto:x@example.com'>3</a><a href='data:text/html,x'>4</a><a href='#top'>5</a>\
         <a href='help/page.html'>6</a><a href='vbscript:x'>7</a><a href='https://a.example'>8</a>",
    );
    assert_eq!(doc.links, ["https://a.example", "mailto:x@example.com", "#top", "help/page.html"]);
    let link_of = |t: &str| doc.nodes[parent_of(&doc, find_text(&doc, t)) as usize].link;
    assert_eq!(link_of("1"), Some(0));
    assert_eq!(link_of("8"), Some(0), "links are shared");
    assert_eq!(link_of("2"), None);
    assert_eq!(doc.nodes[parent_of(&doc, find_text(&doc, "2")) as usize].role, Role::Generic);
    // A dropped link isn't coloured as one.
    assert_eq!(doc.style(parent_of(&doc, find_text(&doc, "4")), 0).color, Rgba::BLACK);
    assert_eq!(doc.style(parent_of(&doc, find_text(&doc, "1")), 0).color, Rgba([0, 0, 0xee, 255]));
}

#[test]
fn images_by_source() {
    let doc = normalize(
        "<img src='cid:logo@x' alt='Logo'><img src='https://x/a.png' width='600' height='200'>\
         <img src='data:image/png;base64,iVBORw0KGgo='><img src='data:image/svg+xml;base64,PHN2Zz4='>\
         <img src='https://track/p.gif' width='1' height='1'><img src='https://track/q.gif' style='width:1px;height:1px'>\
         <img src='file:///etc/passwd' alt=''>",
    );
    let images: Vec<_> = doc
        .nodes
        .iter()
        .filter_map(|n| match &n.kind {
            Kind::Image(i) => Some((i.src.clone(), n.a11y_hidden)),
            _ => None,
        })
        .collect();
    assert_eq!(
        images,
        [
            (ImageSrc::Cid("logo@x".into()), false),
            (ImageSrc::Remote("https://x/a.png".into()), false),
            (ImageSrc::Data { mime: "image/png".into(), base64: "iVBORw0KGgo=".into() }, false),
            (ImageSrc::None, false),
            (ImageSrc::None, true),
        ],
        "tracking pixels are left out; empty alt is decorative"
    );
}

fn image_srcs(doc: &Doc) -> Vec<ImageSrc> {
    doc.nodes
        .iter()
        .filter_map(|n| match &n.kind {
            Kind::Image(i) => Some(i.src.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn srcset_and_picture_choose_one_source() {
    let remote = |u: &str| ImageSrc::Remote(u.into());
    let html = "<img src='https://x/small.jpg' srcset='https://x/s.jpg 400w, https://x/l.jpg 1600w, https://x/xl.jpg 3200w'>\
         <img src='https://x/a.jpg' srcset='https://x/a2.jpg 2x'>\
         <img src='https://x/fallback.jpg' srcset='https://x/a.webp 1600w'>\
         <img srcset='img/rel.jpg 1x'>\
         <img src='https://x/tiny.jpg' srcset='https://x/t2.jpg 2x' width='1' height='1'>\
         <picture>\
           <source type='image/webp' srcset='https://x/p.webp'>\
           <source media='(max-width: 600px)' srcset='https://x/phone.jpg'>\
           <source media='(prefers-color-scheme: dark)' srcset='https://x/dark.jpg'>\
           <source media='(min-width: 600px)' srcset='https://x/p-800.jpg 800w, https://x/p-1600.jpg 1600w'>\
           <img src='https://x/p.jpg'>\
         </picture>\
         <picture><source type='image/avif' srcset='https://x/p.avif'><img src='https://x/only.jpg'></picture>\
         <picture><img src='https://x/first.jpg'><source srcset='https://x/after.jpg'></picture>";
    let doc = normalize_at(html, Some("https://blog.example.com/post/"), &Limits::default());
    assert_eq!(
        image_srcs(&doc),
        [
            remote("https://x/l.jpg"),
            remote("https://x/a2.jpg"),
            remote("https://x/fallback.jpg"),
            remote("https://blog.example.com/post/img/rel.jpg"),
            remote("https://x/p-1600.jpg"),
            remote("https://x/only.jpg"),
            remote("https://x/first.jpg"),
        ],
        "a 1x1 tracking pixel is still left out, whatever its srcset"
    );
    // An embedder showing pictures at 1x picks smaller ones.
    let one_x = Limits { picture_scale: 1.0, ..Limits::default() };
    let doc = normalize_with(html, &one_x);
    assert_eq!(image_srcs(&doc)[..2], [remote("https://x/l.jpg"), remote("https://x/a.jpg")]);
    // srcset can't smuggle in a scheme src couldn't.
    let doc = normalize(
        "<img srcset='javascript:alert(1) 1x'><img srcset='file:///etc/passwd 2x'>\
         <img src='https://x/ok.jpg' srcset='file:///etc/passwd 2x'>",
    );
    assert_eq!(image_srcs(&doc), [ImageSrc::None, ImageSrc::None, remote("https://x/ok.jpg")]);
}

#[test]
fn the_cascade_orders_origins_specificity_and_importance() {
    let doc = normalize(
        "<style>p { color: blue } .x { color: green } #y { color: purple } \
         p.imp { color: orange !important } td { background: #111 }</style>\
         <p>blue</p><p class='x'>green</p><p class='x' id='y'>purple</p>\
         <p class='x' style='color: red'>red</p><p class='imp' style='color: red'>orange</p>\
         <p class='imp' style='color: red !important'>red2</p>\
         <table><tr><td bgcolor='#222'>sheet beats attribute</td></tr></table>",
    );
    let color = |t: &str| doc.style(parent_of(&doc, find_text(&doc, t)), 0).color;
    assert_eq!(color("blue"), Rgba([0, 0, 255, 255]));
    assert_eq!(color("green"), Rgba([0, 128, 0, 255]));
    assert_eq!(color("purple"), Rgba([128, 0, 128, 255]));
    assert_eq!(color("red"), Rgba([255, 0, 0, 255]));
    assert_eq!(color("orange"), Rgba([255, 165, 0, 255]));
    assert_eq!(color("red2"), Rgba([255, 0, 0, 255]));
    let cell = parent_of(&doc, find_text(&doc, "sheet beats attribute"));
    assert_eq!(doc.style(cell, 0).background, Rgba([0x11, 0x11, 0x11, 255]));
}

#[test]
fn a_unitless_font_size_is_px_in_quirks_mode_only() {
    let page = "<style>.big { font-size: 24 }</style>\
                <p class='big'>a</p><p style='font-size: 9.5 !important'>b</p><p style='font-size: 12em3'>c</p>";
    let size = |doc: &simplehtml::Doc, t: &str| doc.style(parent_of(doc, find_text(doc, t)), 0).font_size;
    // No doctype: quirks mode, where browsers read a bare number as px.
    let quirks = normalize(page);
    assert_eq!((size(&quirks, "a"), size(&quirks, "b"), size(&quirks, "c")), (24.0, 9.5, 16.0));
    // A standards doctype: the declaration is invalid and ignored.
    let standards = normalize(&format!("<!DOCTYPE html>{page}"));
    assert_eq!((size(&standards, "a"), size(&standards, "b")), (16.0, 16.0));
}

#[test]
fn inherit_initial_and_unset_for_colour_and_fonts() {
    // Mail resets links with `color: inherit` so they take the text's colour.
    let doc = normalize(
        "<style>a { color: inherit; font-weight: inherit } .u { color: unset } .i { color: initial }</style>\
         <p style='color: #008000; font: italic 700 20px/30px monospace'>\
         <a href='https://x'>link</a> <a class='u' href='https://x'>unset</a> <a class='i' href='https://x'>initial</a>\
         <span style='font-size: 10px; font-family: serif; font-size: inherit'>size</span>\
         <span style='font: 12px serif; font: inherit'>font</span>\
         <span style='font-style: normal; font-style: inherit'>style</span>\
         <span style='background-color: red; background-color: inherit'>bg</span></p>\
         <div style='background-color: #0000ff'><span style='background-color: inherit'>blue</span>\
         <span style='background-color: red; background-color: unset'>none</span></div>",
    );
    let style = |t: &str| doc.style(parent_of(&doc, find_text(&doc, t)), 0).clone();
    let green = Rgba([0, 128, 0, 255]);
    let p = doc.style(parent_of(&doc, parent_of(&doc, find_text(&doc, "link"))), 0).clone();
    assert_eq!((p.color, p.font_size, p.font_weight, p.italic), (green, 20.0, 700, true));
    assert_eq!(style("link").color, green, "not the browser's link blue");
    assert_eq!(style("link").font_weight, 700);
    assert_eq!(style("unset").color, green, "unset inherits colour");
    assert_eq!(style("initial").color, Rgba([0, 0, 0, 255]));
    assert_eq!(style("size").font_size, 20.0);
    let font = style("font");
    assert_eq!((font.font_size, font.family, font.line_height), (20.0, p.family, p.line_height));
    assert!(style("style").italic);
    assert_eq!(style("bg").background, p.background, "background-color: inherit takes the parent's");
    assert_eq!(style("blue").background, Rgba([0, 0, 255, 255]));
    assert_eq!(style("none").background, Rgba::TRANSPARENT, "unset: background isn't inherited");
}

#[test]
fn css_wide_keywords_work_for_every_property() {
    // Not only the inherited ones: `inherit` takes the parent's value of any
    // property, and `initial` (or `unset`, for one that isn't inherited)
    // its initial value, beating what lower rules set.
    let doc = normalize(
        "<style>.k { width: 50px; margin: 7px; text-align: right }</style>\
         <div style='width: 300px; margin: 3px 4px; padding: 5px; border: 2px solid #ff0000; \
         text-align: center; line-height: 30px; max-height: 99px; display: block'>\
         <div class='k' style='width: inherit; margin: inherit; padding-left: inherit; \
         border-top: inherit; max-height: inherit'>a</div>\
         <div class='k' style='text-align: initial; width: unset; margin-left: revert'>b</div>\
         <span style='display: inline-block; display: initial; line-height: INHERIT'>c</span></div>",
    );
    let style = |t: &str| doc.style(parent_of(&doc, find_text(&doc, t)), 0).clone();
    let a = style("a");
    assert_eq!(a.width, Length::Px(300.0));
    assert_eq!(a.margin, [Length::Px(3.0), Length::Px(4.0), Length::Px(3.0), Length::Px(4.0)]);
    assert_eq!(a.padding[3], Length::Px(5.0));
    assert_eq!(a.padding[1], Length::Px(0.0), "only the side named");
    assert_eq!((a.border[0].used_width(), a.border[1].used_width()), (2.0, 0.0));
    assert_eq!(a.max_height, Length::Px(99.0));
    assert_eq!(a.text_align, TextAlign::Right, "the rule's: nothing reset it");
    let b = style("b");
    assert_eq!(b.text_align, TextAlign::Start, "initial, not the parent's centre or the rule's right");
    assert_eq!(b.width, Length::Auto, "unset: width isn't inherited");
    assert_eq!(b.margin[3], Length::Px(0.0));
    assert_eq!(b.margin[1], Length::Px(7.0), "the rule's, for the sides not reset");
    let c = style("c");
    assert_eq!(c.display, Display::Inline, "display: initial");
    assert_eq!(c.line_height, style("a").line_height);
}

#[test]
fn box_sizing_inherit_and_initial() {
    // `box-sizing` isn't inherited, but `inherit` takes the parent's.
    let doc = normalize(
        "<style>* { box-sizing: border-box }</style><div>\
         <p style='box-sizing: inherit'>a</p><p style='box-sizing: initial'>b</p></div>",
    );
    let style = |t: &str| doc.style(parent_of(&doc, find_text(&doc, t)), 0).clone();
    assert!(style("a").border_box);
    assert!(!style("b").border_box);
}

#[test]
fn table_layout_inherit_and_initial() {
    // `table-layout` isn't inherited, but `inherit` takes the parent's.
    let doc = normalize(
        "<style>table { table-layout: fixed }</style><table width='100'><tr><td>\
         <table style='table-layout: initial' width='50'><tr><td>a</td></tr></table>\
         <div style='table-layout: fixed'><table style='table-layout: auto; table-layout: inherit' width='50'>\
         <tr><td>b</td></tr></table></div></td></tr></table>",
    );
    let table = |t: &str| {
        let mut n = find_text(&doc, t);
        while doc.style(n, 0).display != Display::Table {
            n = parent_of(&doc, n);
        }
        doc.style(n, 0).clone()
    };
    assert!(!table("a").table_fixed, "initial: auto");
    assert!(table("b").table_fixed, "inherit: the div's fixed");
}

#[test]
fn a_zero_font_size_is_kept_and_em_follows_it() {
    let doc = normalize(
        "<div style='font-size: 0'>a<span style='font-size: 2em'>b</span><span style='font-size: 14px'>c</span></div>",
    );
    let size = |t: &str| doc.style(parent_of(&doc, find_text(&doc, t)), 0).font_size;
    assert_eq!((size("a"), size("b"), size("c")), (0.0, 0.0, 14.0));
}

#[test]
fn em_lengths_follow_the_font_size_whatever_the_order() {
    let doc = normalize(
        "<p style='margin: 1em; font-size: 20px'>x</p><div style='font-size: 10px'><p style='font-size: 2em'>y</p></div>",
    );
    let p = parent_of(&doc, find_text(&doc, "x"));
    assert_eq!(doc.style(p, 0).margin[0], Length::Px(20.0));
    assert_eq!(doc.style(parent_of(&doc, find_text(&doc, "y")), 0).font_size, 20.0);
}

#[test]
fn media_rules_give_each_band_its_styles() {
    let doc = normalize(
        "<style>.c { width: 300px } @media screen and (max-width: 480px) { .c { width: 100% !important; display: block } }</style>\
         <table><tr><td class='c'>cell</td></tr></table>",
    );
    assert_eq!(doc.bands, [0, 481]);
    assert_eq!(doc.band(320.0), 0);
    assert_eq!(doc.band(800.0), 1);
    let cell = parent_of(&doc, find_text(&doc, "cell"));
    assert_eq!(doc.style(cell, 0).width, Length::Percent(100.0));
    assert_eq!(doc.style(cell, 0).display, Display::Block);
    assert_eq!(doc.style(cell, 1).width, Length::Px(300.0));
    assert_eq!(doc.style(cell, 1).display, Display::TableCell);
}

#[test]
fn whitespace_collapses_and_leaves_table_parts() {
    let doc =
        normalize("<p>  a \n\t b  </p><table>\n <tr>\n  <td> c </td>\n </tr>\n</table><pre>  d\n e</pre>");
    assert_eq!(texts(&doc), " a b | c |  d\n e");
}

#[test]
fn legacy_attributes_become_styles() {
    let doc = normalize(
        "<body bgcolor='ffeedd' text='#333333' link='#cc0000'>\
         <table width='600' align='center' cellpadding='8' cellspacing='0' border='1'>\
         <tr valign='top'><td width='50%' align='right'><font size='5' color='blue' face='Courier New'>big</font></td>\
         <td><a href='https://x'>link</a></td></tr></table></body>",
    );
    let root = doc.style(0, 0);
    assert_eq!(root.background, Rgba([0xff, 0xee, 0xdd, 255]));
    assert_eq!(root.color, Rgba([0x33, 0x33, 0x33, 255]));
    let font = parent_of(&doc, find_text(&doc, "big"));
    let s = doc.style(font, 0);
    assert_eq!((s.font_size, s.color), (24.0, Rgba([0, 0, 255, 255])));
    assert_eq!(s.family, simplehtml::style::Family::Courier);
    let cell = parent_of(&doc, font);
    let c = doc.style(cell, 0);
    assert_eq!(c.width, Length::Percent(50.0));
    assert_eq!(c.padding, [Length::Px(8.0); 4]);
    assert_eq!(c.vertical_align, simplehtml::style::VerticalAlign::Top);
    assert_eq!(c.text_align, simplehtml::style::TextAlign::Right);
    assert_eq!(c.border[0].used_width(), 1.0);
    let table = doc.nodes.iter().position(|n| n.role == Role::LayoutTable).unwrap() as NodeId;
    let t = doc.style(table, 0);
    assert_eq!(
        (t.width, t.margin[1], t.margin[3], t.border_spacing),
        (Length::Px(600.0), Length::Auto, Length::Auto, 0.0)
    );
    assert_eq!(doc.style(parent_of(&doc, find_text(&doc, "link")), 0).color, Rgba([0xcc, 0, 0, 255]));
}

#[test]
fn accessibility_from_elements_and_aria() {
    let doc = normalize(
        "<table><tr><th scope='row'>Total</th><td>$5</td></tr></table>\
         <table><tr><td>layout</td></tr></table>\
         <div role='heading' aria-level='4'>h</div><div role='bogus button'>b</div>\
         <span id='n'>Name</span><span id='m'>more</span><a href='#' aria-labelledby='n m'>?</a>\
         <img src='cid:x' alt='' role='presentation'><p aria-hidden='true'>hid</p>",
    );
    let role_of = |t: &str| doc.nodes[parent_of(&doc, find_text(&doc, t)) as usize].role;
    assert_eq!(role_of("Total"), Role::RowHeader);
    assert_eq!(role_of("$5"), Role::Cell);
    assert_eq!(role_of("layout"), Role::Presentation);
    assert_eq!(role_of("h"), Role::Heading(4));
    assert_eq!(role_of("b"), Role::Button);
    assert_eq!(doc.nodes[parent_of(&doc, find_text(&doc, "?")) as usize].label.as_deref(), Some("Name more"));
    assert!(doc.nodes[parent_of(&doc, find_text(&doc, "hid")) as usize].a11y_hidden);
    assert!(doc.nodes.iter().any(|n| n.role == Role::Table));
    assert!(doc.nodes.iter().any(|n| n.role == Role::LayoutTable));
}

#[test]
fn display_none_content_is_left_out() {
    let doc = normalize("<div style='display:none'>preheader</div><p hidden>h</p><p>shown</p>");
    assert_eq!(texts(&doc), "shown");
}

#[test]
fn the_tree_survives_a_round_trip_and_validates() {
    let doc = normalize(include_str!("corpus/mail/newsletter.html"));
    let json = serde_json::to_string(&doc).unwrap();
    let back: Doc = serde_json::from_str(&json).unwrap();
    assert_eq!(back, doc);
    back.validate(&Limits::default()).unwrap();
    // Shared styles keep it small: a thousand rows alike cost a few styles.
    let rows = "<tr><td style='padding: 4px; color: #333'>a <b>b</b></td></tr>".repeat(1000);
    let doc = normalize(&format!("<table>{rows}</table>"));
    assert!(doc.styles.len() < 10 && doc.sets.len() < 10, "{} styles", doc.styles.len());
}

#[test]
fn validate_refuses_trees_layout_couldnt_trust() {
    let good = normalize("<p>a <b>b</b></p>");
    let limits = Limits::default();
    let bad = |f: &dyn Fn(&mut Doc)| {
        let mut d = good.clone();
        f(&mut d);
        d.validate(&limits).is_err()
    };
    assert!(good.validate(&limits).is_ok());
    assert!(bad(&|d| d.nodes[1].children.push(0)), "a loop");
    assert!(bad(&|d| d.nodes[0].children.push(1)), "a node twice");
    assert!(bad(&|d| d.nodes[0].children.push(99)), "out of range");
    assert!(bad(&|d| d.nodes.push(d.nodes[1].clone())), "an orphan");
    assert!(bad(&|d| d.nodes[1].style = 999), "a missing style set");
    assert!(bad(&|d| d.sets[0].push(0)), "a set for too many bands");
    assert!(bad(&|d| d.styles[0].font_size = f32::NAN), "NaN");
    assert!(bad(&|d| d.nodes[1].link = Some(5)), "a missing link");
    assert!(bad(&|d| d.version += 1), "another version");
    assert!(bad(&|d| d.bands = vec![0, 0]), "repeated bands");
}

#[test]
fn a_drawing_in_a_page_is_kept_for_the_embedder_to_draw() {
    use simplehtml::{Kind, normalize_web};
    let html = "<style>.i { color: #ff0000; fill: currentColor; width: 20px } .big svg { fill: #00f }</style>\
        <p><svg class=i id=a viewBox='0 0 24 24' width=1em height=1em onclick='x()' fill=black>\
        <title>Star &amp; moon</title><path d='M0 0h24v24z' FILL=red /><script>alert(1)</script>\
        <foreignObject><p>html</p></foreignObject><use xlink:href='#s'/><text>a < b</text></svg>\
        <svg id=b width=40 viewBox='0 0 100 50' aria-label=Chart><rect width=100 height=50></svg>\
        <svg id=c><circle r=5></svg></p>";
    let web = Limits { inline_svg: 64 * 1024, ..Limits::of(Profile::Web) };
    let doc = normalize_web(html, Some("https://a.example/"), &web);
    doc.validate(&web).unwrap();
    let pictures: Vec<_> = doc
        .nodes
        .iter()
        .filter_map(|n| match &n.kind {
            Kind::Image(i) => Some((i.src.clone(), i.alt.as_str(), i.width, i.height)),
            _ => None,
        })
        .collect();
    let markup = |i: usize| match &pictures[i].0 {
        ImageSrc::Svg(m) => m.as_str(),
        other => panic!("not a drawing: {other:?}"),
    };
    assert_eq!(pictures.len(), 3);
    // Its size from its own attributes (1em of the paragraph's 16px), its label from its title.
    assert_eq!((pictures[0].1, pictures[0].2, pictures[0].3), ("Star & moon", Some(16), Some(16)));
    assert_eq!(
        markup(0),
        "<svg xmlns=\"http://www.w3.org/2000/svg\" xmlns:xlink=\"http://www.w3.org/1999/xlink\" \
         color=\"rgba(255,0,0,1)\" fill=\"currentColor\" width=\"16\" height=\"16\" class=\"i\" id=\"a\" \
         viewBox=\"0 0 24 24\"><title>Star &amp; moon</title><path d=\"M0 0h24v24z\" fill=\"red\"></path>\
         <use xlink:href=\"#s\"></use><text>a &lt; b</text></svg>"
    );
    // A missing side from the viewBox; its own fill where the page gives none.
    assert_eq!((pictures[1].1, pictures[1].2, pictures[1].3), ("Chart", Some(40), Some(20)));
    assert!(markup(1).contains("<rect width=\"100\" height=\"50\"></rect>") && !markup(1).contains("fill"));
    // No size of its own: the embedder's to find.
    assert_eq!((pictures[2].2, pictures[2].3), (None, None));
    // Whatever was written, it's XML.
    for i in 0..3 {
        assert!(
            !markup(i).contains("script") && !markup(i).contains("onclick") && !markup(i).contains("html")
        );
    }

    // Past the room for them: a picture with no source, and its label.
    let tight = Limits { inline_svg: markup(0).len() + 10, ..web };
    let doc = normalize_web(html, None, &tight);
    let kept =
        doc.nodes.iter().filter(|n| matches!(&n.kind, Kind::Image(i) if matches!(i.src, ImageSrc::Svg(_))));
    assert_eq!(kept.count(), 1);
    // Not asked for, or in mail: its label alone, as before.
    for doc in [normalize_web(html, None, &Limits::of(Profile::Web)), normalize_with(html, &web)] {
        assert!(!doc.nodes.iter().any(|n| matches!(n.kind, Kind::Image(_))));
        assert!(doc.nodes.iter().any(|n| matches!(&n.kind, Kind::Placeholder(l) if l == "Chart")));
    }
}

#[test]
fn hostile_documents_stay_within_the_limits() {
    let limits = Limits::default();
    let check = |html: &str| {
        let start = Instant::now();
        let doc = normalize_with(html, &limits);
        let took = start.elapsed();
        doc.validate(&limits).unwrap();
        assert!(took < Duration::from_secs(5), "{took:?}");
        doc
    };
    // Deep nesting: content kept, nesting cut.
    let deep = format!("{}deep{}", "<div>".repeat(5000), "</div>".repeat(5000));
    let doc = check(&deep);
    assert!(doc.truncated);
    assert!(texts(&doc).contains("deep"));
    // A huge table.
    let cells = format!("<table>{}</table>", "<tr><td>x</td><td>y</td></tr>".repeat(20_000));
    assert!(check(&cells).truncated);
    // Spans and sizes past reason.
    let doc = check("<table><tr><td colspan='99999' rowspan='-3' width='99999999'>x</td></tr></table>");
    let cell = doc.nodes.iter().find(|n| matches!(n.kind, Kind::Cell { .. })).unwrap();
    assert_eq!(cell.kind, Kind::Cell { colspan: 100, rowspan: 1 });
    // Lots of rules against lots of elements.
    let rules: String = (0..5000).map(|i| format!(".c{i} p span {{ color: red }}\n")).collect();
    let body = "<p><span>x</span></p>".repeat(5000);
    check(&format!("<style>{rules}</style>{body}"));
    // Many media breakpoints: at most the band limit.
    let media: String =
        (0..100).map(|i| format!("@media (max-width: {}px) {{ p {{ color: red }} }}", 300 + i)).collect();
    let doc = check(&format!("<style>{media}</style><p>x</p>"));
    assert!(doc.bands.len() <= limits.bands);
    // Garbage.
    check("<<<>>><!--<p><table><td><svg><math><<script>");
    check(&"\u{0}\u{feff}<p>\u{1}x".repeat(1000));
}

#[test]
fn a_page_with_a_base_has_its_relative_links_and_pictures_resolved() {
    let html = r##"<p><a href="post/2.html">next</a> <a href="#notes">notes</a> <a href="/about">about</a>
        <a href="mailto:a@b.example">mail</a> <a href="javascript:x()">bad</a>
        <img src="../img/cat.png" alt="cat"> <img src="//cdn.example.net/x.jpg" alt="x"></p>"##;
    let doc =
        simplehtml::normalize_at(html, Some("https://blog.example.com/2026/feed.xml"), &Limits::default());
    assert_eq!(
        doc.links,
        [
            "https://blog.example.com/2026/post/2.html",
            "#notes",
            "https://blog.example.com/about",
            "mailto:a@b.example"
        ]
    );
    let srcs: Vec<ImageSrc> = doc
        .nodes
        .iter()
        .filter_map(|n| match &n.kind {
            Kind::Image(i) => Some(i.src.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(
        srcs,
        [
            ImageSrc::Remote("https://blog.example.com/img/cat.png".into()),
            ImageSrc::Remote("https://cdn.example.net/x.jpg".into())
        ]
    );
    // Without a base (email, help pages) relative ones stay relative.
    let doc = simplehtml::normalize(html);
    assert_eq!(doc.links[0], "post/2.html");
    // A base that isn't a web URL is ignored.
    let doc = simplehtml::normalize_at(html, Some("file:///etc/"), &Limits::default());
    assert_eq!(doc.links[0], "post/2.html");
}

#[test]
fn the_census_counts_what_normalizing_leaves_out() {
    use simplehtml::{Dropped, normalize_census};
    let html = "<style>.a { position: absolute; display: flex } .b { color: red }</style>\
        <div class='a'>x</div><div class='a'>y</div><p class='b' style='width: calc(50% - 1)'>z</p>\
        <form><input name='q'><textarea></textarea></form><svg><path d=''/></svg>\
        <iframe src='https://x.example'></iframe><script>1</script><h1>Title</h1>";
    let (doc, census) = normalize_census(html, &Limits::default());
    assert_eq!(doc, normalize(html), "the same tree as without counting");
    let n = |d: Dropped| census.dropped.get(&d).copied().unwrap_or(0);
    assert_eq!(n(Dropped::Property("position".into())), 2, "once for each element it's on: {census:?}");
    assert_eq!(n(Dropped::UnreadValue("position".into(), "absolute".into())), 2, "and by its value");
    assert_eq!(n(Dropped::Approximated("display".into(), "flex".into())), 2);
    assert_eq!(n(Dropped::Value("width".into(), "calc()".into())), 1);
    assert_eq!(n(Dropped::Element("input".into())), 1);
    assert_eq!(n(Dropped::Element("textarea".into())), 1);
    assert_eq!(n(Dropped::Element("svg".into())), 1);
    assert_eq!(n(Dropped::Element("iframe".into())), 1);
    // Not counted: what it does read, the browser's own defaults (h1's), and
    // what no page shows anyway (scripts).
    assert_eq!(census.dropped.len(), 8, "{census:?}");

    // Positioning is counted by value too, and an offset that hides a box as
    // off-screen; nothing else is, and the page lays out the same.
    let html = "<div style='position: relative; top: 2px'>a</div>\
                <div style='position:ABSOLUTE; left: -9999px; top: -50em'>b</div>\
                <div style='position: fixed; inset: 0; right: -10px; bottom: auto'>c</div>\
                <p style='color: red; float: left'>d</p>";
    let (doc, census) = normalize_census(html, &Limits::default());
    assert_eq!(doc, normalize(html));
    let values: Vec<String> = census
        .dropped
        .keys()
        .filter_map(|d| match d {
            Dropped::UnreadValue(p, v) => Some(format!("{p}: {v}")),
            _ => None,
        })
        .collect();
    assert_eq!(
        values,
        [
            "bottom: auto",
            "inset: <number>",
            "left: <off-screen>",
            "position: absolute",
            "position: fixed",
            "position: relative",
            "right: <number>px",
            "top: <number>px",
            "top: <off-screen>",
        ]
    );
    assert_eq!(
        Dropped::UnreadValue("left".into(), "<off-screen>".into()).to_string(),
        "value `left: <off-screen>`, not read"
    );

    // Zero font sizes and the CSS-wide keywords are used now, so not counted.
    let html = "<div style='font-size: 0px'><a style='color: inherit' href='https://x'>a</a></div>\
                <p style='font-size: 0; background-color: inherit; width: initial; margin: unset'>b</p>";
    let (_, census) = normalize_census(html, &Limits::default());
    assert!(census.dropped.is_empty(), "{census:?}");
}

// Profiles (#707): untrusted documents are as they were, first-party ones
// get their own limits, and untrusted content in them stays untrusted.

const LISTING: &str = "<style>p { color: #000080 }</style>\
    <h1>Notes</h1>\
    <div data-untrusted><style>p { color: #ff0000 } h1 { display: none }</style>\
    <p>From the developer</p><div><p>More <b>words</b></p></div></div>\
    <p>Install</p>";

#[test]
fn an_untrusted_document_is_as_it_was_before_profiles() {
    let doc = normalize(LISTING);
    assert_eq!(doc, simplehtml::normalize_profile(LISTING, Profile::Untrusted));
    assert_eq!(doc.profile, Profile::Untrusted);
    // `data-untrusted` means nothing there: nothing is marked, nothing is
    // first-party, and its sheets apply as any other's.
    assert!(doc.nodes.iter().all(|n| !n.untrusted));
    assert!((0..doc.nodes.len() as NodeId).all(|id| !doc.first_party(id)));
    let json = serde_json::to_string(&doc).unwrap();
    assert!(!json.contains("profile") && !json.contains("untrusted"), "{json}");
    assert_eq!(doc.style(find_text(&doc, "Install"), 0).color, Rgba([255, 0, 0, 255]));
}

#[test]
fn untrusted_content_in_a_first_party_page_stays_untrusted() {
    let doc = simplehtml::normalize_first_party(LISTING);
    assert_eq!(doc.profile, Profile::FirstParty);
    doc.validate(&Limits::of(Profile::FirstParty)).unwrap();
    // Every node in the marked element is untrusted, and nothing outside it.
    let inside = ["From the developer", "More", "words"];
    for t in inside {
        let id = find_text(&doc, t);
        assert!(doc.nodes[id as usize].untrusted && !doc.first_party(id), "{t}");
    }
    let marked = parent_of(&doc, parent_of(&doc, find_text(&doc, "From the developer")));
    assert!(doc.nodes[marked as usize].untrusted);
    for t in ["Notes", "Install"] {
        let id = find_text(&doc, t);
        assert!(!doc.nodes[id as usize].untrusted && doc.first_party(id), "{t}");
    }
    assert!(doc.first_party(0));
    // Its sheet doesn't style the page around it (nor itself): the page's does.
    let navy = Rgba([0, 0, 128, 255]);
    assert_eq!(doc.style(find_text(&doc, "Install"), 0).color, navy);
    assert_eq!(doc.style(find_text(&doc, "From the developer"), 0).color, navy);
    assert_ne!(doc.style(parent_of(&doc, find_text(&doc, "Notes")), 0).display, Display::None);
}

#[test]
fn a_first_party_page_has_room_for_a_long_reference() {
    // More nodes than an untrusted document may have.
    let rows: String = (0..12_000).map(|i| format!("<p>Entry {i}</p>")).collect();
    let untrusted = normalize(&rows);
    assert!(untrusted.truncated);
    let first_party = simplehtml::normalize_first_party(&rows);
    assert!(!first_party.truncated);
    first_party.validate(&Limits::of(Profile::FirstParty)).unwrap();
    assert!(first_party.validate(&Limits::default()).is_err(), "too big for the untrusted limits");
}

#[test]
fn demoting_a_first_party_tree_makes_all_of_it_untrusted() {
    let mut doc = simplehtml::normalize_first_party(LISTING);
    doc.demote();
    assert_eq!(doc.profile, Profile::Untrusted);
    assert!(doc.nodes.iter().all(|n| !n.untrusted));
    assert!((0..doc.nodes.len() as NodeId).all(|id| !doc.first_party(id)));
    doc.validate(&Limits::default()).unwrap();
}

#[test]
fn validation_refuses_first_party_content_inside_untrusted_content() {
    let mut doc = simplehtml::normalize_first_party(LISTING);
    let words = find_text(&doc, "words");
    doc.nodes[words as usize].untrusted = false;
    let err = doc.validate(&Limits::of(Profile::FirstParty)).unwrap_err();
    assert!(err.contains("untrusted content"), "{err}");
}

const FLEX_PAGE: &str = "<div id=row style='display:flex;gap:8px'><p>a</p><p style='flex:1'>b</p></div>\
     <div data-untrusted><div id=inner style='display:flex'><p>c</p></div></div>";

#[test]
fn only_a_first_party_pages_own_content_gets_flexbox() {
    let doc = simplehtml::normalize_first_party(FLEX_PAGE);
    let row = doc.nodes.iter().position(|n| n.anchor.as_deref() == Some("row")).unwrap() as NodeId;
    let inner = doc.nodes.iter().position(|n| n.anchor.as_deref() == Some("inner")).unwrap() as NodeId;
    assert_eq!(doc.style(row, 0).display, Display::Flex);
    assert_eq!(doc.style(row, 0).flex.as_ref().map(|f| f.column_gap), Some(8.0));
    assert_eq!(doc.style(inner, 0).display, Display::Block);
    assert!(doc.style(inner, 0).flex.is_none());
    let untrusted = normalize(FLEX_PAGE);
    assert!(untrusted.styles.iter().all(|s| !s.first_party_only()));
}

#[test]
fn demoting_a_tree_lays_its_flexbox_out_as_blocks() {
    let mut doc = simplehtml::normalize_first_party(FLEX_PAGE);
    assert!(doc.styles.iter().any(|s| s.first_party_only()));
    doc.demote();
    assert!(doc.styles.iter().all(|s| !s.first_party_only()));
    doc.validate(&Limits::default()).unwrap();
}

#[test]
fn validation_refuses_flexbox_in_untrusted_content() {
    let mut doc = simplehtml::normalize_first_party(FLEX_PAGE);
    doc.profile = Profile::Untrusted;
    for n in &mut doc.nodes {
        n.untrusted = false;
    }
    let err = doc.validate(&Limits::of(Profile::FirstParty)).unwrap_err();
    assert!(err.contains("first-party style"), "{err}");
}

/// A first-party page whose embedder gives its links and pictures its own
/// schemes, as IdealOS does.
fn with_schemes(page: &str) -> Doc {
    let limits = Limits {
        link_schemes: &["app:", "settings:", "doc:"],
        image_schemes: &["blob:"],
        ..Limits::of(Profile::FirstParty)
    };
    simplehtml::normalize_profile_with(page, Profile::FirstParty, &limits)
}

#[test]
fn a_first_party_pages_own_content_links_to_documents_and_shows_blobs() {
    let page = "<p><a href='doc:1234'>a note</a> <a href='javascript:x()'>no</a> \
                <a href='https://example.com/'>web</a> <img src='blob:abcd' alt='pic'></p>\
                <div data-untrusted><a href='doc:5678'>theirs</a></div>";
    let doc = with_schemes(page);
    assert_eq!(doc.links, vec!["doc:1234".to_string(), "https://example.com/".to_string()]);
    let pic = doc.nodes.iter().find_map(|n| match &n.kind {
        simplehtml::Kind::Image(i) => Some(i.src.clone()),
        _ => None,
    });
    assert_eq!(pic, Some(simplehtml::ImageSrc::Relative("blob:abcd".into())));
    // Untrusted documents keep only the usual schemes.
    let untrusted = normalize(page);
    assert_eq!(untrusted.links, vec!["https://example.com/".to_string()]);
}

/// Invoker buttons (#710): a first-party page's own buttons keep a custom
/// command and what it's for; untrusted ones are plain text, as before.
#[test]
fn first_party_buttons_keep_custom_commands_and_untrusted_ones_dont() {
    let page = "<pre id=ex>osctl app list</pre>\
        <button commandfor=ex command=--copy>Copy</button>\
        <button command=--open-terminal>Open Terminal</button>\
        <button command=show-modal commandfor=ex>Standard</button>\
        <button command='--bad name'>Bad</button>\
        <div data-untrusted><button command=--copy commandfor=ex>Theirs</button></div>";
    let button = |doc: &Doc, text: &str| {
        let t = find_text(doc, text);
        doc.nodes.iter().position(|n| n.children.contains(&t)).expect(text) as NodeId
    };
    let doc = simplehtml::normalize_first_party(page);
    doc.validate(&Limits::of(doc.profile)).unwrap();
    let copy = button(&doc, "Copy");
    assert_eq!(doc.nodes[copy as usize].role, Role::Button);
    assert_eq!(doc.command(copy), simplehtml::Command::new("--copy", Some("ex")).as_ref());
    let open = doc.command(button(&doc, "Open Terminal")).unwrap();
    assert_eq!((open.name.as_str(), open.target.as_deref()), ("--open-terminal", None));
    // Only custom commands; a bad name is none.
    // A built-in command is kept, for the renderer to carry out (m7 #1043).
    let standard = doc.command(button(&doc, "Standard")).unwrap();
    assert!(standard.is_built_in() && standard.name == "show-modal");
    assert_eq!(doc.command(button(&doc, "Bad")), None);
    let theirs = button(&doc, "Theirs");
    assert_eq!((doc.nodes[theirs as usize].role, doc.command(theirs)), (Role::Generic, None));
    assert_eq!(doc.commands.len(), 3);

    let doc = normalize(page);
    assert!(doc.commands.is_empty() && doc.nodes.iter().all(|n| n.role != Role::Button));

    // A tree that claims a bad command isn't taken.
    let mut doc = simplehtml::normalize_first_party(page);
    doc.commands[0].1.name = "copy".into();
    assert!(doc.validate(&Limits::of(doc.profile)).is_err());
    let mut doc = simplehtml::normalize_first_party(page);
    doc.commands.reverse();
    assert!(doc.validate(&Limits::of(doc.profile)).is_err(), "out of order");
}

#[test]
fn first_party_pages_link_to_apps_and_settings_and_untrusted_ones_dont() {
    let page = "<p><a href='app:terminal'>Terminal</a> <a href='settings:date-time'>clock</a> \
                <a href='SETTINGS:bluetooth'>BT</a> <a href='app:../x'>no</a> <a href='app:'>no</a> \
                <a href='javascript:x()'>no</a></p><div data-untrusted><a href='app:files'>theirs</a></div>";
    let doc = with_schemes(page);
    assert_eq!(doc.links, ["app:terminal", "settings:date-time", "settings:bluetooth"]);
    assert!(normalize(page).links.is_empty(), "untrusted pages get none of them");
    assert!(simplehtml::normalize_first_party(page).links.is_empty(), "nor first-party ones not given them");
}

#[test]
fn a_background_image_is_a_picture_node_before_the_boxs_content() {
    let doc = normalize_at(
        "<style>.hero{background:#123 url('img/hero.jpg') no-repeat center / cover}</style>\
         <table><tr><td class='hero'>Hero</td><td background='cid:bg@x'>Old</td>\
         <td style='background-image:url(https://x/a.png);background-image:none'>None</td>\
         <td style='background-image:linear-gradient(#fff,#000)'>Gradient</td>\
         <td style='background:url(javascript:alert(1))'>Script</td></tr></table>",
        Some("https://news.example.com/mail/"),
        &Limits::default(),
    );
    doc.validate(&Limits::default()).unwrap();
    let background = |text: &str| {
        let cell = &doc.nodes[parent_of(&doc, find_text(&doc, text)) as usize];
        let first = &doc.nodes[cell.children[0] as usize];
        match &first.kind {
            Kind::Image(i) if i.background => {
                assert!(first.a11y_hidden, "{text}: not read out");
                assert!(
                    doc.sets[first.style as usize]
                        .iter()
                        .all(|&s| doc.styles[s as usize].display == Display::None),
                    "{text}: never laid out itself"
                );
                Some(i.src.clone())
            }
            _ => None,
        }
    };
    assert_eq!(
        background("Hero"),
        Some(ImageSrc::Remote("https://news.example.com/mail/img/hero.jpg".into()))
    );
    assert_eq!(background("Old"), Some(ImageSrc::Cid("bg@x".into())), "HTML's background attribute");
    assert_eq!(background("None"), None, "a later none wins");
    assert_eq!(background("Gradient"), None);
    assert_eq!(background("Script"), None, "only addresses a picture can come from");
    let hero = &doc.nodes[parent_of(&doc, find_text(&doc, "Hero")) as usize];
    let s = &doc.styles[doc.sets[hero.style as usize][0] as usize];
    assert!(s.background_image);
    assert_eq!(s.background_repeat, [false, false]);
    assert_eq!(s.background_position, [Length::Percent(50.0); 2]);
    assert_eq!(s.background_size, simplehtml::style::BackgroundSize::Cover);
    assert_eq!(s.background, Rgba([0x11, 0x22, 0x33, 255]));
}

#[test]
fn shared_cascades_keep_elements_that_differ_apart() {
    // Alike elements share their styles: inputs that differ only by type
    // don't, as the browser's sheet styles checkboxes apart.
    let doc = simplehtml::normalize_first_party(
        "<form action=--go><input name=a><input type=checkbox name=b><input name=c></form>",
    );
    let sets: Vec<u16> = doc.controls.iter().map(|c| doc.nodes[c.node as usize].style).collect();
    assert_eq!(sets.len(), 3, "{:?}", doc.controls);
    assert_eq!(sets[0], sets[2]);
    assert_ne!(sets[0], sets[1]);
    // And so do elements under parents styled differently.
    let doc = normalize("<p style='color: red'><b>x</b></p><p style='color: blue'><b>y</b></p>");
    let x = parent_of(&doc, find_text(&doc, "x"));
    let y = parent_of(&doc, find_text(&doc, "y"));
    assert_ne!(doc.style(x, 0).color, doc.style(y, 0).color);
}

/// A page with more breakpoints than mail may have: a web page keeps them, and
/// one taken as untrusted keeps what untrusted pages may.
#[test]
fn a_web_page_keeps_more_width_bands() {
    let rules: String =
        (1..=12).map(|i| format!("@media (min-width: {}px) {{ p {{ width: {i}px }} }}", i * 100)).collect();
    let html = format!("<style>{rules}</style><p>x</p>");
    let limits = Limits::of(simplehtml::Profile::Web);
    let mut doc = simplehtml::normalize_web(&html, None, &limits);
    assert_eq!(doc.bands.len(), 13);
    doc.validate(&limits).unwrap();
    doc.demote();
    doc.validate(&Limits::default()).unwrap();
    assert_eq!(normalize_with(&html, &Limits::default()).bands.len(), 4);
}

/// The style of the element around `text` in the band that's `width` wide.
fn style_at<'d>(doc: &'d Doc, text: &str, width: u32) -> &'d simplehtml::style::Style {
    let band = doc.bands.iter().rposition(|b| *b <= width).unwrap();
    doc.style(parent_of(doc, find_text(doc, text)), band)
}

#[test]
fn custom_properties_are_inherited_and_change_with_the_width() {
    let doc = normalize(
        "<style>:root{--ink:#010203;--gap:4px;--both:var(--gap) 8px}\
         .in{--ink:red;color:var(--ink)} p{color:var(--ink);padding:var(--both)}\
         .bad{color:blue;color:var(--nothing);margin:7px;margin:var(--ink)}\
         .big{font-size:var(--big, 30px)} .other{--nothing:1px} \
         @media (min-width:600px){:root{--ink:lime}}</style>\
         <p>one</p><div class=in>two<p>three</p></div><p style='--ink:#fff'>four</p>\
         <div class=in><div class=bad>five</div></div><p class=big>six</p>",
    );
    let color = |t: &str, w| style_at(&doc, t, w).color;
    assert_eq!(color("one", 400), Rgba([1, 2, 3, 255]));
    assert_eq!(color("one", 900), Rgba([0, 255, 0, 255]));
    assert_eq!([color("two", 900), color("three", 900)], [Rgba([255, 0, 0, 255]); 2]);
    assert_eq!(color("four", 400), Rgba([255; 4]));
    assert_eq!(style_at(&doc, "one", 400).padding[..2], [Length::Px(4.0), Length::Px(8.0)]);
    // With no value it's as `unset`; one that's no margin isn't read.
    assert_eq!(color("five", 400), Rgba([255, 0, 0, 255]));
    assert_eq!(style_at(&doc, "five", 400).margin[0], Length::Px(7.0));
    assert_eq!(style_at(&doc, "six", 400).font_size, 30.0);
    // One the page declares nowhere is in a sheet that didn't come.
    let doc =
        normalize("<style>a{color:var(--link);margin:0 var(--gap)}</style><a href='https://x.example'>x</a>");
    assert_eq!(style_at(&doc, "x", 400).color, Rgba([0, 0, 0xee, 255]));
    doc.validate(&Limits::default()).unwrap();
}

#[test]
fn units_of_the_view_and_the_root_element() {
    let doc = normalize(
        "<style>html{font-size:62.5%} p{font-size:1.6rem;padding-left:2vw} \
         .full{width:100vw;height:100vh;min-height:50vh} \
         .out{width:100vw;margin-left:calc(50% - 50vw)}</style>\
         <p>one</p><div class=full>two</div><div class=out>three</div>",
    );
    assert!(doc.bands.len() > 1, "a page with vw has bands to work it out in");
    let s = style_at(&doc, "one", 1000);
    assert_eq!((s.font_size, s.padding[3]), (16.0, Length::Px(19.2)));
    assert_eq!(style_at(&doc, "one", 100).padding[3], Length::Px(7.2));
    let s = style_at(&doc, "two", 1000);
    assert_eq!((s.width, s.height, s.min_height), (Length::Percent(100.0), Length::Auto, Length::Px(400.0)));
    let s = style_at(&doc, "three", 1000);
    assert_eq!(s.width, Length::Px(960.0), "moved out of its box by the view's width: as wide as that");
    assert!(matches!(s.margin[3], Length::Calc(c) if c.of(600.0) == -180.0), "{:?}", s.margin);
    doc.validate(&Limits::default()).unwrap();
}

#[test]
fn a_calc_length_survives_being_stored() {
    let doc = normalize("<div style='width:calc(100% - 20px)'>x</div>");
    let back: Doc = serde_json::from_str(&serde_json::to_string(&doc).unwrap()).unwrap();
    back.validate(&Limits::default()).unwrap();
    assert_eq!(style_at(&back, "x", 400), style_at(&doc, "x", 400));
}

#[test]
fn a_box_cut_out_by_a_picture_isnt_a_solid_square() {
    let html = "<style>i{display:block;background:#000;-webkit-mask-image:url(https://x.example/i.svg)}\
                b{background:red;mask-image:linear-gradient(#000,transparent)}</style><i>x</i><b>y</b>";
    let doc = simplehtml::normalize_web(html, None, &Limits::of(simplehtml::Profile::Web));
    assert_eq!(style_at(&doc, "x", 400).background, Rgba::TRANSPARENT);
    assert_eq!(style_at(&doc, "y", 400).background, Rgba([255, 0, 0, 255]), "one that only fades stays");
}

#[test]
fn a_mask_is_kept_as_a_picture_tinted_with_the_boxs_colour() {
    use simplehtml::style::{BackgroundSize, Length};
    use simplehtml::{ImageSrc, Kind};
    let web = Limits::of(simplehtml::Profile::Web);
    let page = |css: &str| simplehtml::normalize_web(&format!("<style>{css}</style><i>x</i>"), None, &web);
    // Wikipedia's icons: a colour, and a picture to cut it to.
    let doc = page(
        "i{display:block;background-color:#36c;-webkit-mask-image:url(https://x.example/old.svg);\
         mask-image:url(https://x.example/i.svg);mask-size:16px;mask-position:center;mask-repeat:no-repeat}",
    );
    let s = style_at(&doc, "x", 400);
    assert_eq!(s.extras.as_ref().and_then(|e| e.mask), Some(Rgba([0x33, 0x66, 0xcc, 255])));
    assert_eq!(s.background, Rgba::TRANSPARENT, "no fill: only the picture's shape shows");
    assert!(s.background_image);
    assert_eq!(s.background_size, BackgroundSize::Size(Length::Px(16.0), Length::Auto));
    assert_eq!(s.background_position, [Length::Percent(50.0); 2]);
    assert_eq!(s.background_repeat, [false, false]);
    let picture = doc.nodes.iter().find_map(|n| match &n.kind {
        Kind::Image(i) if i.background => Some(i.src.clone()),
        _ => None,
    });
    assert_eq!(picture, Some(ImageSrc::Remote("https://x.example/i.svg".into())), "the last one given");

    // The shorthand, with what a background's hasn't.
    let doc = page(
        "i{display:block;background:#000;mask:url(https://x.example/i.png) center / contain no-repeat alpha}",
    );
    let s = style_at(&doc, "x", 400);
    assert_eq!(s.extras.as_ref().and_then(|e| e.mask), Some(Rgba([0, 0, 0, 255])));
    assert_eq!((s.background_size, s.background_repeat), (BackgroundSize::Contain, [false, false]));

    // Nothing to tint, or a picture of its own to cut: nothing shows.
    for css in [
        "i{display:block;mask-image:url(https://x.example/i.svg)}",
        "i{display:block;background:url(https://x.example/photo.jpg);mask-image:url(https://x.example/i.svg)}",
        "i{display:block;background:linear-gradient(red,blue);mask-image:url(https://x.example/i.svg)}",
    ] {
        let doc = page(css);
        let s = style_at(&doc, "x", 400);
        assert_eq!((s.extras.as_ref().and_then(|e| e.mask), s.background_image), (None, false), "{css}");
        assert_eq!(s.background, Rgba::TRANSPARENT, "{css}");
    }

    // Mail has no masks: its box is as it was.
    let doc = normalize(
        "<style>i{display:block;background:#000;mask-image:url(https://x.example/i.svg)}</style><i>x</i>",
    );
    let s = style_at(&doc, "x", 400);
    assert_eq!((s.background, s.background_image, s.extras.is_none()), (Rgba([0, 0, 0, 255]), false, true));
}

#[test]
fn rules_for_what_isnt_in_the_page_take_no_width_bands() {
    // Gmail puts a `<u>` before a message's body, and the message has rules
    // for each phone that only match there.
    let html = "<style>@media (min-width:320px) and (max-width:374px){u ~ div .m{width:320px}}\
                @media (min-width:375px) and (max-width:413px){u ~ div .m{width:375px}}\
                @media (max-width:600px){.m p{font-size:17px}}</style><div><div class=m><p>x</p></div></div>";
    let doc = normalize(html);
    assert_eq!(doc.bands, [0, 601]);
    assert_eq!((style_at(&doc, "x", 500).font_size, style_at(&doc, "x", 700).font_size), (17.0, 16.0));
}

#[test]
fn a_child_is_told_apart_by_its_place() {
    let doc = normalize(
        "<style>td:first-child{color:red} tr:nth-child(even) td{color:blue} td:not(.a) + td{color:lime}\
         @supports (display:flex){td{color:#fff !important}}</style>\
         <table><tr><td>1<td>2<tr><td>3<td>4<tr><td class=a>5<td>6</table>",
    );
    let red = |t| style_at(&doc, t, 500).color.0;
    assert_eq!(["1", "2", "3"].map(red), [[255, 0, 0, 255], [0, 255, 0, 255], [0, 0, 255, 255]]);
    assert_eq!(["4", "5", "6"].map(red), [[0, 255, 0, 255], [255, 0, 0, 255], [0, 0, 0, 255]]);
}

#[test]
fn noscript_holds_markup_since_no_script_runs() {
    let doc =
        normalize("<p>a</p><noscript><img src='https://x.example/a.png' alt='pic'><b>bold</b></noscript>");
    assert_eq!(texts(&doc), "a|bold", "its tags are read, not shown as text");
    assert_eq!(image_srcs(&doc), [ImageSrc::Remote("https://x.example/a.png".into())]);
    // A tracker's frame in it, made not to be seen, gets no card.
    let doc = normalize(
        "<noscript><iframe src='https://t.example/ns.html' height='0' width='0'></iframe>\
         <iframe src='https://t.example/b' style='display:none;visibility:hidden'></iframe></noscript><p>a</p>",
    );
    assert!(doc.nodes.iter().all(|n| !matches!(n.kind, Kind::Placeholder(_))));
}

#[test]
fn before_and_after_make_boxes_with_their_text() {
    use simplehtml::normalize_web;
    let web = Limits::of(Profile::Web);
    let page = |css: &str, body: &str| normalize_web(&format!("<style>{css}</style>{body}"), None, &web);
    // Wikipedia's rows of links: a dot after each but the last.
    let css = r#"li::after{content:"\a0 · ";font-weight:bold} li:last-child::after{content:none}"#;
    let doc = page(css, "<ul><li>One</li><li>two</li></ul>");
    assert_eq!(texts(&doc), "One|\u{a0}· |two");
    let dot = parent_of(&doc, find_text(&doc, "·"));
    assert_eq!(doc.nodes[dot as usize].role, Role::Generated);
    assert_eq!(doc.style(dot, 0).font_weight, 700, "it takes the rule's own styles");
    assert_eq!(doc.nodes[parent_of(&doc, dot) as usize].children.last(), Some(&dot), "last in its element");

    // Before comes first; `attr()` and strings join; one colon is read too.
    let doc = page(
        r#"b::before{content:"<" attr(title) '> '} b:after{content:"\21 " "\"";}"#,
        "<b title='T'>x</b>",
    );
    assert_eq!(texts(&doc), "<T> |x|!\"");

    // No box without `content`, for `none` or `normal`, or in a picture.
    let doc = page(
        "p::before{color:red} i::before{content:none} u::after{content:normal} img::after{content:'no'}",
        "<p>a</p><i>b</i><u>c</u><img src='https://x.example/a.png'>",
    );
    assert_eq!(texts(&doc), "a|b|c");
    assert!(doc.nodes.iter().all(|n| n.role != Role::Generated));

    // An empty string makes a box with no text (a float clearer), and so does
    // content that isn't text.
    let doc = page(
        "div::after{content:'';display:block} p::before{content:counter(n) url(x.png)}",
        "<div>a</div><p>b</p>",
    );
    assert_eq!(texts(&doc), "a|b");
    assert_eq!(doc.nodes.iter().filter(|n| n.role == Role::Generated).count(), 2);

    // The more specific rule's content wins, and an important one over it.
    let doc = page(
        "#a::after{content:'id'} p::after{content:'tag'} p::before{content:'imp' !important} #a::before{content:'no'}",
        "<p id=a>x</p>",
    );
    assert_eq!(texts(&doc), "imp|x|id");

    // An icon font's letters are left out: no font here has them.
    let doc = page(r#"i::before{content:"\f101"} b::before{content:"\e900 ok"}"#, "<i>a</i><b>c</b>");
    assert_eq!(texts(&doc), "a|ok|c");

    // Not in email: mail programs take them out.
    let doc = normalize("<style>p::after{content:'no'}</style><p>mail</p>");
    assert_eq!(texts(&doc), "mail");
    doc.validate(&Limits::default()).unwrap();
}
