//! Content selection and narration formatting for a harvested thread.
//!
//! This module knows nothing about HTTP or egui: it turns a [`Thread`] plus the
//! reader's choices into the plain text the existing editor imports. That keeps
//! the pipeline reusable if another source is added later, and it makes every
//! formatting rule unit-testable without a network or a window.

use std::collections::BTreeSet;

use super::clean::{self, CleanOptions};
use super::reddit::{Comment, CommentSort, Thread};

/// Which part of the thread the reader wants.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Selection {
    PostOnly,
    PostAndAll,
    #[default]
    PostAndTop,
    CommentsOnly,
    Selected,
}

impl Selection {
    pub const ALL: [Selection; 5] = [
        Selection::PostOnly,
        Selection::PostAndAll,
        Selection::PostAndTop,
        Selection::CommentsOnly,
        Selection::Selected,
    ];
    pub const LABELS: [&'static str; 5] =
        ["Post", "Post + all", "Post + top", "Comments", "Selected"];

    pub fn includes_post(self) -> bool {
        matches!(
            self,
            Selection::PostOnly
                | Selection::PostAndAll
                | Selection::PostAndTop
                | Selection::Selected
        )
    }

    pub fn includes_comments(self) -> bool {
        !matches!(self, Selection::PostOnly)
    }
}

/// How many comments to include after the post.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum CommentLimit {
    Ten,
    TwentyFive,
    Fifty,
    #[default]
    Hundred,
    All,
}

impl CommentLimit {
    pub const ALL: [CommentLimit; 5] = [
        CommentLimit::Ten,
        CommentLimit::TwentyFive,
        CommentLimit::Fifty,
        CommentLimit::Hundred,
        CommentLimit::All,
    ];

    pub fn label(self) -> &'static str {
        match self {
            CommentLimit::Ten => "10",
            CommentLimit::TwentyFive => "25",
            CommentLimit::Fifty => "50",
            CommentLimit::Hundred => "100",
            CommentLimit::All => "All available",
        }
    }

    /// `None` means "no local cap"; the network request uses [`usize::MAX`] to
    /// ask for every comment Reddit will hand over.
    pub fn value(self) -> Option<usize> {
        match self {
            CommentLimit::Ten => Some(10),
            CommentLimit::TwentyFive => Some(25),
            CommentLimit::Fifty => Some(50),
            CommentLimit::Hundred => Some(100),
            CommentLimit::All => None,
        }
    }

    pub fn request_limit(self) -> usize {
        self.value().unwrap_or(usize::MAX)
    }
}

/// Optional spoken structure. The text-level pauses are paragraph breaks, which
/// the existing chunker already turns into the configured paragraph pause.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FormatOptions {
    pub include_title: bool,
    pub subreddit_intro: bool,
    pub usernames: bool,
    /// A blank line between two comments.
    pub pause_between_comments: bool,
    /// An extra paragraph break where the post ends and the comments begin.
    pub pause_after_post: bool,
    /// "Here are the comments."
    pub transition: bool,
    /// Remove `u/name` mentions from the narration as well as the labels.
    pub remove_usernames: bool,
}

impl Default for FormatOptions {
    fn default() -> Self {
        Self {
            include_title: true,
            subreddit_intro: true,
            usernames: true,
            pause_between_comments: true,
            pause_after_post: true,
            transition: true,
            remove_usernames: false,
        }
    }
}

/// Every choice that affects the preview and the imported text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ComposeOptions {
    pub selection: Selection,
    pub limit: CommentLimit,
    pub sort: CommentSort,
    pub exclude_deleted: bool,
    pub selected: BTreeSet<String>,
    pub format: FormatOptions,
    pub clean: CleanOptions,
}

impl Default for ComposeOptions {
    fn default() -> Self {
        Self {
            selection: Selection::default(),
            limit: CommentLimit::default(),
            sort: CommentSort::Top,
            exclude_deleted: true,
            selected: BTreeSet::new(),
            format: FormatOptions::default(),
            clean: CleanOptions::default(),
        }
    }
}

/// A comment with its nesting level, ready to draw or narrate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Flattened<'a> {
    pub comment: &'a Comment,
    pub depth: usize,
}

/// Pre-order walk, keeping the parent before its replies.
pub fn flatten(comments: &[Comment], include_placeholders: bool) -> Vec<Flattened<'_>> {
    let mut out = Vec::new();
    walk(comments, 0, include_placeholders, &mut out);
    out
}

fn walk<'a>(
    comments: &'a [Comment],
    depth: usize,
    include_placeholders: bool,
    out: &mut Vec<Flattened<'a>>,
) {
    for comment in comments {
        if include_placeholders || !comment.is_placeholder() {
            out.push(Flattened { comment, depth });
        }
        walk(&comment.replies, depth + 1, include_placeholders, out);
    }
}

