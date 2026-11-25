//! Headless layout tests.
//!
//! `App::draw` runs under `egui::Context::run_ui` with a `RawInput` whose screen
//! rect is each of the target sizes, at both target zoom factors, on the pages
//! that carry a scroll bar. No window, no GPU, no installer: the same code path
//! the real app uses, measured.

use std::sync::atomic::{AtomicU64, Ordering};

use eframe::egui::{
    self, Event, Modifiers, MouseWheelSource, MouseWheelUnit, Pos2, RawInput, Rect, TouchPhase,
    Vec2,
};

use crate::app::{App, LayoutProbe, Tab};
use crate::theme::{self, ThemeId};
use crate::ui::widgets;

const SIZES: [(f32, f32); 3] = [(900.0, 600.0), (1280.0, 720.0), (1920.0, 1080.0)];
const TARGET_SIZES: [(f32, f32); 5] = [
    (900.0, 600.0),
    (1080.0, 720.0),
    (1280.0, 720.0),
    (1360.0, 860.0),
    (1920.0, 1080.0),
];
const ZOOMS: [f32; 2] = [1.0, 1.5];

fn context(zoom: f32) -> egui::Context {
    let ctx = egui::Context::default();
    crate::theme::apply_theme(&ctx, &ThemeId::Dark.theme(None));
    crate::app::install_fonts(&ctx);
    // The only way the app is allowed to zoom, and here it is set once.
    ctx.set_zoom_factor(zoom);
    ctx
}

/// One pass of the real draw code. `physical` is the window size in pixels.
fn frame(
    ctx: &egui::Context,
    app: &mut App,
    physical: Vec2,
    zoom: f32,
    events: Vec<Event>,
) -> LayoutProbe {
    // egui needs time to move forward: scroll offsets settle over frames.
    static CLOCK: AtomicU64 = AtomicU64::new(0);
    let tick = CLOCK.fetch_add(1, Ordering::Relaxed);
    app.probe = Some(LayoutProbe::default());
    let input = RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, physical / zoom)),
        events,
        time: Some(tick as f64 * 0.05),
        ..Default::default()
    };
    let mut output = ctx.run_ui(input, |ui| app.draw(ui));
    // No renderer here: discard the font-texture uploads instead of applying them.
    output.textures_delta.clear();
    app.probe.take().unwrap_or_default()
}

/// Three passes: panels need a second pass to settle and scroll areas a third
/// to apply their offset.
fn settled(ctx: &egui::Context, app: &mut App, physical: Vec2, zoom: f32) -> LayoutProbe {
    let mut last = LayoutProbe::default();
    for _ in 0..3 {
        last = frame(ctx, app, physical, zoom, Vec::new());
    }
    last
}

fn wheel(delta: f32) -> Vec<Event> {
    vec![Event::MouseWheel {
        unit: MouseWheelUnit::Point,
        delta: Vec2::new(0.0, delta),
        phase: TouchPhase::Move,
        source: MouseWheelSource::Wheel,
        modifiers: Modifiers::NONE,
    }]
}

/// Hover first, then wheel: egui only scrolls the area under the pointer.
fn with_wheel(center: Pos2, delta: f32) -> Vec<Event> {
    let mut events = vec![Event::PointerMoved(center)];
    events.extend(wheel(delta));
    events
}

fn region(probe: &LayoutProbe, name: &str) -> Option<Rect> {
    probe
        .regions
        .iter()
        .find(|region| region.name == name)
        .map(|region| region.rect)
}

/// The solid bar's own rect. A solid bar reserves `bar_inner_margin` (8 px of
/// gutter) plus `bar_width` (10 px) to the right of the content rect.
fn bar_strip(inner: Rect) -> Rect {
    Rect::from_min_max(
        egui::pos2(inner.right() + 8.0, inner.top()),
        egui::pos2(inner.right() + 18.0, inner.bottom()),
    )
}

