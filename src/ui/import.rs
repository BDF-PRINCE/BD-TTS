//! Reddit Import: paste a link, choose what to keep, preview the narration,
//! then hand the text to the editor that already exists on Home.
//!
//! Every network request runs on its own worker thread behind
//! [`crate::net::http::HttpClient`], so the window never blocks and a request
//! can be dropped before its reply is applied.

use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::Arc;

use eframe::egui::{self, RichText};

use crate::app::App;
use crate::config::Network;
use crate::net::clean::CleanOptions;
use crate::net::harvest::{self, CommentLimit, ComposeOptions, FormatOptions, Selection};
use crate::net::http::UreqClient;
use crate::net::reddit::{self, CommentSort, Post, Range, Reddit, Sort, Thread};
use crate::problem::Problem;
use crate::theme::{self, Theme};
use crate::ui::widgets;

/// Which source tab is open.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ImportTab {
    Url,
    Subreddit,
    Clipboard,
}

impl ImportTab {
    const ALL: [ImportTab; 3] = [ImportTab::Url, ImportTab::Subreddit, ImportTab::Clipboard];
    const LABELS: [&'static str; 3] = ["Reddit URL", "Subreddit", "Clipboard"];
}

/// Where the text in the editor came from, shown under the editor header.
#[derive(Clone, Debug, PartialEq)]
pub struct Source {
    pub subreddit: String,
    pub author: String,
    pub url: String,
    /// `yyyymmdd-hhmmss`, local time.
    pub when: String,
}

impl Source {
    fn new(post: &Post) -> Self {
        Self {
            subreddit: post.subreddit.clone(),
            author: post.author.clone(),
            url: post.page_url(),
            when: crate::paths::timestamp_compact(),
        }
    }

    /// `Source: r/sub · u/author · url · imported 2026-11-04 12:34`
    pub fn line(&self) -> String {
        format!(
            "Source: r/{} · u/{} · {} · imported {}",
            self.subreddit,
            self.author,
            self.url,
            display_stamp(&self.when)
        )
    }

    /// The line to paste into a video description.
    pub fn attribution(&self) -> String {
        format!(
            "Story from r/{} by u/{}: {}",
            self.subreddit, self.author, self.url
        )
    }
}

#[derive(Clone)]
enum Message {
    Info(String),
    Error(String),
}

#[derive(Clone)]
/// A cleaned import waiting for the replace/append decision.
struct Pending {
    text: String,
    source: Source,
}

enum Request {
    Listing {
        subreddit: String,
        sort: Sort,
        range: Range,
    },
    Thread {
        url: String,
        sort: CommentSort,
        limit: usize,
    },
}

enum Reply {
    Listing(Vec<Post>),
    Thread(Box<Thread>),
    Failed(String),
}

/// The import panel's state. Lives in the app so a fetch survives repaints.
pub struct ImportPanel {
    pub open: bool,
    pub tab: ImportTab,
    pub url: String,
    pub subreddit: String,
    pub sort: Sort,
    pub range: Range,
    pub clean: CleanOptions,
    pub format: FormatOptions,
    pub selection: Selection,
    pub comment_limit: CommentLimit,
    pub comment_sort: CommentSort,
    pub exclude_deleted: bool,
    pub selected: BTreeSet<String>,
    pub thread: Option<Thread>,
    pub preview: String,
    pub listing: Vec<Post>,
    pub busy: bool,
    message: Option<Message>,
    /// Read speed used for the "x min" estimate, from Home's voice card.
    pub speed: f32,
    pending: Option<Pending>,
    rx: Option<Receiver<Reply>>,
    cancel: Arc<AtomicBool>,
    preview_dirty: bool,
    /// The comment limit used for the thread currently on screen, so choosing a
    /// larger limit can fetch the extra page instead of only filtering locally.
    loaded_limit: usize,
}

impl Default for ImportPanel {
    fn default() -> Self {
        Self {
            open: false,
            tab: ImportTab::Url,
            url: String::new(),
            subreddit: String::new(),
            sort: Sort::Hot,
            range: Range::Week,
            clean: CleanOptions::default(),
            format: FormatOptions::default(),
            selection: Selection::default(),
            comment_limit: CommentLimit::default(),
            comment_sort: CommentSort::Top,
            exclude_deleted: true,
            selected: BTreeSet::new(),
            thread: None,
            preview: String::new(),
            listing: Vec::new(),
            busy: false,
            message: None,
            speed: 1.0,
            pending: None,
            rx: None,
            cancel: Arc::new(AtomicBool::new(false)),
            preview_dirty: false,
            loaded_limit: 0,
        }
    }
}

impl Drop for ImportPanel {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

impl ImportPanel {
    /// Opens the panel, keeping an extraction that is already on screen.
    pub fn open(&mut self) {
        self.open = true;
        self.message = None;
        self.pending = None;
    }

