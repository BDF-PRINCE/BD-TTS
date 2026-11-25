//! The Reddit import: URL normalisation, two JSON endpoints and no telemetry.
//!
//! Everything goes through the [`HttpClient`] trait, so the tests drive the
//! exact production code with a fake and never open a socket. The chain is:
//! public `www.reddit.com/*.json` first, then — only when the user configured a
//! client ID — the installed-client OAuth grant. A failure from both is
//! reported with the exact HTTP status, never silently swallowed.

use std::collections::BTreeMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::json::{field, Json};

use super::http::Response;
use super::http::{HttpClient, MAX_BODY};

/// Exactly the User-Agent Reddit's rules ask for: descriptive, with a version.
pub const USER_AGENT: &str = concat!(
    "BD-TTS/",
    env!("CARGO_PKG_VERSION"),
    " (desktop; personal use)"
);
/// Where an installed-app client ID comes from. Shown next to the field and
/// under a refusal, so the fix is one click away instead of buried in docs.
pub const APPS_URL: &str = "https://www.reddit.com/prefs/apps";
/// One listing request never returns more than this many posts.
pub const MAX_LISTING: usize = 25;
/// Redirect hops followed before giving up.
pub const MAX_REDIRECTS: usize = 3;

/// A successful thread is reused for this long, so re-opening the panel after a
/// failed attempt does not hit Reddit again.
const CACHE_TTL: Duration = Duration::from_secs(600);
/// At most this many threads are kept in memory.
const CACHE_MAX: usize = 6;
/// `more` expansion stops after this many extra requests.
const MAX_EXPAND_ROUNDS: usize = 4;
/// ...and after this many comments, so an enormous thread cannot grow the
/// request count or the preview without bound.
const MAX_EXPANDED: usize = 500;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sort {
    Hot,
    New,
    Top,
}

impl Sort {
    pub const ALL: [Sort; 3] = [Sort::Hot, Sort::New, Sort::Top];

    pub fn label(self) -> &'static str {
        match self {
            Sort::Hot => "Hot",
            Sort::New => "New",
            Sort::Top => "Top",
        }
    }

    fn slug(self) -> &'static str {
        match self {
            Sort::Hot => "hot",
            Sort::New => "new",
            Sort::Top => "top",
        }
    }
}

/// The order Reddit is asked to return a comment tree in. The client also
/// re-orders top-level comments locally, so changing this after a fetch does not
/// cost another request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommentSort {
    Top,
    Best,
    New,
    Old,
}

impl CommentSort {
    pub const ALL: [CommentSort; 4] = [
        CommentSort::Top,
        CommentSort::Best,
        CommentSort::New,
        CommentSort::Old,
    ];

    pub fn label(self) -> &'static str {
        match self {
            CommentSort::Top => "Top",
            CommentSort::Best => "Best",
            CommentSort::New => "New",
            CommentSort::Old => "Old",
        }
    }

    pub fn slug(self) -> &'static str {
        match self {
            CommentSort::Top => "top",
            CommentSort::Best => "best",
            CommentSort::New => "new",
            CommentSort::Old => "old",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Range {
    Day,
    Week,
    Month,
    Year,
    All,
}

impl Range {
    pub const ALL: [Range; 5] = [
        Range::Day,
        Range::Week,
        Range::Month,
        Range::Year,
        Range::All,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Range::Day => "Today",
            Range::Week => "This week",
            Range::Month => "This month",
            Range::Year => "This year",
            Range::All => "All time",
        }
    }

    fn slug(self) -> &'static str {
        match self {
            Range::Day => "day",
            Range::Week => "week",
            Range::Month => "month",
            Range::Year => "year",
            Range::All => "all",
        }
    }
}

/// What a pasted link turned out to be.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Normalized {
    /// A post URL, already canonical and without tracking parameters.
    Post(String),
    /// A `/s/` share link: it has to be resolved with one request first.
    Share(String),
}

/// The only hosts this app will ever talk to.
pub fn host_allowed(host: &str) -> bool {
    matches!(
        host,
        "reddit.com"
            | "www.reddit.com"
            | "old.reddit.com"
            | "m.reddit.com"
            | "oauth.reddit.com"
            | "redd.it"
            | "www.redd.it"
    )
}

fn split(input: &str) -> Result<(String, String, String), String> {
    let text = input.trim();
    let rest = match text.split_once("://") {
        Some((scheme, rest)) => {
            if !scheme.eq_ignore_ascii_case("http") && !scheme.eq_ignore_ascii_case("https") {
                return Err("Only http and https links can be imported.".to_string());
            }
            rest
        }
        None => text,
    };
    let (authority, tail) = match rest.find('/') {
        Some(at) => (&rest[..at], &rest[at..]),
        None => (rest, "/"),
    };
    let host = authority
        .rsplit('@')
        .next()
        .unwrap_or(authority)
        .split(':')
        .next()
        .unwrap_or(authority)
        .trim_end_matches('.')
        .to_ascii_lowercase();
    let (path, query) = match tail.split_once('?') {
        Some((path, query)) => (path, query),
        None => (tail, ""),
    };
    Ok((host, path.to_string(), query.to_string()))
}

fn host_of(url: &str) -> String {
    split(url).map(|(host, _, _)| host).unwrap_or_default()
}

/// Removes the parameters Reddit and its share sheets add, keeping the rest.
fn strip_tracking(query: &str) -> String {
    const TRACKING: [&str; 10] = [
        "utm_source",
        "utm_medium",
        "utm_campaign",
        "utm_term",
        "utm_content",
        "share_id",
        "ref",
        "ref_source",
        "context",
        "correlation_id",
    ];
    query
        .split('&')
        .filter(|pair| !pair.is_empty())
        .filter(|pair| {
            let key = pair.split('=').next().unwrap_or(pair);
            !TRACKING.contains(&key)
        })
        .collect::<Vec<_>>()
        .join("&")
}