fn assert_panels(probe: &LayoutProbe, label: &str) {
    let screen = probe.screen;
    assert!(
        screen.width() > 0.0 && screen.height() > 0.0,
        "{label}: no usable screen rect: {screen:?}"
    );
    let top = probe.sidebar.top() - screen.top();
    let bottom = probe.sidebar.bottom() - screen.bottom();
    // egui reports the panel rect including its frame's border, so it may be a
    // couple of points taller than the screen; it must never be shorter.
    assert!(
        top.abs() <= 1.0 && bottom >= -4.0,
        "{label}: sidebar starts {top:.1} pt from the top and ends {bottom:.1} pt from the bottom of the screen: sidebar {:?}, screen {:?}",
        probe.sidebar,
        screen
    );
    assert!(
        probe.sidebar.width() >= 175.0 && probe.sidebar.width() <= 221.0,
        "{label}: sidebar is {:.1} pt wide",
        probe.sidebar.width()
    );

    let available = probe.available_after_sidebar;
    for (edge, panel, rest) in [
        ("left", probe.central.left(), available.left()),
        ("top", probe.central.top(), available.top()),
        ("right", probe.central.right(), available.right()),
        ("bottom", probe.central.bottom(), available.bottom()),
    ] {
        assert!(
            (panel - rest).abs() <= 1.0,
            "{label}: central panel {edge} is {panel:.1}, the space left by the sidebar is {rest:.1}"
        );
    }
}

fn assert_no_overflow(probe: &LayoutProbe, label: &str) {
    let screen = probe.screen.expand(1.0);
    for region in &probe.regions {
        if region.in_scroll {
            continue;
        }
        assert!(
            screen.contains_rect(region.rect),
            "{label}: `{}` at {:?} leaves the screen {:?}",
            region.name,
            region.rect,
            probe.screen
        );
    }
}

#[test]
fn panels_fill_the_window_and_nothing_escapes_it() {
    for zoom in ZOOMS {
        let ctx = context(zoom);
        for (width, height) in SIZES {
            for tab in [Tab::Home, Tab::Settings] {
                let mut app = App::headless();
                app.tab = tab;
                let probe = settled(&ctx, &mut app, Vec2::new(width, height), zoom);
                let label = format!("{width:.0}x{height:.0} @ {zoom:.2} {tab:?}");
                assert_panels(&probe, &label);
                assert_no_overflow(&probe, &label);
                println!(
                    "{label}: screen {:.0}x{:.0} pt · sidebar {:.0} pt · central {:.0}x{:.0} pt · stacked {}",
                    probe.screen.width(),
                    probe.screen.height(),
                    probe.sidebar.width(),
                    probe.central.width(),
                    probe.central.height(),
                    probe.stacked
                );
            }
        }
    }
}

#[test]
fn the_scroll_style_is_solid_and_the_headers_share_one_line() {
    let ctx = context(1.0);
    let scroll = ctx.style_of(egui::Theme::Dark).spacing.scroll;
    assert!(!scroll.floating, "scroll bars must take layout space");
    assert_eq!(scroll.bar_width, 10.0);
    assert_eq!(scroll.bar_inner_margin, 8.0);

    for zoom in ZOOMS {
        let ctx = context(zoom);
        for (width, height) in SIZES {
            let mut app = App::headless();
            app.tab = Tab::Home;
            let probe = settled(&ctx, &mut app, Vec2::new(width, height), zoom);
            let label = format!("{width:.0}x{height:.0} @ {zoom:.2}");
            let sidebar = probe.sidebar_rule_y.expect("the sidebar drew its header");
            let page = probe.page_rule_y.expect("the page drew its header");
            assert!(
                (sidebar - page).abs() <= 0.5,
                "{label}: sidebar divider at {sidebar:.1} pt but the page divider at {page:.1} pt"
            );
            let card = region(&probe, "editor card").expect("the editor card measured");
            let counter = probe.counter.expect("the counter row measured");
            assert!(
                counter.bottom() <= card.top() + 0.5,
                "{label}: the counter at {counter:?} is not above the editor card at {card:?}"
            );

            // The status card keeps its 16 px bottom margin.
            let status = probe.status_card.expect("the status card measured");
            let gap = probe.screen.bottom() - status.bottom();
            println!(
                "{label}: status card bottom gap {gap:.1} pt · header divider {page:.1} pt at y {sidebar:.1} pt"
            );
            assert!(
                gap >= 16.0 - 0.5,
                "{label}: the status card ends {gap:.1} pt above the screen bottom"
            );
        }
    }
}

