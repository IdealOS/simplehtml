//! Getting pages, off the window's thread: each request on a thread of its
//! own, which fetches the page, normalizes it, then loads its pictures, and
//! wakes the window after each. A page that's slow, huge or hostile holds
//! only its own thread; the window goes on drawing and taking input, and a
//! newer request makes its result stale.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

use simplehtml::pictures::{Picture, load_all};
use simplehtml::{Doc, Limits, NodeId};
use simplehtml_pictures::{Loader, MOST_PICTURES, Remote};
use simplehtml_viewer::{Waker, escape};

/// The biggest page read, in bytes.
const MOST_PAGE: u64 = 8 << 20;
/// How long a page may take to come, start to end.
const TIMEOUT: Duration = Duration::from_secs(30);

/// The built-in start page's address.
pub const START: &str = "about:start";

/// What a request came to. `id` is the request's.
pub enum Reply {
    /// The page, normalized, from `url` (where any redirects ended).
    Page { id: u64, url: String, doc: Box<Doc> },
    /// Its pictures, loaded after it.
    Pictures { id: u64, pictures: HashMap<NodeId, Arc<Picture>> },
    /// It couldn't be had.
    Failed { id: u64, url: String, error: String },
}

/// Sends requests off to their threads, and has their replies.
pub struct Fetcher {
    replies: Receiver<Reply>,
    send: Sender<Reply>,
    waker: Waker,
    start: String,
}

impl Fetcher {
    /// A fetcher that wakes the window with `waker` when a reply comes, and
    /// shows `start` (HTML) for [`START`].
    pub fn new(waker: Waker, start: String) -> Fetcher {
        let (send, replies) = channel();
        Fetcher { replies, send, waker, start }
    }

    /// Gets `url` (an `http:` or `https:` URL, a `file:` URL or path, or
    /// [`START`]), on a thread of its own, for request `id`.
    pub fn request(&self, id: u64, url: &str) {
        let (send, waker, url, start) =
            (self.send.clone(), self.waker.clone(), url.to_string(), self.start.clone());
        std::thread::spawn(move || {
            let reply = match page(&url, &start) {
                Ok((url, doc)) => {
                    // The page shows first; its pictures, which may take a
                    // while more, follow.
                    let kept = doc.clone();
                    if send.send(Reply::Page { id, url, doc: Box::new(doc) }).is_err() {
                        return;
                    }
                    waker.wake();
                    let loader = Loader { remote: Remote::Always, ..Loader::default() };
                    Reply::Pictures { id, pictures: load_all(&kept, &loader, MOST_PICTURES) }
                }
                Err(error) => Reply::Failed { id, url, error },
            };
            if send.send(reply).is_ok() {
                waker.wake();
            }
        });
    }

    /// A reply that's come, if one has.
    pub fn try_reply(&self) -> Option<Reply> {
        self.replies.try_recv().ok()
    }

    /// The next reply, waiting up to `wait` for it.
    pub fn reply(&self, wait: Duration) -> Option<Reply> {
        self.replies.recv_timeout(wait).ok()
    }
}

/// `url`'s page, normalized, and where it was got from in the end.
fn page(url: &str, start: &str) -> Result<(String, Doc), String> {
    if url == START {
        return Ok((url.to_string(), simplehtml::normalize_first_party(start)));
    }
    let lower = url.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") {
        use ureq::ResponseExt;
        let agent: ureq::Agent = ureq::Agent::config_builder().timeout_global(Some(TIMEOUT)).build().into();
        let mut response = agent.get(url).call().map_err(|e| e.to_string())?;
        let at = response.get_uri().to_string();
        let kind = response
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .map(|v| v.split(';').next().unwrap_or("").trim().to_ascii_lowercase())
            .unwrap_or_default();
        let html = match kind.as_str() {
            "" | "text/html" | "application/xhtml+xml" => {
                let bytes = response
                    .body_mut()
                    .with_config()
                    .limit(MOST_PAGE)
                    .read_to_vec()
                    .map_err(|e| e.to_string())?;
                String::from_utf8_lossy(&bytes).into_owned()
            }
            "text/plain" => {
                let bytes = response
                    .body_mut()
                    .with_config()
                    .limit(MOST_PAGE)
                    .read_to_vec()
                    .map_err(|e| e.to_string())?;
                format!("<pre>{}</pre>", escape(&String::from_utf8_lossy(&bytes)))
            }
            k if k.starts_with("image/") => format!("<img src=\"{}\">", escape(&at)),
            k => return Err(format!("it's {k}, which a browser without plug-ins can't show")),
        };
        return Ok((at.clone(), simplehtml::normalize_at(&html, Some(&at), &Limits::default())));
    }
    let path = url.strip_prefix("file://").unwrap_or(url);
    let size = std::fs::metadata(path).map_err(|e| e.to_string())?.len();
    if size > MOST_PAGE {
        return Err(format!("{size} bytes is more than {MOST_PAGE}"));
    }
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    Ok((format!("file://{path}"), simplehtml::normalize(&String::from_utf8_lossy(&bytes))))
}