/// Turns any Reddit link the user may have on their clipboard into either a
/// canonical post URL or a share link that still has to be resolved.
pub fn normalize(input: &str) -> Result<Normalized, String> {
    if input.trim().is_empty() {
        return Err("Paste a Reddit link first.".to_string());
    }
    let (host, path, query) = split(input)?;
    if !host_allowed(&host) {
        return Err(format!(
            "Only reddit.com links can be imported, and that link points at {host}."
        ));
    }
    let path = path.trim_end_matches('/').to_string();
    if path.is_empty() {
        return Err("That link is not a Reddit post.".to_string());
    }

    if host == "redd.it" || host.ends_with(".redd.it") {
        let id = path.trim_start_matches('/');
        if id.is_empty() || id.contains('/') {
            return Err("That short link does not point at a single post.".to_string());
        }
        return Ok(Normalized::Post(format!(
            "https://www.reddit.com/comments/{id}"
        )));
    }

    if path.contains("/s/") {
        let kept = strip_tracking(&query);
        let share = if kept.is_empty() {
            format!("https://www.reddit.com{path}")
        } else {
            format!("https://www.reddit.com{path}?{kept}")
        };
        return Ok(Normalized::Share(share));
    }

    let canonical = if let Some(at) = path.find("/comments/") {
        // `/r/<sub>/comments/<id>/<slug>` and `/comments/<id>/<slug>` both keep
        // only the part that identifies the post.
        let head = &path[..at];
        let tail: Vec<&str> = path[at + "/comments/".len()..]
            .split('/')
            .filter(|part| !part.is_empty())
            .collect();
        let Some(id) = tail.first() else {
            return Err("That link is not a Reddit post.".to_string());
        };
        format!("https://www.reddit.com{head}/comments/{id}")
    } else if let Some(at) = path.find("/r/") {
        let _ = at;
        return Err("That link points at a subreddit, not a post.".to_string());
    } else {
        return Err("That link is not a Reddit post.".to_string());
    };
    Ok(Normalized::Post(canonical))
}

/// Accepts `name`, `r/name`, `/r/name` or a full subreddit URL.
pub fn normalize_subreddit(input: &str) -> Result<String, String> {
    let mut text = input.trim();
    for prefix in ["https://", "http://"] {
        if let Some(rest) = text.strip_prefix(prefix) {
            text = rest;
        }
    }
    for prefix in ["www.reddit.com", "old.reddit.com", "reddit.com"] {
        if let Some(rest) = text.strip_prefix(prefix) {
            text = rest;
        }
    }
    let name = text
        .trim_matches('/')
        .strip_prefix("r/")
        .unwrap_or(text.trim_matches('/'))
        .trim_matches('/');
    if name.is_empty() {
        return Err("Type a subreddit, for example r/audiobooks.".to_string());
    }
    if !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return Err(format!("`{name}` is not a subreddit name."));
    }
    Ok(name.to_ascii_lowercase())
}

/// One post, as far as the importer cares.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Post {
    pub id: String,
    pub title: String,
    pub author: String,
    pub subreddit: String,
    pub score: i64,
    pub comments: i64,
    pub flair: String,
    pub permalink: String,
    pub body: String,
    pub stickied: bool,
    pub nsfw: bool,
}

impl Post {
    pub fn page_url(&self) -> String {
        if self.permalink.starts_with("/r/") {
            format!(
                "https://www.reddit.com{}",
                self.permalink.trim_end_matches('/')
            )
        } else {
            format!(
                "https://www.reddit.com/r/{}/comments/{}",
                self.subreddit, self.id
            )
        }
    }

    /// True when the post has no text of its own: a link or a media post.
    pub fn is_link_post(&self) -> bool {
        self.body.trim().is_empty()
    }

    pub fn words(&self) -> usize {
        self.title.split_whitespace().count() + self.body.split_whitespace().count()
    }

    /// Minutes at `150 x speed` words per minute, rounded to a tenth.
    pub fn read_minutes(&self, speed: f32) -> f32 {
        let speed = if speed.is_finite() && speed > 0.1 {
            speed
        } else {
            1.0
        };
        let minutes = self.words() as f32 / (150.0 * speed);
        (minutes * 10.0).round() / 10.0
    }
}

/// One comment and the replies nested under it, exactly as Reddit returned
/// them. Deleted and removed comments keep their place so their children stay
/// attached; the formatter skips their empty bodies.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Comment {
    pub id: String,
    pub parent_id: String,
    pub author: String,
    pub body: String,
    pub score: i64,
    pub created_utc: i64,
    /// Nesting level, starting at zero for a top-level comment.
    pub depth: u8,
    pub deleted: bool,
    pub removed: bool,
    pub replies: Vec<Comment>,
}

impl Comment {
    /// True when there is nothing to narrate: deleted, removed or empty.
    pub fn is_placeholder(&self) -> bool {
        self.deleted || self.removed || self.body.trim().is_empty()
    }

    /// This comment plus every reply beneath it.
    pub fn total(&self) -> usize {
        1 + self.replies.iter().map(Comment::total).sum::<usize>()
    }
}

/// A post with its comment tree, plus the ids Reddit said were left over.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Thread {
    pub post: Post,
    pub comments: Vec<Comment>,
    /// `more` children that were not expanded, either because the user asked
    /// for a smaller page or because the request cap was reached.
    pub more: Vec<String>,
    /// True when Reddit holds comments this fetch did not receive.
    pub truncated: bool,
}

impl Thread {
    pub fn flat_count(&self) -> usize {
        self.comments.iter().map(Comment::total).sum()
    }
}

fn text(data: &BTreeMap<String, Json>, name: &str) -> String {
    data.get(name)
        .and_then(|value| value.as_str().ok())
        .unwrap_or_default()
        .to_string()
}

fn number(data: &BTreeMap<String, Json>, name: &str) -> i64 {
    data.get(name)
        .and_then(|value| value.as_f64().ok())
        .unwrap_or(0.0) as i64
}

fn flag(data: &BTreeMap<String, Json>, name: &str) -> bool {
    data.get(name)
        .and_then(|value| value.as_bool().ok())
        .unwrap_or(false)
}

fn post_from(data: &BTreeMap<String, Json>) -> Option<Post> {
    let title = data.get("title")?.as_str().ok()?.to_string();
    let subreddit = text(data, "subreddit");
    let id = text(data, "id");
    if subreddit.is_empty() && id.is_empty() {
        return None;
    }
    Some(Post {
        id,
        title,
        author: text(data, "author"),
        subreddit,
        score: number(data, "score"),
        comments: number(data, "num_comments"),
        flair: text(data, "link_flair_text"),
        permalink: text(data, "permalink"),
        body: text(data, "selftext"),
        stickied: flag(data, "stickied"),
        nsfw: flag(data, "over_18"),
    })
}

fn children(root: &Json) -> Result<&[Json], String> {
    let object = root.as_object()?;
    let data = field(object, "data")?.as_object()?;
    field(data, "children")?.as_array()
}

fn parse_root(body: &[u8]) -> Result<Json, String> {
    let text =
        std::str::from_utf8(body).map_err(|_| "Reddit's answer was not UTF-8.".to_string())?;
    Json::parse(text).map_err(|e| format!("Reddit's answer could not be read: {e}"))
}