#[test]
fn the_editor_keeps_its_margins_and_its_bar_never_covers_text() {
    let mut measured = 0;
    for zoom in ZOOMS {
        let ctx = context(zoom);
        for (width, height) in SIZES {
            let mut app = App::headless();
            app.tab = Tab::Home;
            // Long enough that the editor's own scroll area shows its solid bar.
            app.text = (0..120)
                .map(|line| format!("Line {line} of a story long enough to scroll."))
                .collect::<Vec<_>>()
                .join("\n");
            let probe = settled(&ctx, &mut app, Vec2::new(width, height), zoom);
            let label = format!("home {width:.0}x{height:.0} @ {zoom:.2}");
            if probe.stacked {
                let editor = probe.editor_bottom.expect("the stacked editor measured");
                let gap = probe.screen.bottom() - editor;
                println!("{label}: stacked, editor bottom gap {gap:.1} pt");
                continue;
            }
            measured += 1;

            let card = region(&probe, "editor card").expect("the editor card measured");
            let text = probe.editor_text.expect("the editor text measured");
            let wrapped = probe.editor_wrap.expect("the editor wrap width measured");
            let inner = probe.editor_inner.expect("the editor scroll area measured");
            let editor_gap = probe.screen.bottom() - probe.editor_bottom.expect("editor bottom");
            let bar = bar_strip(inner);
            println!(
                "{label}: editor bottom gap {editor_gap:.1} pt · text {:.0}x{:.0} pt · wrap {wrapped:.1} pt · card right {:.1} pt",
                text.width(),
                text.height(),
                card.right()
            );
            assert!(
                editor_gap >= 24.0 - 0.5,
                "{label}: the editor ends {editor_gap:.1} pt above the screen bottom"
            );
            // The bar lives inside the text widget, which is inset by the card's
            // padding, so it can never sit on the frame's border.
            assert!(
                bar.right() <= card.right() - theme::CARD_PADDING as f32 * 0.5,
                "{label}: the scroll bar at {bar:?} reaches the card frame at {card:?}"
            );
            assert!(
                text.left() >= card.left() + theme::CARD_PADDING as f32 - 1.0,
                "{label}: the text starts at {:.1} pt, inside the card at {:.1} pt",
                text.left(),
                card.left()
            );
            if wrapped < text.width() - 1.0 {
                // A bar is showing: the text was laid out in the space it leaves.
                assert!(
                    wrapped + 17.0 <= text.width() + 0.5,
                    "{label}: wrapped at {wrapped:.1} pt inside a {:.1} pt box, so the bar overlaps the text",
                    text.width()
                );
            }
            assert!(
                text.right() <= inner.right() + 0.5,
                "{label}: the text at {:?} runs past its content rect {inner:?}",
                text
            );
            let counter = probe.counter.expect("the counter row measured");
            assert!(
                !bar.intersects(counter),
                "{label}: the scroll bar at {bar:?} covers the counter at {counter:?}"
            );
            for name in ["voice card", "output card", "action bar"] {
                if let Some(other) = region(&probe, name) {
                    assert!(
                        !bar.intersects(other),
                        "{label}: the scroll bar at {bar:?} covers `{name}` at {other:?}"
                    );
                }
            }

            // The right column's cards stay inside the space its bar leaves.
            if let (Some(inner), Some(cards)) = (probe.right_inner, region(&probe, "voice card")) {
                assert!(
                    cards.right() <= inner.right() + 0.5,
                    "{label}: the voice card at {:?} runs under the bar to {:.1} pt",
                    cards,
                    inner.right()
                );
            }
        }
    }
    assert!(measured > 0, "no two-column case was exercised");
}