    fn stop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
        self.cancel = Arc::new(AtomicBool::new(false));
        self.rx = None;
        self.busy = false;
    }

    fn clear(&mut self) {
        self.stop();
        self.thread = None;
        self.preview.clear();
        self.selected.clear();
        self.pending = None;
        self.message = None;
        self.preview_dirty = false;
        self.loaded_limit = 0;
    }

    fn start(&mut self, request: Request, network: &Network) {
        self.stop();
        if let Request::Thread { limit, .. } = &request {
            self.loaded_limit = *limit;
        }
        let cancel = self.cancel.clone();
        let client_id = network.reddit_client_id.clone();
        let (tx, rx) = mpsc::channel();
        self.rx = Some(rx);
        self.busy = true;
        self.message = None;
        let spawned = std::thread::Builder::new()
            .name("reddit-import".to_string())
            .spawn(move || {
                let reddit = Reddit::new(Box::new(UreqClient::new()), &client_id);
                let reply = match request {
                    Request::Listing {
                        subreddit,
                        sort,
                        range,
                    } => match reddit.listing(&subreddit, sort, range) {
                        Ok(posts) => Reply::Listing(posts),
                        Err(error) => Reply::Failed(error),
                    },
                    Request::Thread { url, sort, limit } => {
                        match reddit.thread(&url, sort, limit) {
                            Ok(thread) => Reply::Thread(Box::new(thread)),
                            Err(error) => Reply::Failed(error),
                        }
                    }
                };
                if !cancel.load(Ordering::Relaxed) {
                    let _ = tx.send(reply);
                }
            });
        if spawned.is_err() {
            self.busy = false;
            self.message = Some(Message::Error(
                "Could not start the import worker thread.".to_string(),
            ));
        }
    }

    /// Applies a finished reply. Returns true when a thread or listing arrived.
    fn poll(&mut self, network: &Network) -> bool {
        let Some(rx) = self.rx.take() else {
            return false;
        };
        let reply = match rx.try_recv() {
            Ok(reply) => reply,
            Err(TryRecvError::Empty) => {
                self.rx = Some(rx);
                return false;
            }
            Err(TryRecvError::Disconnected) => {
                self.busy = false;
                self.message = Some(Message::Error(
                    "The import worker stopped without an answer.".to_string(),
                ));
                return false;
            }
        };
        self.busy = false;
        match reply {
            Reply::Listing(posts) => {
                let found = reddit::visible(posts, network.hide_nsfw);
                if found.is_empty() {
                    self.message = Some(Message::Info(
                        "No text posts in this listing. Try another sort.".to_string(),
                    ));
                }
                self.listing = found;
                true
            }
            Reply::Thread(thread) => {
                if thread.post.title.trim().is_empty()
                    && thread.post.body.trim().is_empty()
                    && thread.comments.is_empty()
                {
                    self.message =
                        Some(Message::Error("That post has no text to read.".to_string()));
                    return false;
                }
                let total = thread.flat_count();
                self.thread = Some(*thread);
                self.selected.clear();
                self.preview_dirty = true;
                self.message = if total > 0 && self.thread.as_ref().is_some_and(|t| t.truncated) {
                    Some(Message::Info(format!(
                        "Loaded {total} comments. Reddit holds more; the current page is what will be imported."
                    )))
                } else {
                    None
                };
                true
            }
            Reply::Failed(error) => {
                self.message = Some(Message::Error(error));
                false
            }
        }
    }

