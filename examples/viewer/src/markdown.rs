//! Markdown to HTML, for the help viewer and the Markdown preview.

/// The look of a Markdown page: close to the IdealOS Editor's preview.
const STYLE: &str = "
body { margin: 0; padding: 24px 32px; font-family: sans-serif; font-size: 15px; line-height: 1.55; color: #1f2328; background: #ffffff; }
h1 { font-size: 28px; margin: 0 0 16px; padding-bottom: 8px; border-bottom: 1px solid #d8dee4; }
h2 { font-size: 21px; margin: 24px 0 12px; padding-bottom: 6px; border-bottom: 1px solid #d8dee4; }
h3 { font-size: 17px; margin: 20px 0 8px; }
p, ul, ol, table, pre, blockquote { margin: 0 0 14px; }
a { color: #0969da; }
code { font-family: monospace; font-size: 13px; background: #eff1f3; padding: 1px 4px; border-radius: 4px; }
pre { font-family: monospace; font-size: 13px; background: #f6f8fa; padding: 12px 14px; border-radius: 6px; border: 1px solid #d8dee4; }
pre code { background: transparent; padding: 0; }
blockquote { color: #59636e; border-left: 4px solid #d1d9e0; padding: 0 14px; margin-left: 0; }
table { border-collapse: collapse; }
th, td { border: 1px solid #d1d9e0; padding: 5px 12px; }
th { background: #f6f8fa; font-weight: bold; }
hr { border: 0; border-top: 2px solid #d8dee4; margin: 20px 0; }
img { max-width: 100%; }
li.task-item { list-style: none; margin-left: -18px; }
.task { display: inline-block; width: 10px; height: 10px; border: 2px solid #8c959f; border-radius: 3px; margin-right: 7px; }
.task.done { background: #0969da; border-color: #0969da; }
";

/// `text` (Markdown, with tables, strikethrough, task lists and footnotes) as
/// a whole HTML page, titled by its first heading.
pub fn markdown(text: &str) -> String {
    use pulldown_cmark::{Event, HeadingLevel, Options, Parser, Tag, TagEnd};

    let options = Options::ENABLE_TABLES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_FOOTNOTES;
    let mut title = String::new();
    let mut in_title = false;
    let events: Vec<Event> = Parser::new_ext(text, options)
        .inspect(|e| match e {
            Event::Start(Tag::Heading { level: HeadingLevel::H1, .. }) if title.is_empty() => in_title = true,
            Event::End(TagEnd::Heading(HeadingLevel::H1)) => in_title = false,
            Event::Text(t) | Event::Code(t) if in_title => title.push_str(t),
            _ => {}
        })
        // A task's checkbox is a form control, which simplehtml doesn't
        // show (and the fonts have no ☐ or ☑): a box drawn with CSS instead.
        .map(|e| match e {
            Event::TaskListMarker(done) => Event::InlineHtml(
                if done { "<span class=\"task done\"></span>" } else { "<span class=task></span>" }.into(),
            ),
            e => e,
        })
        .collect();
    let mut body = String::new();
    pulldown_cmark::html::push_html(&mut body, events.into_iter());
    // A task's item has no bullet; a code block, no blank last line.
    let body = body
        .replace("<li><span class=", "<li class=task-item><span class=")
        .replace("\n</code></pre>", "</code></pre>");
    format!(
        "<!doctype html><html><head><meta charset=utf-8><title>{}</title><style>{STYLE}</style></head><body>{body}</body></html>",
        crate::escape(&title)
    )
}

#[cfg(test)]
mod tests {
    use super::markdown;

    #[test]
    fn markdown_becomes_a_page_titled_by_its_heading() {
        let html = markdown(
            "# Getting *started*\n\nSome `code`, a [link](other.md).\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\n- [x] done\n- [ ] not yet\n",
        );
        assert!(html.contains("<title>Getting started</title>"), "{html}");
        assert!(html.contains("<table>") && html.contains("href=\"other.md\""), "{html}");
        assert!(html.contains("<li class=task-item><span class=\"task done\"></span>"), "{html}");
        let doc = simplehtml::normalize_first_party(&html);
        assert_eq!(doc.title.as_deref(), Some("Getting started"));
    }
}