#[test]
fn settings_scroll_ends_at_the_last_card() {
    for zoom in ZOOMS {
        let ctx = context(zoom);
        for (width, height) in SIZES {
            let mut app = App::headless();
            app.tab = Tab::Settings;
            let probe = settled(&ctx, &mut app, Vec2::new(width, height), zoom);
            let label = format!("settings {width:.0}x{height:.0} @ {zoom:.2}");
            let content = probe.content_height.expect("settings measured its content");
            let viewport = probe
                .viewport_height
                .expect("settings measured its viewport");
            let inner = probe
                .settings_inner
                .expect("settings measured its inner rect");
            println!(
                "{label}: content {content:.1} pt · viewport {viewport:.1} pt · bar room to {:.1} pt",
                inner.right()
            );
            // Every section the spec names is on the page.
            for name in [
                "Appearance",
                "Folders",
                "Audio",
                "Performance",
                "Network",
                "About",
            ] {
                assert!(
                    probe.sections.contains(&name),
                    "{label}: the `{name}` section is missing, drew {:?}",
                    probe.sections
                );
            }

            // The solid bar never sits on any measured card or row.
            let bar = bar_strip(inner);
            for region in &probe.regions {
                assert!(
                    !bar.intersects(region.rect),
                    "{label}: the scroll bar at {bar:?} covers `{}` at {:?}",
                    region.name,
                    region.rect
                );
                if region.in_scroll {
                    assert!(
                        region.rect.right() <= inner.right() + 0.5,
                        "{label}: `{}` at {:?} runs past the content edge {:.1} pt",
                        region.name,
                        region.rect,
                        inner.right()
                    );
                }
            }

            // Scroll as far as the wheel goes and compare with the exact maximum:
            // content plus the one 24 px bottom padding, never a viewport filler.
            let center = probe.screen.center();
            frame(
                &ctx,
                &mut app,
                Vec2::new(width, height),
                zoom,
                vec![Event::PointerMoved(center)],
            );
            let mut offset = probe.scroll_offset.unwrap_or(0.0);
            // The content height is read from the frame the offset comes from:
            // the scroll bar narrows the column on the first scrolled frame, so
            // a few long hints wrap one line taller then and stay that way.
            let mut late = probe;
            for _ in 0..8 {
                late = frame(
                    &ctx,
                    &mut app,
                    Vec2::new(width, height),
                    zoom,
                    with_wheel(center, -4000.0),
                );
                offset = late.scroll_offset.unwrap_or(0.0);
            }
            let content = late.content_height.unwrap_or(content);
            let viewport = late.viewport_height.unwrap_or(viewport);
            let wanted = (content + theme::SPACE_5 - viewport).max(0.0);
            println!("{label}: scrolled to {offset:.1} pt, maximum {wanted:.1} pt");
            assert!(
                (offset - wanted).abs() <= 1.5,
                "{label}: scrolling stopped at {offset:.1} pt, but content {content:.1} + 24 - viewport {viewport:.1} is {wanted:.1} pt"
            );
        }
    }
}

/// One settled page, with the form rows and cards it recorded while drawing.
fn measured(
    ctx: &egui::Context,
    app: &mut App,
    size: Vec2,
) -> (LayoutProbe, Vec<widgets::FormRow>, Vec<(Rect, Rect)>) {
    let probe = settled(ctx, app, size, 1.0);
    (probe, widgets::form_rows(ctx), widgets::cards(ctx))
}

#[test]
fn form_rows_stay_bounded_by_their_label_block() {
    let ctx = context(1.0);
    let mut cases = 0;
    for (width, height) in SIZES {
        for tab in [Tab::Settings, Tab::Captions] {
            let mut app = App::headless();
            app.tab = tab;
            let (_, rows, _) = measured(&ctx, &mut app, Vec2::new(width, height));
            let label = format!("{tab:?} {width:.0}x{height:.0}");
            assert!(!rows.is_empty(), "{label}: no form rows were drawn");
            let mut tallest = 0.0_f32;
            let mut worst_centre = 0.0_f32;
            for row in &rows {
                let limit = row.label_height.max(theme::CONTROL_HEIGHT) + 24.0;
                assert!(
                    row.row.height() <= limit + 0.5,
                    "{label}: a row for a {:.1} pt label block is {:.1} pt tall, the limit is {limit:.1} pt",
                    row.label_height,
                    row.row.height()
                );
                let label_centre = row.row.top() + row.label_height / 2.0;
                let offset = (row.control.center().y - label_centre).abs();
                assert!(
                    offset <= 24.0,
                    "{label}: the control centre is {offset:.1} pt from the label block centre"
                );
                assert!(
                    row.control.center().y >= row.row.top() - 0.5
                        && row.control.center().y <= row.row.bottom() + 0.5,
                    "{label}: the control at {:?} left its row {}",
                    row.control,
                    format_args!("{:?}", row.row)
                );
                tallest = tallest.max(row.row.height());
                worst_centre = worst_centre.max(offset);
            }
            println!(
                "{label}: {} form rows · tallest {tallest:.1} pt · worst control offset from label centre {worst_centre:.1} pt",
                rows.len()
            );
            cases += 1;
        }
    }
    assert!(cases == 6, "{cases} cases measured, expected 6");
}