    fn refresh_preview(&mut self) {
        let Some(thread) = self.thread.as_ref() else {
            self.preview.clear();
            self.preview_dirty = false;
            return;
        };
        let options = self.compose_options();
        let preview = harvest::compose(thread, &options);
        self.preview = preview;
        self.preview_dirty = false;
    }

    fn compose_options(&self) -> ComposeOptions {
        ComposeOptions {
            selection: self.selection,
            limit: self.comment_limit,
            sort: self.comment_sort,
            exclude_deleted: self.exclude_deleted,
            selected: self.selected.clone(),
            format: self.format.clone(),
            clean: self.clean.clone(),
        }
    }

    fn select_all_visible(&mut self) {
        let ids: BTreeSet<String> = self
            .thread
            .as_ref()
            .map(|thread| {
                harvest::flatten(&thread.comments, !self.exclude_deleted)
                    .iter()
                    .map(|flat| flat.comment.id.clone())
                    .collect()
            })
            .unwrap_or_default();
        self.selected = ids;
    }

    fn stage(&self) -> usize {
        if self.pending.is_some() {
            2
        } else if self.thread.is_some() {
            1
        } else {
            0
        }
    }

    pub fn show(&mut self, app: &mut App, ctx: &egui::Context) {
        if !self.open || !app.cfg.network.reddit_enabled {
            return;
        }
        let theme = app.theme;
        let network = app.cfg.network.clone();
        self.speed = app.cfg.last.speed.max(0.1);
        if self.poll(&network) && self.preview_dirty {
            self.refresh_preview();
        }
        if self.busy {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }

        let mut open = self.open;
        let mut apply: Option<(String, Source, bool)> = None;
        let mut paste = false;
        let mut import_clicked = false;

        let available = ctx.content_rect().shrink(24.0);
        let width = available.width().clamp(420.0, 720.0);
        let height = available.height().clamp(240.0, 700.0);
        let window = egui::Window::new("Reddit Import")
            .open(&mut open)
            .collapsible(false)
            .resizable(true)
            .default_width(width)
            .default_height(height)
            .max_width(available.width())
            .max_height(available.height())
            .show(ctx, |ui| {
                ui.set_min_width((width - 24.0).max(320.0));
                steps(ui, &theme, self.stage());

                egui::ScrollArea::vertical()
                    .id_salt("reddit_import_body")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        if let Some(pending) = self.pending.clone() {
                            ui.add_space(theme::SPACE_3);
                            widgets::secondary(
                        ui,
                        &theme,
                        "The editor already has text. Replace it, or add this import after it?",
                    );
                            ui.add_space(theme::SPACE_3);
                            ui.horizontal(|ui| {
                                if widgets::ghost_button(ui, &theme, "Cancel").clicked() {
                                    self.pending = None;
                                }
                                if widgets::ghost_button(ui, &theme, "Append").clicked() {
                                    apply =
                                        Some((pending.text.clone(), pending.source.clone(), true));
                                }
                                if widgets::primary_button(ui, &theme, "Replace", true).clicked() {
                                    apply =
                                        Some((pending.text.clone(), pending.source.clone(), false));
                                }
                            });
                            return;
                        }

                        ui.add_space(theme::SPACE_3);
                        if let Some(index) =
                            widgets::segmented(ui, &theme, &ImportTab::LABELS, self.tab_index())
                        {
                            self.tab = ImportTab::ALL[index];
                            self.message = None;
                        }
                        ui.add_space(theme::SPACE_3);

                        match self.tab {
                            ImportTab::Url => {
                                self.url_tab(ui, &theme, &network, &mut import_clicked)
                            }
                            ImportTab::Subreddit => self.subreddit_tab(ui, &theme, &network),
                            ImportTab::Clipboard => {
                                widgets::secondary(
                            ui,
                            &theme,
                            "Copy any text and paste it into the editor. This works offline.",
                        );
                                ui.add_space(theme::SPACE_3);
                                if widgets::ghost_button(ui, &theme, "Paste from clipboard")
                                    .clicked()
                                {
                                    paste = true;
                                }
                            }
                        }

                        if let Some(message) = &self.message {
                            ui.add_space(theme::SPACE_2);
                            match message {
                                Message::Info(text) => {
                                    widgets::secondary(ui, &theme, text.clone());
                                }
                                Message::Error(text) => {
                                    widgets::problem(ui, &theme, &Problem::import(text.clone()));
                                    // A refusal names the client ID: put the page
                                    // that issues one right under the reason.
                                    if text.to_ascii_lowercase().contains("client id") {
                                        ui.add_space(theme::SPACE_1);
                                        ui.hyperlink_to(
                                            "Create a Reddit app ID",
                                            reddit::APPS_URL,
                                        );
                                    }
                                }
                            }
                        }
                    });
            });