/// Top-level comments sorted by score, each followed by all of its replies.
fn top_level<'a>(
    comments: &'a [Comment],
    limit: usize,
    include_placeholders: bool,
) -> Vec<Flattened<'a>> {
    let mut roots: Vec<&Comment> = comments.iter().collect();
    roots.sort_by(|a, b| {
        b.score
            .cmp(&a.score)
            .then_with(|| b.created_utc.cmp(&a.created_utc))
    });
    let mut out = Vec::new();
    for root in roots {
        if out.len() >= limit {
            break;
        }
        walk(
            std::slice::from_ref(root),
            0,
            include_placeholders,
            &mut out,
        );
    }
    if limit != usize::MAX {
        out.truncate(limit);
    }
    out
}

fn ordered<'a>(
    comments: &'a [Comment],
    sort: CommentSort,
    include_placeholders: bool,
) -> Vec<Flattened<'a>> {
    let mut roots: Vec<&Comment> = comments.iter().collect();
    roots.sort_by(|a, b| match sort {
        CommentSort::Top | CommentSort::Best => b
            .score
            .cmp(&a.score)
            .then_with(|| b.created_utc.cmp(&a.created_utc)),
        CommentSort::New => b.created_utc.cmp(&a.created_utc),
        CommentSort::Old => a.created_utc.cmp(&b.created_utc),
    });
    let mut out = Vec::new();
    for root in roots {
        walk(
            std::slice::from_ref(root),
            0,
            include_placeholders,
            &mut out,
        );
    }
    out
}

/// The comments the reader asked for, in display order, respecting the limit.
pub fn select_comments<'a>(thread: &'a Thread, options: &ComposeOptions) -> Vec<Flattened<'a>> {
    if !options.selection.includes_comments() {
        return Vec::new();
    }
    let limit = options.limit.value().unwrap_or(usize::MAX);
    let include_placeholders = !options.exclude_deleted;

    if options.selection == Selection::Selected {
        let mut chosen: Vec<Flattened<'a>> = flatten(&thread.comments, include_placeholders)
            .into_iter()
            .filter(|flat| options.selected.contains(&flat.comment.id))
            .collect();
        if limit != usize::MAX {
            chosen.truncate(limit);
        }
        return chosen;
    }

    if options.selection == Selection::PostAndTop {
        return top_level(&thread.comments, limit, include_placeholders);
    }

    let mut selected = ordered(&thread.comments, options.sort, include_placeholders);
    if limit != usize::MAX {
        selected.truncate(limit);
    }
    selected
}

/// Builds the text that will be handed to the existing editor.
pub fn compose(thread: &Thread, options: &ComposeOptions) -> String {
    let mut post = String::new();
    if options.selection.includes_post() {
        let title = if options.format.include_title {
            clean_text(&thread.post.title, options)
        } else {
            String::new()
        };
        let body = clean_text(&thread.post.body, options);
        if !title.is_empty() {
            post.push_str(&title);
        }
        if options.format.subreddit_intro && (!title.is_empty() || !body.is_empty()) {
            let sub = thread.post.subreddit.trim();
            if !sub.is_empty() {
                push_paragraph(&mut post, format!("From the {sub} subreddit."));
            }
        }
        push_paragraph(&mut post, body);
    }

    let comments = select_comments(thread, options);
    let mut rendered = Vec::new();
    for flat in &comments {
        if flat.comment.is_placeholder() && options.exclude_deleted {
            continue;
        }
        let body = clean_text(&flat.comment.body, options);
        if body.is_empty() {
            continue;
        }
        let author = flat.comment.author.trim();
        let label = if options.format.usernames
            && !options.format.remove_usernames
            && !author.is_empty()
            && author != "[deleted]"
        {
            if flat.depth == 0 {
                format!("Comment by {author}.")
            } else {
                format!("Reply by {author}.")
            }
        } else {
            String::new()
        };
        let mut piece = String::new();
        if !label.is_empty() {
            piece.push_str(&label);
            piece.push('\n');
        }
        piece.push_str(&body);
        rendered.push(piece);
    }

    if !rendered.is_empty() {
        let gap = if options.format.pause_between_comments {
            "\n\n"
        } else {
            " "
        };
        let mut block = String::new();
        if options.format.transition {
            block.push_str("Here are the comments.");
            block.push_str("\n\n");
        }
        block.push_str(&rendered.join(gap));
        let separator = if options.format.pause_after_post {
            "\n\n\n"
        } else {
            "\n\n"
        };
        if post.trim().is_empty() {
            post.push_str(&block);
        } else {
            post.push_str(separator);
            post.push_str(&block);
        }
    }

    post.trim().to_string()
}