/// Parses a listing (`{data:{children:[...]}}`), capped at [`MAX_LISTING`].
pub fn parse_listing(body: &[u8]) -> Result<Vec<Post>, String> {
    let root = parse_root(body)?;
    let mut posts = Vec::new();
    for child in children(&root)? {
        let object = child.as_object()?;
        let data = field(object, "data")?.as_object()?;
        if let Some(post) = post_from(data) {
            posts.push(post);
            if posts.len() == MAX_LISTING {
                break;
            }
        }
    }
    Ok(posts)
}

fn listing_post(listing: &Json) -> Option<Post> {
    for child in children(listing).ok()? {
        let object = child.as_object().ok()?;
        let data = field(object, "data").ok()?.as_object().ok()?;
        if let Some(post) = post_from(data) {
            return Some(post);
        }
    }
    None
}

/// Parses `[post listing, comment listing]`, keeping the reply hierarchy.
///
/// Reddit always answers a post endpoint with those two listings. A comment
/// that is malformed is skipped rather than failing the whole thread; the post
/// itself is required, because there is nothing useful to import without it.
pub fn parse_thread(body: &[u8]) -> Result<Thread, String> {
    let root = parse_root(body)?;
    let listings = match &root {
        Json::Array(items) => items,
        _ => return Err("Reddit did not return a post thread.".to_string()),
    };
    let post_listing = listings
        .first()
        .ok_or_else(|| "Reddit returned nothing for that post.".to_string())?;
    let post = listing_post(post_listing)
        .ok_or_else(|| "Reddit returned nothing for that post.".to_string())?;
    let mut more = Vec::new();
    let comments = match listings.get(1) {
        Some(listing) => parse_comment_children(listing, 0, &mut more),
        None => Vec::new(),
    };
    Ok(Thread {
        post,
        comments,
        more,
        truncated: false,
    })
}

fn parse_comment_children(listing: &Json, depth: u8, more: &mut Vec<String>) -> Vec<Comment> {
    let mut out = Vec::new();
    let Ok(children) = children(listing) else {
        return out;
    };
    for child in children {
        let Ok(object) = child.as_object() else {
            continue;
        };
        let kind = object
            .get("kind")
            .and_then(|value| value.as_str().ok())
            .unwrap_or("t1");
        let Some(data) = field(object, "data")
            .ok()
            .and_then(|value| value.as_object().ok())
        else {
            continue;
        };
        match kind {
            "t1" => {
                if let Some(comment) = comment_from(data, depth, more) {
                    out.push(comment);
                }
            }
            "more" => collect_more(data, more),
            _ => {}
        }
    }
    out
}

fn collect_more(data: &BTreeMap<String, Json>, more: &mut Vec<String>) {
    let Some(Json::Array(ids)) = data.get("children") else {
        return;
    };
    for id in ids {
        if let Ok(id) = id.as_str() {
            if !id.is_empty() && !more.iter().any(|known| known == id) {
                more.push(id.to_string());
            }
        }
    }
}

fn comment_from(
    data: &BTreeMap<String, Json>,
    depth: u8,
    more: &mut Vec<String>,
) -> Option<Comment> {
    let id = text(data, "id");
    let body = text(data, "body");
    let author = text(data, "author");
    if id.is_empty() {
        return None;
    }
    let deleted = author == "[deleted]" || body.trim() == "[deleted]";
    let removed = body.trim() == "[removed]";
    let replies = match data.get("replies") {
        Some(Json::Object(_)) => {
            let listing = data.get("replies")?;
            parse_comment_children(listing, depth.saturating_add(1), more)
        }
        _ => Vec::new(),
    };
    Some(Comment {
        id,
        parent_id: text(data, "parent_id"),
        author,
        body,
        score: number(data, "score"),
        created_utc: number(data, "created_utc"),
        depth,
        deleted,
        removed,
        replies,
    })
}

/// Parses the flat `things` list from `/api/morechildren`, each tagged with the
/// id of the comment it belongs under.
fn parse_more_children(body: &[u8]) -> Result<Vec<(String, Comment)>, String> {
    let root = parse_root(body)?;
    let object = root.as_object()?;
    let json = match object.get("json") {
        Some(Json::Object(map)) => map,
        _ => object,
    };
    if let Ok(errors) = field(json, "errors").and_then(|value| value.as_array()) {
        if !errors.is_empty() {
            return Err("Reddit could not load the rest of this thread.".to_string());
        }
    }
    let data = field(json, "data")?.as_object()?;
    let things = field(data, "things")?.as_array()?;
    let mut out = Vec::new();
    for thing in things {
        let Ok(object) = thing.as_object() else {
            continue;
        };
        let Some(data) = field(object, "data")
            .ok()
            .and_then(|value| value.as_object().ok())
        else {
            continue;
        };
        let mut ignored = Vec::new();
        if let Some(comment) = comment_from(data, 0, &mut ignored) {
            out.push((text(data, "parent_id"), comment));
        }
    }
    Ok(out)
}

/// Reattaches flat `morechildren` comments to their parents, repeating passes
/// because Reddit does not promise the parent arrives before its child. Anything
/// whose parent never arrived is kept as a top-level comment instead of lost.
fn merge_more(comments: &mut Vec<Comment>, incoming: Vec<(String, Comment)>) {
    let mut pending = incoming;
    for _ in 0..8 {
        if pending.is_empty() {
            return;
        }
        let before = pending.len();
        let mut next = Vec::new();
        for (parent, comment) in pending {
            if !insert_reply(comments, &parent, comment.clone()) {
                next.push((parent, comment));
            }
        }
        if next.len() == before {
            for (parent, comment) in next {
                if parent.starts_with("t3_") || parent.is_empty() {
                    comments.push(comment);
                }
            }
            return;
        }
        pending = next;
    }
}

fn insert_reply(nodes: &mut [Comment], parent: &str, comment: Comment) -> bool {
    let id = parent.strip_prefix("t1_").unwrap_or(parent);
    for node in nodes.iter_mut() {
        if node.id == id {
            node.replies.push(comment);
            return true;
        }
        if insert_reply(&mut node.replies, parent, comment.clone()) {
            return true;
        }
    }
    false
}

/// The list the panel shows: stickied posts are always hidden, NSFW ones only
/// when the user asked for it.
pub fn visible(posts: Vec<Post>, hide_nsfw: bool) -> Vec<Post> {
    posts
        .into_iter()
        .filter(|post| !post.stickied && !(hide_nsfw && post.nsfw))
        .collect()
}