        if let Some(window) = window {
            app.probe_note(|probe| {
                probe.overlay_rects.push(("reddit import", window.response.rect));
            });
        }
        self.open = open;
        if let Some((text, source, append)) = apply {
            app.import_text(&text, append, source);
            self.pending = None;
            self.open = false;
        }
        if import_clicked {
            self.begin_import(app);
        }
        if paste {
            app.paste_into_editor();
            self.open = false;
        }
    }

    fn begin_import(&mut self, app: &mut App) {
        if self.preview.trim().is_empty() {
            self.message = Some(Message::Error(
                "There is no text to import with these options.".to_string(),
            ));
            return;
        }
        let Some(thread) = self.thread.as_ref() else {
            return;
        };
        let source = Source::new(&thread.post);
        if app.text.trim().is_empty() {
            app.import_text(&self.preview, false, source);
            self.open = false;
        } else {
            self.pending = Some(Pending {
                text: self.preview.clone(),
                source,
            });
        }
    }

    fn tab_index(&self) -> usize {
        ImportTab::ALL
            .iter()
            .position(|tab| *tab == self.tab)
            .unwrap_or(0)
    }

    fn url_tab(
        &mut self,
        ui: &mut egui::Ui,
        theme: &Theme,
        network: &Network,
        import_clicked: &mut bool,
    ) {
        widgets::secondary(
            ui,
            theme,
            "Paste a Reddit post link. Share links, old.reddit and redd.it short links all work.",
        );
        ui.add_space(theme::SPACE_2);

        let fetch_width = 178.0;
        let field_width = (ui.available_width() - fetch_width - theme::SPACE_2).max(140.0);
        let mut fetch = false;
        ui.horizontal(|ui| {
            let response = ui.add_sized(
                [field_width, theme::CONTROL_HEIGHT],
                egui::TextEdit::singleline(&mut self.url)
                    .hint_text("https://www.reddit.com/r/…/comments/…")
                    .font(theme::font_regular(theme::TEXT_SECONDARY))
                    .text_color(theme.text_primary),
            );
            if response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                fetch = true;
            }
            if widgets::primary_button(ui, theme, "Fetch Reddit post", true).clicked() {
                fetch = true;
            }
        });
        if fetch && !self.busy {
            let url = self.url.trim().to_string();
            if url.is_empty() {
                self.message = Some(Message::Error("Paste a Reddit link first.".to_string()));
            } else {
                self.thread = None;
                self.preview.clear();
                self.selected.clear();
                self.start(
                    Request::Thread {
                        url,
                        sort: self.comment_sort,
                        limit: self.comment_limit.request_limit(),
                    },
                    network,
                );
            }
        }

        if self.busy {
            ui.add_space(theme::SPACE_3);
            ui.horizontal(|ui| {
                ui.add(egui::Spinner::new().size(16.0));
                widgets::secondary(ui, theme, "Fetching the post and its comments…");
                if widgets::ghost_button(ui, theme, "Cancel").clicked() {
                    self.stop();
                }
            });
            return;
        }

        if self.thread.is_none() {
            ui.add_space(theme::SPACE_3);
            widgets::secondary(
                ui,
                theme,
                "Nothing is fetched yet. The post and its comments are read from Reddit's public API.",
            );
            return;
        }

        // The borrow of `thread` ends before the controls mutate panel state.
        let Some((post, total, truncated)) = self
            .thread
            .as_ref()
            .map(|thread| (thread.post.clone(), thread.flat_count(), thread.truncated))
        else {
            return;
        };
        ui.add_space(theme::SPACE_3);
        self.post_summary(ui, theme, &post, total, truncated);

        ui.add_space(theme::SPACE_3);
        widgets::muted(ui, theme, "What to import");
        ui.add_space(theme::SPACE_1);
        let current = Selection::ALL
            .iter()
            .position(|selection| *selection == self.selection)
            .unwrap_or(2);
        if let Some(index) = widgets::segmented(ui, theme, &Selection::LABELS, current) {
            self.selection = Selection::ALL[index];
            self.preview_dirty = true;
            if self.selection == Selection::Selected && self.selected.is_empty() {
                self.select_all_visible();
            }
        }

        ui.add_space(theme::SPACE_3);
        let prior_limit = self.comment_limit;
        let mut changed = false;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = theme::SPACE_2;
            widgets::muted(ui, theme, "Comments");
            egui::ComboBox::from_id_salt("reddit_limit")
                .width(120.0)
                .selected_text(self.comment_limit.label())
                .show_ui(ui, |ui| {
                    for limit in CommentLimit::ALL {
                        if ui
                            .selectable_label(self.comment_limit == limit, limit.label())
                            .clicked()
                        {
                            self.comment_limit = limit;
                            changed = true;
                        }
                    }
                });
            widgets::muted(ui, theme, "Sort");
            egui::ComboBox::from_id_salt("reddit_sort")
                .width(92.0)
                .selected_text(self.comment_sort.label())
                .show_ui(ui, |ui| {
                    for sort in CommentSort::ALL {
                        if ui
                            .selectable_label(self.comment_sort == sort, sort.label())
                            .clicked()
                        {
                            self.comment_sort = sort;
                            changed = true;
                        }
                    }
                });
            if ui
                .checkbox(&mut self.exclude_deleted, "Hide deleted")
                .changed()
            {
                changed = true;
            }
        });
        if changed {
            self.preview_dirty = true;
        }

        if self.comment_limit != prior_limit {
            let requested = self.comment_limit.request_limit();
            let needs_more = if requested == usize::MAX {
                self.loaded_limit != usize::MAX
            } else {
                requested > self.loaded_limit
            };
            if needs_more && !self.url.trim().is_empty() {
                self.thread = None;
                self.preview.clear();
                self.selected.clear();
                self.start(
                    Request::Thread {
                        url: self.url.trim().to_string(),
                        sort: self.comment_sort,
                        limit: requested,
                    },
                    network,
                );
                return;
            }
        }

        if self.selection.includes_comments() && total > 0 {
            ui.add_space(theme::SPACE_2);
            self.comment_list(ui, theme);
        }

        ui.add_space(theme::SPACE_3);
        self.formatting(ui, theme);
        ui.add_space(theme::SPACE_3);

        if self.preview_dirty {
            self.refresh_preview();
        }
        self.preview_area(ui, theme);

        ui.add_space(theme::SPACE_3);
        let can_import = !self.preview.trim().is_empty();
        ui.horizontal(|ui| {
            if widgets::ghost_button(ui, theme, "Clear").clicked() {
                self.clear();
            }
            if widgets::primary_button(ui, theme, "Import to TTS", can_import).clicked() {
                *import_clicked = true;
            }
        });
    }

    fn post_summary(
        &self,
        ui: &mut egui::Ui,
        theme: &Theme,
        post: &Post,
        total: usize,
        truncated: bool,
    ) {
        widgets::card(ui, theme, |ui| {
            ui.label(
                RichText::new(&post.title)
                    .font(theme::font_medium(theme::TEXT_SECTION))
                    .color(theme.text_primary),
            );
            ui.add_space(theme::SPACE_1);
            widgets::secondary(
                ui,
                theme,
                format!(
                    "r/{} · u/{} · {} points · {} comments on Reddit · {}",
                    post.subreddit,
                    post.author,
                    post.score,
                    post.comments,
                    if post.is_link_post() {
                        "link post"
                    } else {
                        "text post"
                    }
                ),
            );
            ui.add_space(theme::SPACE_2);
            ui.horizontal_wrapped(|ui| {
                widgets::tiny(
                    ui,
                    theme,
                    format!(
                        "{} loaded · {} words in the preview",
                        total,
                        harvest::word_count(&self.preview)
                    ),
                );
                if truncated {
                    widgets::tiny(ui, theme, "· Reddit holds more");
                }
                ui.hyperlink_to("Open on Reddit", post.page_url());
            });
        });
    }

    fn comment_list(&mut self, ui: &mut egui::Ui, theme: &Theme) {
        struct Row {
            id: String,
            body: String,
            meta: String,
            depth: usize,
            placeholder: bool,
        }
        let rows: Vec<Row> = self
            .thread
            .as_ref()
            .map(|thread| {
                harvest::flatten(&thread.comments, !self.exclude_deleted)
                    .into_iter()
                    .map(|flat| {
                        let body = flat.comment.body.replace(['\r', '\n'], " ");
                        let body = body.trim();
                        let snippet = if body.chars().count() > 150 {
                            format!("{}…", body.chars().take(149).collect::<String>())
                        } else {
                            body.to_string()
                        };
                        Row {
                            id: flat.comment.id.clone(),
                            body: if snippet.is_empty() {
                                "[deleted or removed]".to_string()
                            } else {
                                snippet
                            },
                            meta: format!(
                                "u/{} · {} points",
                                flat.comment.author.trim(),
                                flat.comment.score
                            ),
                            depth: flat.depth,
                            placeholder: flat.comment.is_placeholder(),
                        }
                    })
                    .collect()
            })
            .unwrap_or_default();
        if rows.is_empty() {
            widgets::secondary(ui, theme, "No comments are available for this post.");
            return;
        }

        let selecting = self.selection == Selection::Selected;
        widgets::card(ui, theme, |ui| {
            egui::ScrollArea::vertical()
                .id_salt("reddit_comment_list")
                .max_height(190.0)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    for row in &rows {
                        ui.horizontal_top(|ui| {
                            ui.add_space((row.depth.min(6) as f32) * 10.0);
                            if selecting {
                                let mut checked = self.selected.contains(&row.id);
                                if ui.checkbox(&mut checked, "").changed() {
                                    if checked {
                                        self.selected.insert(row.id.clone());
                                    } else {
                                        self.selected.remove(&row.id);
                                    }
                                    self.preview_dirty = true;
                                }
                            } else {
                                widgets::tiny(ui, theme, if row.depth == 0 { "•" } else { "↳" });
                            }
                            ui.vertical(|ui| {
                                ui.label(
                                    RichText::new(&row.body)
                                        .font(theme::font_regular(theme::TEXT_SECONDARY))
                                        .color(if row.placeholder {
                                            theme.text_muted
                                        } else {
                                            theme.text_primary
                                        }),
                                );
                                widgets::tiny(ui, theme, &row.meta);
                            });
                        });
                        ui.add_space(theme::SPACE_1);
                    }
                });
        });
        if selecting && self.selected.is_empty() {
            widgets::tiny(
                ui,
                theme,
                "Tick the comments to include, or choose another option above.",
            );
        }
    }

    fn formatting(&mut self, ui: &mut egui::Ui, _theme: &Theme) {
        egui::CollapsingHeader::new("Narration formatting")
            .default_open(true)
            .show(ui, |ui| {
                let mut changed = false;
                changed |= ui
                    .checkbox(&mut self.format.include_title, "Include the post title")
                    .changed();
                changed |= ui
                    .checkbox(
                        &mut self.format.subreddit_intro,
                        "Include the subreddit introduction",
                    )
                    .changed();
                changed |= ui
                    .checkbox(&mut self.format.usernames, "Include usernames")
                    .changed();
                changed |= ui
                    .checkbox(
                        &mut self.format.pause_between_comments,
                        "Short pause between comments",
                    )
                    .changed();
                changed |= ui
                    .checkbox(
                        &mut self.format.pause_after_post,
                        "Longer pause between the post and the comments",
                    )
                    .changed();
                changed |= ui
                    .checkbox(&mut self.format.transition, "Say “Here are the comments.”")
                    .changed();
                changed |= ui
                    .checkbox(
                        &mut self.format.remove_usernames,
                        "Remove usernames entirely",
                    )
                    .changed();
                changed |= ui
                    .checkbox(&mut self.clean.urls, "Remove URLs entirely")
                    .changed();
                if changed {
                    self.preview_dirty = true;
                }
            });

        egui::CollapsingHeader::new("Cleaning")
            .default_open(false)
            .show(ui, |ui| {
                let mut changed = false;
                changed |= ui
                    .checkbox(&mut self.clean.noise, "Remove Reddit interface text")
                    .changed();
                changed |= ui.checkbox(&mut self.clean.emoji, "Remove emoji").changed();
                changed |= ui
                    .checkbox(&mut self.clean.links, "Markdown links keep their text")
                    .changed();
                changed |= ui
                    .checkbox(&mut self.clean.entities, "Decode HTML entities")
                    .changed();
                changed |= ui
                    .checkbox(&mut self.clean.zero_width, "Remove zero-width characters")
                    .changed();
                changed |= ui
                    .checkbox(&mut self.clean.emphasis, "Strip emphasis markers")
                    .changed();
                changed |= ui
                    .checkbox(&mut self.clean.markers, "Strip headers, lists and quotes")
                    .changed();
                changed |= ui
                    .checkbox(&mut self.clean.punctuation, "Straight quotes and dashes")
                    .changed();
                changed |= ui
                    .checkbox(&mut self.clean.blank_lines, "Collapse blank lines")
                    .changed();
                if changed {
                    self.preview_dirty = true;
                }
            });
    }

    fn preview_area(&self, ui: &mut egui::Ui, theme: &Theme) {
        let words = harvest::word_count(&self.preview);
        let minutes = harvest::read_minutes(&self.preview, self.speed);
        ui.horizontal(|ui| {
            widgets::muted(ui, theme, "Preview");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                widgets::tiny(ui, theme, format!("{words} words · about {minutes:.1} min"));
            });
        });
        ui.add_space(theme::SPACE_1);
        widgets::card(ui, theme, |ui| {
            egui::ScrollArea::vertical()
                .id_salt("reddit_preview")
                .max_height(190.0)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    if self.preview.trim().is_empty() {
                        widgets::secondary(
                            ui,
                            theme,
                            "Nothing would be imported with these options.",
                        );
                    } else {
                        ui.add(
                            egui::Label::new(
                                RichText::new(&self.preview)
                                    .font(theme::font_regular(theme::TEXT_EDITOR))
                                    .color(theme.text_primary),
                            )
                            .selectable(true)
                            .wrap(),
                        );
                    }
                });
        });
    }

    fn subreddit_tab(&mut self, ui: &mut egui::Ui, theme: &Theme, network: &Network) {
        widgets::secondary(
            ui,
            theme,
            "One listing request, at most 25 posts. Pick one to load its full thread.",
        );
        ui.add_space(theme::SPACE_2);
        let mut load = false;
        ui.horizontal(|ui| {
            ui.add_sized(
                [200.0, theme::CONTROL_HEIGHT],
                egui::TextEdit::singleline(&mut self.subreddit)
                    .hint_text("r/name")
                    .font(theme::font_regular(theme::TEXT_SECONDARY))
                    .text_color(theme.text_primary),
            );
            for sort in Sort::ALL {
                let active = self.sort == sort;
                let text = RichText::new(sort.label())
                    .font(theme::font_medium(theme::TEXT_SECONDARY))
                    .color(if active {
                        theme.accent
                    } else {
                        theme.text_secondary
                    });
                if ui.add(egui::Button::new(text).frame(active)).clicked() {
                    self.sort = sort;
                }
            }
            if self.sort == Sort::Top {
                egui::ComboBox::from_id_salt("top_range")
                    .selected_text(self.range.label())
                    .width(110.0)
                    .show_ui(ui, |ui| {
                        for range in Range::ALL {
                            ui.selectable_value(&mut self.range, range, range.label());
                        }
                    });
            }
            if widgets::ghost_button(ui, theme, "Load").clicked() {
                load = true;
            }
        });
        if load && !self.busy {
            let sub = self.subreddit.trim().to_string();
            if sub.is_empty() {
                self.message = Some(Message::Error(
                    "Enter a subreddit, for example r/nosleep.".into(),
                ));
            } else {
                self.listing.clear();
                self.start(
                    Request::Listing {
                        subreddit: sub,
                        sort: self.sort,
                        range: self.range,
                    },
                    network,
                );
            }
        }
        if self.busy {
            ui.add_space(theme::SPACE_2);
            ui.horizontal(|ui| {
                ui.add(egui::Spinner::new().size(16.0));
                widgets::secondary(ui, theme, "Loading the listing…");
                if widgets::ghost_button(ui, theme, "Cancel").clicked() {
                    self.stop();
                }
            });
            return;
        }

        if self.listing.is_empty() {
            return;
        }
        ui.add_space(theme::SPACE_3);
        let mut chosen: Option<Post> = None;
        let speed = self.speed;
        egui::ScrollArea::vertical()
            .id_salt("import_listing")
            .max_height(300.0)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for post in &self.listing {
                    ui.horizontal_top(|ui| {
                        ui.vertical(|ui| {
                            let title = ui.add(
                                egui::Label::new(
                                    RichText::new(&post.title)
                                        .font(theme::font_regular(theme::TEXT_BODY))
                                        .color(theme.text_primary),
                                )
                                .wrap(),
                            );
                            if title.double_clicked() {
                                chosen = Some(post.clone());
                            }
                            let flair = if post.flair.is_empty() {
                                String::new()
                            } else {
                                format!(" · {}", post.flair)
                            };
                            widgets::tiny(
                                ui,
                                theme,
                                format!(
                                    "{} points · {} comments · {} min{flair}",
                                    post.score,
                                    post.comments,
                                    post.read_minutes(speed).max(0.1).ceil()
                                ),
                            );
                        });
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if widgets::ghost_button(ui, theme, "Load thread").clicked() {
                                chosen = Some(post.clone());
                            }
                        });
                    });
                    ui.add_space(theme::SPACE_2);
                }
            });

        if let Some(post) = chosen {
            self.url = post.page_url();
            self.tab = ImportTab::Url;
            self.thread = None;
            self.preview.clear();
            self.selected.clear();
            self.start(
                Request::Thread {
                    url: self.url.clone(),
                    sort: self.comment_sort,
                    limit: self.comment_limit.request_limit(),
                },
                network,
            );
        }
    }
}

/// Three-step progress line above the panel content.
fn steps(ui: &mut egui::Ui, theme: &Theme, stage: usize) {
    const LABELS: [&str; 3] = [
        "1 · Paste a link",
        "2 · Choose content",
        "3 · Import to TTS",
    ];
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = theme::SPACE_2;
        for (index, label) in LABELS.iter().enumerate() {
            let active = index == stage;
            ui.label(
                RichText::new(*label)
                    .font(theme::font_medium(theme::TEXT_SECONDARY))
                    .color(if active {
                        theme.accent
                    } else if index < stage {
                        theme.text_secondary
                    } else {
                        theme.text_muted
                    }),
            );
            if index < LABELS.len() - 1 {
                widgets::tiny(ui, theme, "→");
            }
        }
    });
}

/// `20261104-123456` → `2026-11-04 12:34`.
fn display_stamp(stamp: &str) -> String {
    if stamp.len() == 15 && stamp.as_bytes()[8] == b'-' {
        format!(
            "{}-{}-{} {}:{}",
            &stamp[0..4],
            &stamp[4..6],
            &stamp[6..8],
            &stamp[9..11],
            &stamp[11..13]
        )
    } else {
        stamp.to_string()
    }
}