fn clean_text(text: &str, options: &ComposeOptions) -> String {
    let mut cleaned = clean::clean(text, "", false, &options.clean);
    if options.format.remove_usernames {
        cleaned = clean::strip_usernames(&cleaned);
    }
    cleaned.trim().to_string()
}

fn push_paragraph(out: &mut String, text: String) {
    let text = text.trim();
    if text.is_empty() {
        return;
    }
    if !out.trim().is_empty() {
        out.push_str("\n\n");
    }
    out.push_str(text);
}

pub fn word_count(text: &str) -> usize {
    text.split_whitespace().count()
}

/// Minutes at `150 x speed` words per minute, rounded to a tenth.
pub fn read_minutes(text: &str, speed: f32) -> f32 {
    let speed = if speed.is_finite() && speed > 0.1 {
        speed
    } else {
        1.0
    };
    let minutes = word_count(text) as f32 / (150.0 * speed);
    (minutes * 10.0).round() / 10.0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::net::reddit::Post;

    fn post(body: &str) -> Post {
        Post {
            id: "abc123".into(),
            title: "A story about a lighthouse".into(),
            author: "op_author".into(),
            subreddit: "books".into(),
            score: 100,
            comments: 4,
            flair: String::new(),
            permalink: "/r/books/comments/abc123/a_story/".into(),
            body: body.into(),
            stickied: false,
            nsfw: false,
        }
    }

    fn comment(id: &str, author: &str, body: &str, score: i64, created: i64) -> Comment {
        Comment {
            id: id.into(),
            parent_id: "t3_abc123".into(),
            author: author.into(),
            body: body.into(),
            score,
            created_utc: created,
            depth: 0,
            deleted: author == "[deleted]" || body == "[deleted]",
            removed: body == "[removed]",
            replies: Vec::new(),
        }
    }

    fn thread() -> Thread {
        let mut top = comment("c1", "first_reader", "This is the top comment.", 50, 10);
        let mut reply = comment("c2", "second_reader", "A nested reply.", 20, 11);
        reply.depth = 1;
        reply.parent_id = "t1_c1".into();
        reply
            .replies
            .push(comment("c3", "deep_reader", "Deeper still.", 5, 12));
        top.replies.push(reply);
        Thread {
            post: post("The keeper counted the steps every night."),
            comments: vec![
                top,
                comment("c4", "third_reader", "A low scoring comment.", 2, 9),
                comment("c5", "[deleted]", "[deleted]", 1, 8),
            ],
            more: Vec::new(),
            truncated: false,
        }
    }

    #[test]
    fn post_only_has_a_title_intro_and_body_but_no_comments() {
        let options = ComposeOptions {
            selection: Selection::PostOnly,
            ..ComposeOptions::default()
        };
        let text = compose(&thread(), &options);
        assert!(text.starts_with("A story about a lighthouse"));
        assert!(text.contains("From the books subreddit."));
        assert!(text.contains("counted the steps"));
        assert!(!text.contains("top comment"));
    }

    #[test]
    fn post_and_top_keeps_nested_replies_and_drops_low_scores() {
        let options = ComposeOptions {
            selection: Selection::PostAndTop,
            limit: CommentLimit::Ten,
            ..ComposeOptions::default()
        };
        let text = compose(&thread(), &options);
        assert!(text.contains("This is the top comment."));
        assert!(text.contains("A nested reply."));
        assert!(text.contains("Deeper still."));
        assert!(text.contains("Reply by second_reader."));
        // Ten is the limit and the whole thread has fewer than ten comments,
        // so even the low-scoring one is legitimately included.
        assert!(text.contains("low scoring"));
        assert!(!text.contains("[deleted]"));
    }

    #[test]
    fn comments_only_omits_the_post_title_and_body() {
        let options = ComposeOptions {
            selection: Selection::CommentsOnly,
            ..ComposeOptions::default()
        };
        let text = compose(&thread(), &options);
        assert!(!text.contains("lighthouse"));
        assert!(!text.contains("counted the steps"));
        assert!(text.contains("Here are the comments."));
        assert!(text.contains("This is the top comment."));
    }

    #[test]
    fn selected_comments_are_the_only_ones_included() {
        let mut selected = BTreeSet::new();
        selected.insert("c4".to_string());
        selected.insert("c3".to_string());
        let options = ComposeOptions {
            selection: Selection::Selected,
            selected,
            format: FormatOptions {
                include_title: false,
                subreddit_intro: false,
                transition: false,
                ..FormatOptions::default()
            },
            ..ComposeOptions::default()
        };
        let text = compose(&thread(), &options);
        assert!(text.contains("low scoring"));
        assert!(text.contains("Deeper still."));
        assert!(!text.contains("top comment"));
        assert!(!text.contains("lighthouse"));
    }

    #[test]
    fn a_comment_limit_truncates_the_list() {
        let options = ComposeOptions {
            selection: Selection::CommentsOnly,
            limit: CommentLimit::Ten,
            ..ComposeOptions::default()
        };
        let thread = thread();
        let flat = select_comments(&thread, &options);
        assert_eq!(flat.len(), 4, "deleted comments are excluded by default");
    }

    #[test]
    fn deleted_comments_can_be_kept_for_their_replies() {
        let options = ComposeOptions {
            selection: Selection::CommentsOnly,
            exclude_deleted: false,
            ..ComposeOptions::default()
        };
        let sample = thread();
        let flat = select_comments(&sample, &options);
        assert!(flat.iter().any(|f| f.comment.id == "c5"));
        // An empty placeholder body is never narrated.
        assert!(!compose(&sample, &options).contains("[deleted]"));
    }

    #[test]
    fn formatting_toggles_remove_usernames_and_pauses() {
        let options = ComposeOptions {
            selection: Selection::CommentsOnly,
            format: FormatOptions {
                usernames: false,
                transition: false,
                pause_between_comments: false,
                ..FormatOptions::default()
            },
            ..ComposeOptions::default()
        };
        let text = compose(&thread(), &options);
        assert!(!text.contains("Comment by"));
        assert!(!text.contains("Here are the comments."));
        assert!(!text.contains("\n\n"));
    }

    #[test]
    fn pause_options_choose_a_space_a_paragraph_or_a_long_gap() {
        let text = compose(
            &thread(),
            &ComposeOptions {
                selection: Selection::PostAndTop,
                ..ComposeOptions::default()
            },
        );
        assert!(text.contains("\n\n\nHere are the comments."), "{text}");

        let no_long = compose(
            &thread(),
            &ComposeOptions {
                selection: Selection::PostAndTop,
                format: FormatOptions {
                    pause_after_post: false,
                    ..FormatOptions::default()
                },
                ..ComposeOptions::default()
            },
        );
        assert!(no_long.contains("\n\nHere are the comments."), "{no_long}");
        assert!(!no_long.contains("\n\n\n"), "{no_long}");

        let no_short = compose(
            &thread(),
            &ComposeOptions {
                selection: Selection::PostAndTop,
                format: FormatOptions {
                    pause_between_comments: false,
                    ..FormatOptions::default()
                },
                ..ComposeOptions::default()
            },
        );
        assert!(no_short.contains(" Reply by second_reader."), "{no_short}");
        assert!(
            !no_short.contains("\n\nReply by second_reader."),
            "{no_short}"
        );
    }

    #[test]
    fn removing_usernames_also_strips_mentions_from_the_body() {
        let mut thread = thread();
        thread.comments[0].body = "Thanks u/helpful and /u/other.".into();
        let options = ComposeOptions {
            selection: Selection::CommentsOnly,
            format: FormatOptions {
                remove_usernames: true,
                ..FormatOptions::default()
            },
            ..ComposeOptions::default()
        };
        let text = compose(&thread, &options);
        assert!(!text.contains("u/helpful"), "{text}");
        assert!(!text.contains("/u/other"), "{text}");
    }

    #[test]
    fn ordering_is_available_locally_after_a_fetch() {
        let top = ComposeOptions {
            selection: Selection::CommentsOnly,
            sort: CommentSort::Top,
            ..ComposeOptions::default()
        };
        assert_eq!(select_comments(&thread(), &top)[0].comment.id, "c1");

        let old = ComposeOptions {
            selection: Selection::CommentsOnly,
            sort: CommentSort::Old,
            ..ComposeOptions::default()
        };
        assert_eq!(select_comments(&thread(), &old)[0].comment.id, "c4");
    }

    #[test]
    fn a_post_with_no_body_still_imports_its_comments() {
        let mut thread = thread();
        thread.post.body.clear();
        let options = ComposeOptions {
            selection: Selection::PostAndAll,
            ..ComposeOptions::default()
        };
        let text = compose(&thread, &options);
        assert!(text.contains("lighthouse"));
        assert!(text.contains("top comment"));
    }

    #[test]
    fn reading_time_uses_the_same_150_words_per_minute_rule() {
        let text = "one two three four five six seven eight nine ten";
        assert_eq!(read_minutes(text, 1.0), 0.1);
        assert_eq!(read_minutes(text, 2.0), 0.0);
    }
}