#[test]
fn cards_are_sized_by_their_content() {
    let ctx = context(1.0);
    for (width, height) in SIZES {
        for tab in [Tab::Settings, Tab::Captions] {
            let mut app = App::headless();
            app.tab = tab;
            let (probe, rows, cards) = measured(&ctx, &mut app, Vec2::new(width, height));
            let label = format!("{tab:?} {width:.0}x{height:.0}");
            let inner = probe
                .settings_inner
                .unwrap_or_else(|| panic!("{label}: the page measured no inner rect"));
            let content_height = probe
                .content_height
                .unwrap_or_else(|| panic!("{label}: the page measured no content height"));
            assert!(!cards.is_empty(), "{label}: no card measured its content");
            for (outer, content) in &cards {
                let padding = outer.height() - content.height();
                let top = content.top() - outer.top();
                let bottom = outer.bottom() - content.bottom();
                // 16 px of margin, and the 1 px border is drawn inside it.
                let pad = theme::CARD_PADDING as f32;
                assert!(
                    padding >= 2.0 * pad - 1.0 && padding <= 2.0 * pad + 2.0 + 1.0,
                    "{label}: card {outer:?} is {padding:.1} pt taller than its content {content:?}"
                );
                assert!(
                    top >= pad - 0.5 && top <= pad + 1.5 && bottom >= pad - 0.5 && bottom <= pad + 1.5,
                    "{label}: card padding is {top:.1} pt above and {bottom:.1} pt below its content"
                );
                // Nothing is clipped: each card sits inside the scroll content.
                assert!(
                    outer.top() >= inner.top() - 0.5,
                    "{label}: a card at {:?} starts above the scroll area {inner:?}",
                    outer
                );
                assert!(
                    outer.bottom() - inner.top() <= content_height + 0.5,
                    "{label}: a card ending {:.1} pt into the content runs past its {content_height:.1} pt",
                    outer.bottom() - inner.top()
                );
            }
            let end = if tab == Tab::Captions {
                region(&probe, "captions export").map(|rect| rect.bottom())
            } else {
                cards.last().map(|(outer, _)| outer.bottom())
            }
            .unwrap_or_else(|| panic!("{label}: the page measured no last item"));
            println!(
                "{label}: {} cards · last item ends {:.1} pt into {content_height:.1} pt of content · {} form rows",
                cards.len(),
                end - inner.top(),
                rows.len()
            );
            assert!(
                (content_height - (end - inner.top())).abs() <= 1.5,
                "{label}: the content ends at {content_height:.1} pt but the last item ends at {:.1} pt",
                end - inner.top()
            );
        }
    }
}

/// A Captions page with one synthetic export, so the parts that need cue data
/// (the preview list) are actually laid out instead of showing the empty state.
fn seeded_captions_app() -> App {
    use crate::caption::manifest::{ChunkTiming, Entry, Manifest};

    let chunks: Vec<ChunkTiming> = (0..40)
        .map(|index| ChunkTiming {
            text: format!("Line {index} of the story keeps a few words here."),
            start_s: index as f64 * 2.0,
            end_s: index as f64 * 2.0 + 1.9,
            paragraph_end: index % 4 == 3,
        })
        .collect();
    let manifest = Manifest::new(
        std::path::PathBuf::from("C:/tmp/story.mp3"),
        48_000,
        80.0,
        "seed",
        "af_heart",
        1.0,
        chunks,
    );
    let path = std::path::PathBuf::from("C:/tmp/seed-manifest.json");
    let mut app = App::headless();
    app.tab = Tab::Captions;
    app.caption_tab.entries = vec![Entry {
        manifest,
        path: path.clone(),
    }];
    app.caption_tab.selected = Some(path);
    app.captions_stale = false;
    app
}

#[test]
fn captions_shows_every_part_inside_its_scroll_content() {
    let ctx = context(1.0);
    for (width, height) in SIZES {
        let mut app = seeded_captions_app();
        let (probe, rows, _) = measured(&ctx, &mut app, Vec2::new(width, height));
        let label = format!("captions {width:.0}x{height:.0}");
        let inner = probe
            .settings_inner
            .expect("captions measured its inner rect");
        let content_height = probe.content_height.expect("captions measured its content");
        for name in [
            "captions source",
            "captions text",
            "captions cues",
            "captions timeline",
            "captions destination",
            "captions export",
        ] {
            let rect =
                region(&probe, name).unwrap_or_else(|| panic!("{label}: `{name}` was not drawn"));
            assert!(
                rect.top() >= inner.top() - 0.5
                    && rect.bottom() - inner.top() <= content_height + 0.5,
                "{label}: `{name}` at {rect:?} is outside the scroll content {inner:?} + {content_height:.1} pt"
            );
        }
        let cues = region(&probe, "captions cues").expect("the cues card measured");
        let in_cues = rows
            .iter()
            .filter(|row| cues.contains_rect(row.control))
            .count();
        assert!(
            in_cues >= 4,
            "{label}: the cues card holds {in_cues} form rows, expected the four cue settings"
        );
        let export = region(&probe, "captions export").expect("the export button measured");
        // The timeline keeps its own 320 pt pane: a card that only reached its
        // header would mean the cue list collapsed to nothing.
        let timeline = region(&probe, "captions timeline").expect("the timeline card measured");
        assert!(
            timeline.height() >= 300.0,
            "{label}: the timeline card is {:.1} pt tall, so its cue list did not render",
            timeline.height()
        );
        println!(
            "{label}: source/text/cues/timeline/destination/export all inside {content_height:.1} pt of content · cues rows {in_cues} · timeline {:.0} pt · export button {:.0}x{:.0} pt",
            timeline.height(),
            export.width(),
            export.height()
        );
    }
}