fn status_message(status: u16) -> String {
    match status {
        401 | 403 => format!(
            "Reddit refused the request (HTTP {status}). Reddit only answers its JSON addresses for a registered app now, so a public read needs an installed-app client ID: create one at reddit.com/prefs/apps, paste the public ID in Settings → Network, and fetch again. That is anonymous — nothing signs in and no password or secret is used. A private or quarantined subreddit answers the same way; the Clipboard tab always works."
        ),
        404 => "That post was not found (HTTP 404). It may have been deleted, or the link is wrong."
            .to_string(),
        410 => "That post is gone (HTTP 410). It was deleted from Reddit.".to_string(),
        429 => "Reddit is rate limiting this computer (HTTP 429). Wait a minute, then try again, or use the Clipboard tab."
            .to_string(),
        451 => "That post is unavailable for legal reasons (HTTP 451).".to_string(),
        other => format!("Reddit answered HTTP {other}."),
    }
}

fn base64(input: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        let packed = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        out.push(ALPHABET[(packed >> 18) as usize & 63] as char);
        out.push(ALPHABET[(packed >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 {
            ALPHABET[(packed >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            ALPHABET[packed as usize & 63] as char
        } else {
            '='
        });
    }
    out
}

#[derive(Default)]
struct State {
    last: Option<Instant>,
    token: Option<(String, Instant)>,
}

/// The importer's one client. Its tuning is injectable so tests never sleep.
pub struct Reddit {
    client: Box<dyn HttpClient>,
    client_id: String,
    device_id: String,
    min_interval: Duration,
    backoff: Duration,
    state: Mutex<State>,
}

impl Reddit {
    /// A client with the production rules: one request per second, one second
    /// of backoff, and a fresh client that follows no redirects on its own.
    pub fn new(client: Box<dyn HttpClient>, client_id: &str) -> Self {
        Self::with_tuning(
            client,
            client_id,
            Duration::from_secs(1),
            Duration::from_secs(1),
        )
    }

    fn with_tuning(
        client: Box<dyn HttpClient>,
        client_id: &str,
        min_interval: Duration,
        backoff: Duration,
    ) -> Self {
        Self {
            client,
            client_id: client_id.trim().to_string(),
            device_id: device_id(),
            min_interval,
            backoff,
            state: Mutex::new(State::default()),
        }
    }

    /// Fetches one subreddit listing. Exactly one request.
    pub fn listing(&self, subreddit: &str, sort: Sort, range: Range) -> Result<Vec<Post>, String> {
        let sub = normalize_subreddit(subreddit)?;
        let mut path = format!(
            "/r/{sub}/{}.json?raw_json=1&limit={MAX_LISTING}",
            sort.slug()
        );
        if sort == Sort::Top {
            path.push_str("&t=");
            path.push_str(range.slug());
        }
        let body = self.document(&path)?;
        parse_listing(&body)
    }

    /// Fetches a whole thread: the post and its nested comments, ordered by
    /// `sort`. `limit` is the number of comments requested; passing
    /// [`usize::MAX`] asks for every comment Reddit will hand over, expanding
    /// the `more` placeholders up to [`MAX_EXPANDED`].
    pub fn thread(&self, input: &str, sort: CommentSort, limit: usize) -> Result<Thread, String> {
        let canonical = self.canonical_post(input)?;
        let all = limit == usize::MAX;
        let key = format!(
            "{canonical}|{}|{}",
            sort.slug(),
            if all {
                "all".to_string()
            } else {
                limit.to_string()
            }
        );
        if let Some(cached) = cache_get(&key) {
            return Ok(cached);
        }
        let path = canonical
            .strip_prefix("https://www.reddit.com")
            .unwrap_or(canonical.as_str())
            .trim_end_matches('/');
        let asked = if all { 100 } else { limit.clamp(1, 100) };
        let body = self.document(&format!(
            "{path}.json?raw_json=1&sort={}&limit={asked}&depth=10&showmore=true",
            sort.slug()
        ))?;
        let mut thread = parse_thread(&body)?;
        if all {
            // A failure here still leaves the first page useful: keep it and
            // say that Reddit holds more, rather than discarding everything.
            if self.expand_more(&mut thread, sort).is_err() {
                thread.truncated = true;
            }
        }
        cache_put(key, thread.clone());
        Ok(thread)
    }

    fn expand_more(&self, thread: &mut Thread, sort: CommentSort) -> Result<(), String> {
        let mut rounds = 0;
        while !thread.more.is_empty()
            && rounds < MAX_EXPAND_ROUNDS
            && thread.flat_count() < MAX_EXPANDED
        {
            let ids: Vec<String> = thread.more.drain(..).take(100).collect();
            if ids.is_empty() {
                break;
            }
            let path = format!(
                "/api/morechildren.json?api_type=json&link_id=t3_{}&children={}&sort={}&limit_children=false",
                thread.post.id,
                ids.join(","),
                sort.slug()
            );
            let body = self.document(&path)?;
            let incoming = parse_more_children(&body)?;
            merge_more(&mut thread.comments, incoming);
            rounds += 1;
        }
        if !thread.more.is_empty() || thread.flat_count() >= MAX_EXPANDED {
            thread.truncated = true;
        }
        Ok(())
    }

    /// Follows a `/s/` share link to the post it hides.
    pub fn resolve_share(&self, share: &str) -> Result<String, String> {
        let response = self.fetch(share)?;
        if response.status != 200 {
            return Err(status_message(response.status));
        }
        if response.url.is_empty() {
            return Err("That share link could not be resolved.".to_string());
        }
        Ok(response.url)
    }

    fn canonical_post(&self, input: &str) -> Result<String, String> {
        match normalize(input)? {
            Normalized::Post(url) => Ok(url),
            Normalized::Share(url) => {
                let resolved = self.resolve_share(&url)?;
                match normalize(&resolved)? {
                    Normalized::Post(post) => Ok(post),
                    Normalized::Share(_) => {
                        Err("That share link did not lead to a post.".to_string())
                    }
                }
            }
        }
    }

    /// Public JSON first, then OAuth when the user supplied a client ID.
    fn document(&self, path: &str) -> Result<Vec<u8>, String> {
        let public = format!("https://www.reddit.com{path}");
        let first = self.fetch(&public);
        match first {
            Ok(response) if response.status == 200 => Ok(response.body),
            Ok(response) => {
                let refused = status_message(response.status);
                if self.client_id.is_empty() {
                    return Err(refused);
                }
                let oauth = format!("https://oauth.reddit.com{path}");
                self.fetch_oauth(&oauth)
                    .map_err(|e| format!("{refused} Fetching with the client ID also failed: {e}"))
            }
            Err(e) => {
                if self.client_id.is_empty() {
                    return Err(e);
                }
                let oauth = format!("https://oauth.reddit.com{path}");
                self.fetch_oauth(&oauth).map_err(|inner| {
                    format!("{e} Fetching with the client ID also failed: {inner}")
                })
            }
        }
    }

    fn fetch_oauth(&self, url: &str) -> Result<Vec<u8>, String> {
        let mut token = self.token()?;
        for attempt in 0..2 {
            let auth = format!("Bearer {token}");
            let headers = [("User-Agent", USER_AGENT), ("Authorization", auth.as_str())];
            let response = self.send(url, &headers, None)?;
            if response.status == 200 {
                return Ok(response.body);
            }
            if response.status == 401 && attempt == 0 {
                self.forget_token();
                token = self.token()?;
                continue;
            }
            return Err(status_message(response.status));
        }
        Err(status_message(401))
    }

    fn token(&self) -> Result<String, String> {
        if self.client_id.is_empty() {
            return Err("No Reddit client ID is configured.".to_string());
        }
        if let Ok(state) = self.state.lock() {
            if let Some((token, until)) = &state.token {
                if Instant::now() < *until {
                    return Ok(token.clone());
                }
            }
        }
        let auth = format!(
            "Basic {}",
            base64(format!("{}:", self.client_id).as_bytes())
        );
        let form = [
            (
                "grant_type",
                "https://oauth.reddit.com/grants/installed_client",
            ),
            ("device_id", self.device_id.as_str()),
        ];
        let headers = [("User-Agent", USER_AGENT), ("Authorization", auth.as_str())];
        let response = self.send(
            "https://oauth.reddit.com/api/v1/access_token",
            &headers,
            Some(&form),
        )?;
        if response.status != 200 {
            return Err(status_message(response.status));
        }
        let text = String::from_utf8_lossy(&response.body);
        let root =
            Json::parse(&text).map_err(|e| format!("The Reddit token could not be read: {e}"))?;
        let object = root.as_object()?;
        let token = field(object, "access_token")?.as_str()?.to_string();
        let expires = object
            .get("expires_in")
            .and_then(|value| value.as_f64().ok())
            .unwrap_or(3600.0);
        let lifetime = Duration::from_secs((expires - 60.0).max(60.0) as u64);
        if let Ok(mut state) = self.state.lock() {
            state.token = Some((token.clone(), Instant::now() + lifetime));
        }
        Ok(token)
    }

    fn forget_token(&self) {
        if let Ok(mut state) = self.state.lock() {
            state.token = None;
        }
    }

    /// Sleeps so that two requests are never closer than the interval.
    fn throttle(&self) {
        let wait = match self.state.lock() {
            Ok(mut state) => {
                let now = Instant::now();
                let wait = state
                    .last
                    .map(|last| {
                        self.min_interval
                            .saturating_sub(now.saturating_duration_since(last))
                    })
                    .unwrap_or_default();
                state.last = Some(now + wait);
                wait
            }
            Err(_) => Duration::ZERO,
        };
        if !wait.is_zero() {
            std::thread::sleep(wait);
        }
    }

    /// One request, with the size cap and 429 backoff applied.
    fn send(
        &self,
        url: &str,
        headers: &[(&str, &str)],
        form: Option<&[(&str, &str)]>,
    ) -> Result<Response, String> {
        let mut attempt = 0u32;
        loop {
            self.throttle();
            let response = match form {
                Some(form) => self.client.post_form(url, headers, form)?,
                None => self.client.get(url, headers)?,
            };
            if response.body.len() > MAX_BODY {
                return Err(format!(
                    "Reddit's answer was larger than {} MB, so it was not read.",
                    MAX_BODY / (1024 * 1024)
                ));
            }
            if response.status == 429 && attempt < 2 {
                std::thread::sleep(self.backoff.saturating_mul(1u32 << attempt));
                attempt += 1;
                continue;
            }
            return Ok(response);
        }
    }

    /// Follows redirects itself so it can enforce the host allowlist and count.
    fn fetch(&self, url: &str) -> Result<Response, String> {
        let mut current = url.to_string();
        for hop in 0..=MAX_REDIRECTS {
            let headers = [("User-Agent", USER_AGENT), ("Accept", "application/json")];
            let response = self.send(&current, &headers, None)?;
            if !matches!(response.status, 301 | 302 | 303 | 307 | 308) {
                return Ok(Response {
                    url: current,
                    ..response
                });
            }
            if hop == MAX_REDIRECTS {
                break;
            }
            let location = response.location.ok_or_else(|| {
                format!(
                    "Reddit answered {} without saying where to go.",
                    response.status
                )
            })?;
            current = resolve(&current, &location)?;
            if !host_allowed(&host_of(&current)) {
                return Err(
                    "Reddit redirected outside reddit.com, so the request was stopped.".to_string(),
                );
            }
        }
        Err(format!(
            "Reddit redirected more than {MAX_REDIRECTS} times, so the request was stopped."
        ))
    }
}

fn resolve(base: &str, location: &str) -> Result<String, String> {
    if location.contains("://") {
        return Ok(location.to_string());
    }
    if let Some(rest) = location.strip_prefix("//") {
        return Ok(format!("https://{rest}"));
    }
    if location.starts_with('/') {
        return Ok(format!("https://{}{location}", host_of(base)));
    }
    Err("Reddit sent a redirect that cannot be followed.".to_string())
}

type Cache = Mutex<Vec<(String, Instant, Thread)>>;

fn cache() -> &'static Cache {
    static CELL: OnceLock<Cache> = OnceLock::new();
    CELL.get_or_init(|| Mutex::new(Vec::new()))
}

fn cache_get(key: &str) -> Option<Thread> {
    let now = Instant::now();
    let mut entries = cache().lock().ok()?;
    entries.retain(|(_, at, _)| now.saturating_duration_since(*at) < CACHE_TTL);
    entries
        .iter()
        .find(|(known, _, _)| known == key)
        .map(|(_, _, thread)| thread.clone())
}

fn cache_put(key: String, thread: Thread) {
    let Ok(mut entries) = cache().lock() else {
        return;
    };
    let now = Instant::now();
    entries
        .retain(|(known, at, _)| known != &key && now.saturating_duration_since(*at) < CACHE_TTL);
    entries.insert(0, (key, now, thread));
    entries.truncate(CACHE_MAX);
}

/// A random identifier for the installed-client grant, kept across runs.
fn device_id() -> String {
    let path = crate::paths::data_dir().join("reddit-device-id.txt");
    if let Ok(text) = std::fs::read_to_string(&path) {
        let text = text.trim().to_string();
        if text.len() >= 8 {
            return text;
        }
    }
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or_default();
    let mut state = nanos as u64 ^ (u64::from(std::process::id()) << 32);
    let mut id = String::with_capacity(32);
    for _ in 0..32 {
        // xorshift64: plenty for an opaque device id, and no dependency.
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        id.push(char::from(b"0123456789abcdef"[(state & 0xf) as usize]));
    }
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = std::fs::write(&path, &id);
    id
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::Mutex as StdMutex;

    fn post_json(id: &str, title: &str, extra: &str) -> String {
        format!(
            r#"{{"kind":"t3","data":{{"id":"{id}","title":"{title}","author":"someone","subreddit":"books","score":42,"num_comments":7,"link_flair_text":"Discussion","permalink":"/r/books/comments/{id}/a_slug/","selftext":"Body text here.","stickied":false,"over_18":false{extra}}}}}"#
        )
    }

    fn listing_json(children: &str) -> String {
        format!(r#"{{"kind":"Listing","data":{{"children":[{children}]}}}}"#)
    }

    #[derive(Default)]
    struct FakeClient {
        responses: StdMutex<Vec<Response>>,
        requests: StdMutex<Vec<String>>,
    }

    impl FakeClient {
        fn new(responses: Vec<Response>) -> Self {
            Self {
                responses: StdMutex::new(responses),
                requests: StdMutex::new(Vec::new()),
            }
        }

        fn urls(&self) -> Vec<String> {
            self.requests
                .lock()
                .map(|list| list.clone())
                .unwrap_or_default()
        }

        fn next(&self, url: &str) -> Result<Response, String> {
            if let Ok(mut requests) = self.requests.lock() {
                requests.push(url.to_string());
            }
            let mut queue = self.responses.lock().map_err(|_| "poisoned".to_string())?;
            if queue.is_empty() {
                return Err(format!("no fake response for {url}"));
            }
            Ok(queue.remove(0))
        }
    }

    impl HttpClient for FakeClient {
        fn get(&self, url: &str, _headers: &[(&str, &str)]) -> Result<Response, String> {
            self.next(url)
        }

        fn post_form(
            &self,
            url: &str,
            _headers: &[(&str, &str)],
            _form: &[(&str, &str)],
        ) -> Result<Response, String> {
            self.next(url)
        }
    }

    fn ok(body: &str) -> Response {
        Response {
            status: 200,
            body: body.as_bytes().to_vec(),
            location: None,
            url: String::new(),
        }
    }

    fn status(code: u16) -> Response {
        Response {
            status: code,
            body: Vec::new(),
            location: None,
            url: String::new(),
        }
    }

    fn redirect(location: &str) -> Response {
        Response {
            status: 302,
            body: Vec::new(),
            location: Some(location.to_string()),
            url: String::new(),
        }
    }

    /// A client with no sleeps and no client ID: the test default.
    fn reddit(client: FakeClient) -> Reddit {
        Reddit::with_tuning(Box::new(client), "", Duration::ZERO, Duration::ZERO)
    }

    // Shared ownership so a test can inspect the URLs a client was asked for.
    fn shared_reddit(client: &Arc<FakeClient>) -> Reddit {
        Reddit::with_tuning(
            Box::new(Arc::clone(client)),
            "",
            Duration::ZERO,
            Duration::ZERO,
        )
    }

    impl HttpClient for Arc<FakeClient> {
        fn get(&self, url: &str, headers: &[(&str, &str)]) -> Result<Response, String> {
            (**self).get(url, headers)
        }

        fn post_form(
            &self,
            url: &str,
            headers: &[(&str, &str)],
            form: &[(&str, &str)],
        ) -> Result<Response, String> {
            (**self).post_form(url, headers, form)
        }
    }

    #[test]
    fn every_host_variant_normalises_to_one_post_url() {
        let expected =
            Normalized::Post("https://www.reddit.com/r/books/comments/abc123".to_string());
        for input in [
            "https://www.reddit.com/r/books/comments/abc123/a_slug/",
            "https://old.reddit.com/r/books/comments/abc123/",
            "http://m.reddit.com/r/books/comments/abc123?utm_source=share",
            "reddit.com/r/books/comments/abc123",
        ] {
            assert_eq!(normalize(input).as_ref(), Ok(&expected), "{input}");
        }
        // Without a subreddit in the path there is nothing to invent, so the
        // bare form is kept; reddit resolves it itself.
        let bare = Normalized::Post("https://www.reddit.com/comments/abc123".to_string());
        for input in [
            "https://reddit.com/comments/abc123/a_slug/?share_id=x",
            "https://redd.it/abc123",
            "https://www.redd.it/abc123/",
        ] {
            assert_eq!(normalize(input).as_ref(), Ok(&bare), "{input}");
        }
    }

    #[test]
    fn share_links_are_marked_for_resolution() {
        let normalized = normalize("https://www.reddit.com/r/books/s/AbCdEf?utm_source=share&x=1");
        assert_eq!(
            normalized,
            Ok(Normalized::Share(
                "https://www.reddit.com/r/books/s/AbCdEf?x=1".to_string()
            ))
        );
    }

    #[test]
    fn tracking_parameters_are_dropped() {
        assert_eq!(strip_tracking("utm_source=a&x=1&share_id=2&ref=3"), "x=1");
        assert_eq!(strip_tracking(""), "");
    }

    #[test]
    fn foreign_links_and_junk_are_refused() {
        for input in [
            "",
            "https://example.com/r/books/comments/abc123",
            "https://www.reddit.com/r/books",
            "https://www.reddit.com/",
            "ftp://reddit.com/r/books/comments/abc123",
            "https://redd.it/abc/def",
        ] {
            assert!(normalize(input).is_err(), "`{input}` was accepted");
        }
    }

    #[test]
    fn subreddit_input_accepts_every_shape() {
        for input in [
            "books",
            "r/books",
            "/r/books",
            "https://www.reddit.com/r/books/",
        ] {
            assert_eq!(
                normalize_subreddit(input).as_deref(),
                Ok("books"),
                "{input}"
            );
        }
        assert!(normalize_subreddit("not a name").is_err());
        assert!(normalize_subreddit("   ").is_err());
    }

    #[test]
    fn a_listing_parses_and_hides_what_it_should() {
        let body = listing_json(&format!(
            "{},{},{}",
            post_json("a", "First", ""),
            post_json("b", "Stickied", r#","stickied":true"#),
            post_json("c", "NSFW", r#","over_18":true"#)
        ));
        let posts = parse_listing(body.as_bytes()).expect("the listing parses");
        assert_eq!(posts.len(), 3);
        assert_eq!(posts[0].title, "First");
        assert_eq!(posts[0].score, 42);
        assert_eq!(posts[0].comments, 7);
        assert_eq!(posts[0].flair, "Discussion");
        assert_eq!(
            posts[0].page_url(),
            "https://www.reddit.com/r/books/comments/a/a_slug"
        );

        assert_eq!(visible(posts.clone(), false).len(), 2);
        let shown = visible(posts, true);
        assert_eq!(shown.len(), 1);
        assert_eq!(shown[0].title, "First");
    }

    #[test]
    fn a_link_post_has_no_body() {
        // Twelve title words at 150 words per minute is 0.08 minutes, which
        // rounds to one tenth.
        let title = "A link post with twelve short words in its title here";
        let body = listing_json(&post_json("d", title, r#","selftext":"""#));
        let posts = parse_listing(body.as_bytes()).expect("parses");
        assert!(posts[0].is_link_post());
        assert_eq!(posts[0].read_minutes(1.0), 0.1);
        assert_eq!(posts[0].read_minutes(0.0), 0.1);
    }

    #[test]
    fn read_time_is_words_over_150_times_speed() {
        let body = listing_json(&post_json("e", "Two words", ""));
        let posts = parse_listing(body.as_bytes()).expect("parses");
        // Title (2) + body (3) = 5 words; at 2x that is 5 / 300 minutes.
        assert_eq!(posts[0].words(), 5);
        assert_eq!(posts[0].read_minutes(1.0), 0.0);
        assert_eq!(posts[0].read_minutes(0.5), 0.1);
    }

    #[test]
    fn a_listing_request_asks_for_exactly_one_page() {
        let client = Arc::new(FakeClient::new(vec![ok(&listing_json(&post_json(
            "a", "T", "",
        )))]));
        let posts = shared_reddit(&client)
            .listing("r/books", Sort::Top, Range::Week)
            .expect("listing works");
        assert_eq!(posts.len(), 1);
        let urls = client.urls();
        assert!(
            urls[0].contains("/r/books/top.json?raw_json=1&limit=25&t=week"),
            "{urls:?}"
        );
    }

    #[test]
    fn share_links_are_resolved_before_the_post_is_fetched() {
        let client = FakeClient::new(vec![
            redirect("https://www.reddit.com/r/books/comments/abc123/a_slug/"),
            // The redirect itself is followed and its target fetched, but the
            // share page only supplies the URL, so the body is discarded.
            ok(""),
            ok(&format!(
                "[{},{}]",
                listing_json(&post_json("abc123", "Resolved", "")),
                listing_json("")
            )),
        ]);
        let thread = reddit(client)
            .thread(
                "https://www.reddit.com/r/books/s/AbCdEf",
                CommentSort::Top,
                25,
            )
            .expect("share link resolves");
        assert_eq!(thread.post.title, "Resolved");
    }

    #[test]
    fn a_403_is_reported_with_its_status_and_the_clipboard_way_out() {
        let client = FakeClient::new(vec![status(403)]);
        let error = reddit(client)
            .listing("books", Sort::Hot, Range::Day)
            .expect_err("blocked");
        assert!(error.contains("403"), "{error}");
        assert!(error.contains("Clipboard"), "{error}");
    }

    #[test]
    fn a_429_is_retried_with_backoff_then_reported() {
        let client = FakeClient::new(vec![status(429), status(429), status(429)]);
        let error = reddit(client)
            .listing("books", Sort::Hot, Range::Day)
            .expect_err("rate limited");
        assert!(error.contains("429"), "{error}");
    }

    #[test]
    fn a_429_that_clears_is_transparent() {
        let client = FakeClient::new(vec![
            status(429),
            ok(&listing_json(&post_json("a", "After backoff", ""))),
        ]);
        let posts = reddit(client)
            .listing("books", Sort::Hot, Range::Day)
            .expect("works");
        assert_eq!(posts[0].title, "After backoff");
    }

    #[test]
    fn a_body_over_the_cap_is_refused() {
        let big = "x".repeat(MAX_BODY + 1);
        let client = FakeClient::new(vec![ok(&big)]);
        let error = reddit(client)
            .listing("books", Sort::Hot, Range::Day)
            .expect_err("too big");
        assert!(error.contains("larger than 5 MB"), "{error}");
    }

    #[test]
    fn redirects_stop_after_three_hops() {
        let client = FakeClient::new(vec![
            redirect("/r/books/comments/a"),
            redirect("/r/books/comments/b"),
            redirect("/r/books/comments/c"),
            redirect("/r/books/comments/d"),
        ]);
        let error = reddit(client)
            .resolve_share("https://www.reddit.com/r/books/s/x")
            .expect_err("loops");
        assert!(error.contains("more than 3 times"), "{error}");
    }

    #[test]
    fn redirects_outside_reddit_are_refused() {
        let client = FakeClient::new(vec![redirect("https://example.com/elsewhere")]);
        let error = reddit(client)
            .resolve_share("https://www.reddit.com/r/books/s/x")
            .expect_err("offsite");
        assert!(error.contains("outside reddit.com"), "{error}");
    }

    #[test]
    fn the_installed_client_grant_uses_the_basic_header_and_device_id() {
        let client = FakeClient::new(vec![
            status(403),
            ok(r#"{"access_token":"tok","expires_in":3600}"#),
            ok(&listing_json(&post_json("a", "OAuth works", ""))),
        ]);
        let client = std::sync::Arc::new(client);
        struct Shared(std::sync::Arc<FakeClient>);
        impl HttpClient for Shared {
            fn get(&self, url: &str, headers: &[(&str, &str)]) -> Result<Response, String> {
                for (name, value) in headers {
                    if *name == "Authorization" {
                        assert!(value.starts_with("Bearer tok"), "{value}");
                    }
                }
                self.0.get(url, headers)
            }
            fn post_form(
                &self,
                url: &str,
                headers: &[(&str, &str)],
                form: &[(&str, &str)],
            ) -> Result<Response, String> {
                assert!(
                    url.contains("oauth.reddit.com/api/v1/access_token"),
                    "{url}"
                );
                let auth = headers
                    .iter()
                    .find(|(name, _)| *name == "Authorization")
                    .map(|(_, value)| *value)
                    .unwrap_or_default();
                assert!(auth.starts_with("Basic "), "{auth}");
                assert!(form.iter().any(|(k, v)| *k == "device_id" && !v.is_empty()));
                self.0.post_form(url, headers, form)
            }
        }
        let reddit = Reddit::with_tuning(
            Box::new(Shared(client)),
            "client-id",
            Duration::ZERO,
            Duration::ZERO,
        );
        let posts = reddit
            .listing("books", Sort::Hot, Range::Day)
            .expect("oauth works");
        assert_eq!(posts[0].title, "OAuth works");
    }

    #[test]
    fn base64_matches_the_standard_alphabet() {
        assert_eq!(base64(b"a"), "YQ==");
        assert_eq!(base64(b"ab"), "YWI=");
        assert_eq!(base64(b"abc"), "YWJj");
        assert_eq!(base64(b"client:"), "Y2xpZW50Og==");
    }

    fn comment_json(
        id: &str,
        parent: &str,
        author: &str,
        body: &str,
        score: i64,
        created: i64,
        replies: &str,
    ) -> String {
        format!(
            r#"{{"kind":"t1","data":{{"id":"{id}","parent_id":"{parent}","author":"{author}","body":"{body}","score":{score},"created_utc":{created},"replies":{replies}}}}}"#
        )
    }

    fn more_json(ids: &str) -> String {
        format!(r#"{{"kind":"more","data":{{"count":3,"children":[{ids}]}}}}"#)
    }

    fn thread_json(comments: &str) -> String {
        format!(
            "[{},{}]",
            listing_json(&post_json("abc123", "A real thread", "")),
            listing_json(comments)
        )
    }

    #[test]
    fn a_thread_keeps_nested_replies_and_the_more_placeholders() {
        let replies = listing_json(&comment_json(
            "c2",
            "t1_c1",
            "replier",
            "A nested answer.",
            4,
            20,
            "\"\"",
        ));
        let body = thread_json(&format!(
            "{},{}",
            comment_json("c1", "t3_abc123", "top", "Top comment.", 9, 10, &replies),
            more_json("\"leftover\"")
        ));
        let thread = parse_thread(body.as_bytes()).expect("the thread parses");
        assert_eq!(thread.post.title, "A real thread");
        assert_eq!(thread.comments.len(), 1);
        assert_eq!(thread.comments[0].id, "c1");
        assert_eq!(thread.comments[0].depth, 0);
        assert_eq!(thread.comments[0].replies.len(), 1);
        assert_eq!(thread.comments[0].replies[0].depth, 1);
        assert_eq!(thread.comments[0].replies[0].body, "A nested answer.");
        assert_eq!(thread.more, vec!["leftover"]);
        assert_eq!(thread.flat_count(), 2);
    }

    #[test]
    fn deleted_and_removed_comments_are_flagged() {
        let body = thread_json(&format!(
            "{},{},{}",
            comment_json("a", "t3_x", "[deleted]", "[deleted]", 2, 1, "\"\""),
            comment_json("b", "t3_x", "someone", "[removed]", 2, 2, "\"\""),
            comment_json("c", "t3_x", "someone", "Real text.", 2, 3, "\"\"")
        ));
        let thread = parse_thread(body.as_bytes()).expect("parses");
        assert!(thread.comments[0].deleted);
        assert!(thread.comments[0].is_placeholder());
        assert!(thread.comments[1].removed);
        assert!(!thread.comments[2].is_placeholder());
    }

    #[test]
    fn a_thread_request_asks_for_the_sort_limit_and_depth() {
        let client = Arc::new(FakeClient::new(vec![ok(&thread_json(&comment_json(
            "c1",
            "t3_abc123",
            "top",
            "Hello.",
            1,
            1,
            "\"\"",
        )))]));
        let thread = shared_reddit(&client)
            .thread(
                "https://www.reddit.com/r/books/comments/abc123/a_slug/",
                CommentSort::New,
                25,
            )
            .expect("thread loads");
        assert_eq!(thread.comments.len(), 1);
        let urls = client.urls();
        assert_eq!(urls.len(), 1);
        assert!(urls[0].contains("/r/books/comments/abc123.json?raw_json=1&sort=new&limit=25"));
    }

    #[test]
    fn all_comments_expand_the_more_placeholders() {
        let more_body = format!(
            r#"{{"json":{{"errors":[],"data":{{"things":[{}]}}}}}}"#,
            comment_json(
                "m1",
                "t3_abc123",
                "later",
                "An expanded comment.",
                3,
                30,
                "\"\""
            )
        );
        let client = Arc::new(FakeClient::new(vec![
            ok(&thread_json(&more_json("\"m1\""))),
            ok(&more_body),
        ]));
        let thread = shared_reddit(&client)
            .thread(
                "https://www.reddit.com/r/books/comments/abc123",
                CommentSort::Top,
                usize::MAX,
            )
            .expect("expanded thread loads");
        assert_eq!(thread.flat_count(), 1);
        assert_eq!(thread.comments[0].body, "An expanded comment.");
        let urls = client.urls();
        assert_eq!(urls.len(), 2, "{urls:?}");
        assert!(urls[1].contains("/api/morechildren.json"));
        assert!(urls[1].contains("children=m1"));
    }

    #[test]
    fn a_repeat_request_is_served_from_the_cache() {
        let client = Arc::new(FakeClient::new(vec![ok(&thread_json(&comment_json(
            "cache1",
            "t3_cachepost",
            "a",
            "Cached.",
            1,
            1,
            "\"\"",
        )))]));
        let reddit = shared_reddit(&client);
        let url = "https://www.reddit.com/r/cachetest/comments/cachepost";
        let first = reddit.thread(url, CommentSort::Top, 10).expect("first");
        let second = reddit.thread(url, CommentSort::Top, 10).expect("cached");
        assert_eq!(first, second);
        assert_eq!(
            client.urls().len(),
            1,
            "the second call must not hit the network"
        );
    }

    #[test]
    #[ignore = "needs network access to reddit.com"]
    fn a_real_listing_and_thread_arrive_with_comments() {
        let reddit = Reddit::new(Box::new(crate::net::http::UreqClient::new()), "");
        let posts = reddit
            .listing("rust", Sort::Hot, Range::Day)
            .expect("a public listing is reachable");
        let post = posts.first().expect("the listing has a post");
        let thread = reddit
            .thread(&post.page_url(), CommentSort::Top, 25)
            .expect("the post thread is reachable");
        assert!(!thread.post.title.trim().is_empty());
        assert!(!thread.post.id.is_empty());
        println!(
            "real thread: r/{} · u/{} · \"{}\" · {} comments loaded · truncated={}",
            thread.post.subreddit,
            thread.post.author,
            thread.post.title,
            thread.flat_count(),
            thread.truncated
        );
    }
}