#[test]
fn production_and_benchmark_share_the_scroll_contract() {
    for zoom in ZOOMS {
        for (width, height) in TARGET_SIZES {
            for tab in [Tab::Production, Tab::Benchmark] {
                // A fresh context per case: a ScrollArea id remembers its offset
                // across frames, and this test wants the top of every page.
                let ctx = context(zoom);
                let mut app = App::headless();
                app.tab = tab;
                let probe = settled(&ctx, &mut app, Vec2::new(width, height), zoom);
                let label = format!("{tab:?} {width:.0}x{height:.0} @ {zoom:.2}");
                assert_panels(&probe, &label);

                let inner = probe
                    .settings_inner
                    .unwrap_or_else(|| panic!("{label}: no scroll viewport measured"));
                let content = probe
                    .content_height
                    .unwrap_or_else(|| panic!("{label}: no content height measured"));
                let viewport = probe
                    .viewport_height
                    .unwrap_or_else(|| panic!("{label}: no viewport height measured"));
                assert!(
                    !probe.regions.is_empty(),
                    "{label}: the page drew no regions"
                );
                for region in &probe.regions {
                    assert!(
                        region.rect.left() >= inner.left() - 1.0
                            && region.rect.right() <= inner.right() + 1.0,
                        "{label}: `{}` at {:?} leaves the content width {:?}",
                        region.name,
                        region.rect,
                        inner
                    );
                    assert!(
                        region.rect.top() >= inner.top() - 1.0
                            && region.rect.bottom() - inner.top() <= content + 2.0,
                        "{label}: `{}` at {:?} leaves the scroll content {content:.1} pt",
                        region.name,
                        region.rect
                    );
                }

                let center = probe.screen.center();
                frame(
                    &ctx,
                    &mut app,
                    Vec2::new(width, height),
                    zoom,
                    vec![Event::PointerMoved(center)],
                );
                let mut late = probe;
                for _ in 0..8 {
                    late = frame(
                        &ctx,
                        &mut app,
                        Vec2::new(width, height),
                        zoom,
                        with_wheel(center, -4000.0),
                    );
                }
                let offset = late.scroll_offset.unwrap_or(0.0);
                let wanted = (late.content_height.unwrap_or(content)
                    - late.viewport_height.unwrap_or(viewport))
                .max(0.0);
                assert!(
                    (offset - wanted).abs() <= 2.0,
                    "{label}: scrolling stopped at {offset:.1} pt, expected {wanted:.1} pt"
                );
                println!(
                    "{label}: content {content:.1} pt · viewport {viewport:.1} pt · scrolled {offset:.1} pt"
                );
            }
        }
    }
}

#[test]
fn floating_windows_fit_the_smallest_viewports() {
    for zoom in ZOOMS {
        let ctx = context(zoom);
        for (width, height) in TARGET_SIZES {
            let mut app = App::headless();
            app.import.open = true;
            app.reddit_intro_open = true;
            let probe = settled(&ctx, &mut app, Vec2::new(width, height), zoom);
            let label = format!("overlays {width:.0}x{height:.0} @ {zoom:.2}");
            assert!(
                probe.overlay_rects.len() >= 2,
                "{label}: expected the Import and onboarding windows, got {:?}",
                probe.overlay_rects
            );
            let screen = probe.screen.expand(1.0);
            for (name, rect) in &probe.overlay_rects {
                assert!(
                    rect.width() > 120.0 && rect.height() > 80.0,
                    "{label}: `{name}` collapsed to {rect:?}"
                );
                assert!(
                    screen.contains_rect(*rect),
                    "{label}: `{name}` at {rect:?} leaves the screen {:?}",
                    probe.screen
                );
            }
            println!("{label}: {:?}", probe.overlay_rects);
        }
    }
}

#[test]
fn home_editor_fills_the_page() {
    let ctx = context(1.0);
    for (width, height) in [(1280.0, 720.0), (1920.0, 1080.0)] {
        let mut app = App::headless();
        app.tab = Tab::Home;
        let probe = settled(&ctx, &mut app, Vec2::new(width, height), 1.0);
        let label = format!("home {width:.0}x{height:.0}");
        assert!(
            !probe.stacked,
            "{label}: the page stacked, so there is no side column to measure"
        );
        let inner = probe
            .editor_inner
            .expect("the editor measured its inner rect");
        let room = probe.screen.height() - 160.0;
        println!(
            "{label}: editor {:.1} pt tall · viewport minus 160 pt is {room:.1} pt",
            inner.height()
        );
        assert!(
            inner.height() >= room - 0.5,
            "{label}: the editor is {:.1} pt tall, it must fill the page less 160 pt ({room:.1} pt)",
            inner.height()
        );
    }
}

#[test]
fn captions_scroll_ends_at_the_export_button() {
    let zoom = 1.0;
    let ctx = context(zoom);
    let size = Vec2::new(900.0, 600.0);
    let mut app = App::headless();
    app.tab = Tab::Captions;
    let probe = settled(&ctx, &mut app, size, zoom);
    let content = probe.content_height.expect("captions measured its content");
    let viewport = probe
        .viewport_height
        .expect("captions measured its viewport");
    let center = probe.screen.center();
    frame(
        &ctx,
        &mut app,
        size,
        zoom,
        vec![Event::PointerMoved(center)],
    );
    let mut offset = probe.scroll_offset.unwrap_or(0.0);
    for _ in 0..8 {
        offset = frame(&ctx, &mut app, size, zoom, with_wheel(center, -4000.0))
            .scroll_offset
            .unwrap_or(0.0);
    }
    let wanted = (content + theme::PAGE_PADDING as f32 - viewport).max(0.0);
    println!(
        "captions 900x600: content {content:.1} pt · viewport {viewport:.1} pt · scrolled to {offset:.1} pt, maximum {wanted:.1} pt"
    );
    // Painting, not layout: the column's clip has to keep covering the viewport
    // after scrolling. If it is taken from the content cursor it ends above the
    // fold and every widget below it is culled, while the content height, the
    // scroll bar and the measured rects all still look right.
    let clip = widgets::column_clips(&ctx)
        .last()
        .copied()
        .expect("captions drew no page column");
    println!("captions 900x600: column clip after scrolling {clip:?}");
    assert!(
        clip.height() >= viewport - 1.0,
        "the column clip {clip:?} is {:.1} pt tall after scrolling, but the viewport is {viewport:.1} pt",
        clip.height()
    );
    assert!(
        (offset - wanted).abs() <= 1.5,
        "captions: scrolling stopped at {offset:.1} pt, but {content:.1} + 24 - {viewport:.1} is {wanted:.1} pt"
    );
}

#[test]
fn settings_overflow_scrolls_at_900x600() {
    let zoom = 1.0;
    let ctx = context(zoom);
    let size = Vec2::new(900.0, 600.0);
    let mut app = App::headless();
    app.tab = Tab::Settings;

    let probe = settled(&ctx, &mut app, size, zoom);
    let content = probe.content_height.expect("settings measured its content");
    let viewport = probe
        .viewport_height
        .expect("settings measured its viewport");
    assert!(
        content > viewport,
        "the settings page is {content:.1} pt tall but the viewport is {viewport:.1} pt"
    );

    let center = probe.screen.center();
    // Hover first, then the wheel: egui only scrolls the area under the pointer.
    frame(
        &ctx,
        &mut app,
        size,
        zoom,
        vec![Event::PointerMoved(center)],
    );
    let before = frame(
        &ctx,
        &mut app,
        size,
        zoom,
        vec![Event::PointerMoved(center)],
    )
    .scroll_offset
    .unwrap_or(0.0);
    let mut after = before;
    for _ in 0..2 {
        after = frame(&ctx, &mut app, size, zoom, with_wheel(center, -240.0))
            .scroll_offset
            .unwrap_or(0.0);
    }
    println!("settings 900x600: wheel moved the page from {before:.1} pt to {after:.1} pt");
    assert!(
        after > before,
        "the wheel did not scroll the settings page: {before:.1} -> {after:.1}"
    );
}

#[test]
fn the_intro_note_stores_do_not_show_again_the_moment_it_is_ticked() {
    let ctx = context(1.0);
    let mut app = App::headless();
    app.reddit_intro_open = true;

    // Unticked: opening the note and closing it must not silence it for good.
    for _ in 0..3 {
        frame(&ctx, &mut app, Vec2::new(1280.0, 720.0), 1.0, Vec::new());
    }
    assert!(
        !app.cfg.network.reddit_intro_dismissed,
        "the note silenced itself without the box being ticked"
    );

    // Ticked: stored at once, so it never returns even when the window is
    // closed with its X rather than with a button.
    app.reddit_intro_remember = true;
    for _ in 0..3 {
        frame(&ctx, &mut app, Vec2::new(1280.0, 720.0), 1.0, Vec::new());
    }
    assert!(
        app.reddit_intro_remember,
        "the box reset itself between frames, so a click could never be kept"
    );
    assert!(
        app.cfg.network.reddit_intro_dismissed,
        "ticking the box did not store the choice"
    );
    assert!(
        !app.cfg.network.wants_reddit_intro(),
        "the note would still open on the next start"
    );

    // Unticking gives it back.
    app.reddit_intro_remember = false;
    for _ in 0..3 {
        frame(&ctx, &mut app, Vec2::new(1280.0, 720.0), 1.0, Vec::new());
    }
    assert!(
        !app.cfg.network.reddit_intro_dismissed,
        "unticking the box left the choice stored"
    );
}

#[test]
fn adding_the_reddit_api_scrolls_settings_down_to_the_network_section() {
    let zoom = 1.0;
    let ctx = context(zoom);
    let size = Vec2::new(900.0, 600.0);
    let mut app = App::headless();
    app.tab = Tab::Settings;

    let start = settled(&ctx, &mut app, size, zoom)
        .scroll_offset
        .unwrap_or(0.0);
    assert!(
        start.abs() < 0.5,
        "settings did not open at the top: {start:.1} pt"
    );

    app.settings_jump_network = true;
    let jumped = settled(&ctx, &mut app, size, zoom)
        .scroll_offset
        .expect("settings recorded its scroll offset");
    assert!(
        jumped > 100.0,
        "the note's button asked for the Network section, but the page only moved {jumped:.1} pt"
    );
    assert!(
        !app.settings_jump_network,
        "the scroll request should be consumed once"
    );
    println!("settings 900x600: the intro note scrolled the page to {jumped:.1} pt");
}

/// A single key press on its own frame.
///
/// `key_pressed` is only true on the frame the press arrives, so every shortcut
/// gets a fresh pass of the real draw code with exactly one event.
fn key_frame(
    ctx: &egui::Context,
    app: &mut App,
    physical: Vec2,
    zoom: f32,
    key: egui::Key,
    modifiers: Modifiers,
) {
    static CLOCK: AtomicU64 = AtomicU64::new(0);
    let tick = CLOCK.fetch_add(1, Ordering::Relaxed);
    app.probe = Some(LayoutProbe::default());
    let input = RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, physical / zoom)),
        events: vec![
            // egui learns modifier state from this event, not from a raw field.
            Event::ModifiersChanged(modifiers),
            Event::Key {
                key,
                physical_key: Some(key),
                pressed: true,
                repeat: false,
                modifiers,
            },
        ],
        time: Some(tick as f64 * 0.05),
        ..Default::default()
    };
    let mut output = ctx.run_ui(input, |ui| app.draw(ui));
    output.textures_delta.clear();
    app.probe.take();
}

#[test]
fn keyboard_shortcuts_reach_every_page_and_close_the_floating_workflows() {
    let zoom = 1.0;
    let ctx = context(zoom);
    let size = Vec2::new(1280.0, 720.0);
    let mut app = App::headless();

    for (key, tab) in [
        (egui::Key::Num2, Tab::Captions),
        (egui::Key::Num3, Tab::Production),
        (egui::Key::Num4, Tab::Benchmark),
        (egui::Key::Num5, Tab::Settings),
        (egui::Key::Num1, Tab::Home),
    ] {
        key_frame(&ctx, &mut app, size, zoom, key, Modifiers::CTRL);
        assert_eq!(app.tab, tab, "Ctrl+{key:?} did not switch pages");
        // Let the page the shortcut opened settle before the next one.
        frame(&ctx, &mut app, size, zoom, Vec::new());
    }

    // A bare number is typing, not navigation.
    let tab = app.tab;
    key_frame(&ctx, &mut app, size, zoom, egui::Key::Num3, Modifiers::NONE);
    assert_eq!(app.tab, tab, "a number without Ctrl switched pages");

    app.import.open = true;
    app.reddit_intro_open = true;
    key_frame(
        &ctx,
        &mut app,
        size,
        zoom,
        egui::Key::Escape,
        Modifiers::NONE,
    );
    assert!(!app.import.open, "Escape left the import window open");
    assert!(!app.reddit_intro_open, "Escape left the start-up note open");
}
