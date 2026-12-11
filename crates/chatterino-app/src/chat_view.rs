//! Draws a channel's messages with emote and badge images.
//!
//! Ported from `messages/layouts/MessageLayoutContainer.cpp`: elements flow
//! left to right and wrap; each line is as tall as its tallest element and
//! elements sit on the line's bottom; emotes count 4 px less toward the
//! line height ("compact emotes") and hang 2 px lower; messages have 8 px
//! side and 4 px top/bottom margins.
//!
//! Only messages in view are painted. Layouts are cached per message and
//! redone when the width, the screen scale, or a loaded image changes.

use std::collections::HashMap;
use std::sync::Arc;

use chatterino_core::highlights::Rgba;
use chatterino_core::{Channel, MENTIONS_CHANNEL, Message, MessageKind, Rgb, Word};
use chatterino_providers::ImageSet;
use eframe::egui::{self, Color32, FontId, Galley, Pos2, Rect, Sense, Vec2, pos2, vec2};

use crate::emotes::Badges;
use crate::images::ImageStore;

/// The `timestampFormat` setting's default, Qt `h:mm`: 24-hour, no leading
/// zero on the hour.
const TIMESTAMP_FORMAT: &str = "%-H:%M";
const TEXT_SIZE: f32 = 13.0;
const MARGIN_X: f32 = 8.0;
const MARGIN_Y: f32 = 4.0;
const COMPACT_EMOTES_OFFSET: f32 = 4.0;
const TIMESTAMP_COLOR: Color32 = Color32::from_gray(120);
const TEXT_COLOR: Color32 = Color32::from_gray(225);
const SYSTEM_COLOR: Color32 = Color32::from_gray(150);
const DISABLED_COLOR: Color32 = Color32::from_gray(95);
/// Stale layouts redone per frame outside the visible area.
const RELAYOUT_BUDGET: usize = 50;

enum Item {
    Text {
        pos: Pos2,
        galley: Arc<Galley>,
    },
    /// An emote or badge; several URLs for zero-width layers.
    Image {
        rect: Rect,
        layers: Vec<(String, Vec2)>,
        tooltip: Tooltip,
        dim: bool,
    },
}

/// What hovering an emote or badge shows: for each entry, an image (URL)
/// and text, like Chatterino's `TooltipWidget` entries.
type Tooltip = Vec<(Option<String>, String)>;

struct Layout {
    /// What it was laid out for; redone when this changes.
    key: (u32, u64),
    /// The message's `disabled` and `deleted` flags, which can change
    /// after it arrives (timeouts, deletions).
    state: (bool, bool),
    height: f32,
    /// The highlight color blended over the background, if any.
    highlight: Option<Color32>,
    items: Vec<Item>,
}

/// Per-channel layout caches.
#[derive(Default)]
pub struct ChatView {
    /// Laid-out messages by split, then by message seq.
    splits: HashMap<u64, HashMap<u64, Layout>>,
}

impl ChatView {
    /// Forgets the layouts of splits that were closed.
    pub fn retain(&mut self, splits: &std::collections::HashSet<u64>) {
        self.splits.retain(|id, _| splits.contains(id));
    }

    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        split: u64,
        channel: &Channel,
        images: &mut ImageStore,
        badges: &Badges,
        badge_generation: u64,
    ) {
        let cache = self.splits.entry(split).or_default();
        // Forget messages that scrolled out of the history.
        if let Some(first) = channel.messages.front() {
            cache.retain(|seq, _| *seq >= first.seq);
        }

        egui::ScrollArea::vertical()
            .id_salt(("chat", split))
            .auto_shrink(false)
            .stick_to_bottom(true)
            .show_viewport(ui, |ui, viewport| {
                let width = ui.available_width();
                let ppp = ui.ctx().pixels_per_point();
                let key = (
                    (width * 4.0) as u32 ^ (((ppp * 100.0) as u32) << 20),
                    images.generation.wrapping_add(badge_generation << 32),
                );
                let mut ctx = LayoutCtx {
                    ui,
                    images,
                    badges,
                    channel: &channel.name,
                    // Channel::shouldIgnoreHighlights
                    ignore_highlights: channel.is_special(),
                    // ChannelView: MessageElementFlag::ChannelName
                    show_channel_name: channel.name == MENTIONS_CHANNEL,
                    width,
                    ppp,
                };

                // Lay out what's missing and what's in view; other stale
                // layouts keep their old height for a few frames.
                let mut budget = RELAYOUT_BUDGET;
                let mut top = 0.0;
                let mut tops = Vec::with_capacity(channel.messages.len());
                for msg in &channel.messages {
                    let redo = match cache.get(&msg.seq) {
                        None => true,
                        // A timeout or deletion changes how it looks right away.
                        Some(l) if l.state != (msg.disabled, msg.deleted) => true,
                        Some(l) if l.key != key => {
                            let visible = top <= viewport.max.y + 200.0
                                && top + l.height >= viewport.min.y - 200.0;
                            if visible {
                                true
                            } else if budget > 0 {
                                budget -= 1;
                                true
                            } else {
                                false
                            }
                        }
                        Some(_) => false,
                    };
                    if redo {
                        let layout = ctx.layout(msg, key);
                        cache.insert(msg.seq, layout);
                    }
                    tops.push(top);
                    top += cache[&msg.seq].height;
                }
                if budget == 0 {
                    ctx.ui.ctx().request_repaint();
                }

                let (rect, response) = ctx.ui.allocate_exact_size(vec2(width, top), Sense::hover());
                let painter = ctx.ui.painter_at(ctx.ui.clip_rect());
                let time = ctx.ui.input(|i| i.time);
                let hover = response.hover_pos();
                let mut tooltip = None;
                let mut animated = false;

                for (msg, msg_top) in channel.messages.iter().zip(tops) {
                    let layout = &cache[&msg.seq];
                    if msg_top + layout.height < viewport.min.y || msg_top > viewport.max.y {
                        continue;
                    }
                    let origin = rect.min + vec2(0.0, msg_top);
                    if let Some(color) = layout.highlight {
                        // blendColors: the highlight's alpha over the background.
                        painter.rect_filled(
                            Rect::from_min_size(origin, vec2(width, layout.height)),
                            0.0,
                            color,
                        );
                    }
                    for item in &layout.items {
                        match item {
                            Item::Text { pos, galley } => {
                                painter.galley(origin + pos.to_vec2(), galley.clone(), TEXT_COLOR);
                            }
                            Item::Image {
                                rect: r,
                                layers,
                                tooltip: tip,
                                dim,
                            } => {
                                let r = r.translate(origin.to_vec2());
                                let tint = if *dim {
                                    Color32::from_white_alpha(90)
                                } else {
                                    Color32::WHITE
                                };
                                // Layers are centered on each other (LayeredEmoteElement).
                                for (url, size) in layers {
                                    if let Some(img) = ctx.images.get(url) {
                                        animated |= img.is_animated();
                                        painter.image(
                                            img.frame_at(time),
                                            Rect::from_center_size(r.center(), *size),
                                            Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                                            tint,
                                        );
                                    }
                                }
                                if hover.is_some_and(|p| r.contains(p)) && !tip.is_empty() {
                                    tooltip = Some(tip);
                                }
                            }
                        }
                    }
                }
                if animated {
                    ctx.ui
                        .ctx()
                        .request_repaint_after(std::time::Duration::from_millis(16));
                }
                // Drawn directly rather than with egui's tooltips, which
                // wait for the pointer and content to stop moving, and chat
                // keeps scrolling.
                if let (Some(tip), Some(pointer)) = (tooltip, hover) {
                    show_tooltip(ctx.ui.ctx(), ctx.images, pointer, tip);
                }
                drop(response);
            });
    }
}

struct LayoutCtx<'a> {
    ui: &'a mut egui::Ui,
    images: &'a mut ImageStore,
    badges: &'a Badges,
    channel: &'a str,
    ignore_highlights: bool,
    show_channel_name: bool,
    width: f32,
    ppp: f32,
}

/// One element waiting for its line to finish.
struct Pending {
    x: f32,
    size: Vec2,
    compact: bool,
    item: Item,
}

struct Lines {
    max_width: f32,
    x: f32,
    y: f32,
    space: f32,
    line: Vec<Pending>,
    items: Vec<Item>,
}

impl Lines {
    fn add(&mut self, size: Vec2, compact: bool, trailing_space: bool, item: Item) {
        if self.x > 0.0 && self.x + size.x > self.max_width {
            self.break_line();
        }
        self.line.push(Pending {
            x: self.x,
            size,
            compact,
            item,
        });
        self.x += size.x;
        if trailing_space {
            self.x += self.space;
        }
    }

    /// `MessageLayoutContainer::breakLine`: bottom-align the line.
    fn break_line(&mut self) {
        let height = self
            .line
            .iter()
            .map(|p| {
                p.size.y
                    - if p.compact {
                        COMPACT_EMOTES_OFFSET
                    } else {
                        0.0
                    }
            })
            .fold(0.0, f32::max);
        for p in self.line.drain(..) {
            let extra = if p.compact {
                COMPACT_EMOTES_OFFSET / 2.0
            } else {
                0.0
            };
            let pos = pos2(MARGIN_X + p.x, self.y + height - p.size.y + extra);
            self.items.push(match p.item {
                Item::Text { galley, .. } => Item::Text { pos, galley },
                Item::Image {
                    layers,
                    tooltip,
                    dim,
                    ..
                } => Item::Image {
                    rect: Rect::from_min_size(pos, p.size),
                    layers,
                    tooltip,
                    dim,
                },
            });
        }
        self.x = 0.0;
        self.y += height;
    }
}

impl LayoutCtx<'_> {
    fn galley(&self, text: String, color: Color32) -> Arc<Galley> {
        self.ui
            .painter()
            .layout_no_wrap(text, FontId::proportional(TEXT_SIZE), color)
    }

    fn text(&self, lines: &mut Lines, text: &str, color: Color32, trailing_space: bool) {
        let galley = self.galley(text.to_owned(), color);
        if galley.size().x <= lines.max_width {
            lines.add(galley.size(), false, trailing_space, text_item(galley));
            return;
        }
        // A word wider than the line is split by characters.
        let mut chunk = String::new();
        for ch in text.chars() {
            chunk.push(ch);
            let width = self.galley(chunk.clone(), color).size().x;
            if width > lines.max_width - lines.x && chunk.chars().count() > 1 {
                chunk.pop();
                let galley = self.galley(std::mem::take(&mut chunk), color);
                lines.add(galley.size(), false, false, text_item(galley));
                lines.break_line();
                chunk.push(ch);
            }
        }
        let galley = self.galley(chunk, color);
        lines.add(galley.size(), false, trailing_space, text_item(galley));
    }

    /// The URL to draw and the size it takes up: the loaded image's size
    /// times its scale, or the expected size until it loads.
    fn image(&mut self, set: &ImageSet) -> Option<(String, Vec2)> {
        let image = set.best_for(self.ppp)?;
        let size = match self.images.get(&image.url) {
            Some(loaded) => vec2(
                loaded.size[0] as f32 * image.scale,
                loaded.size[1] as f32 * image.scale,
            ),
            None => vec2(set.size[0], set.size[1]),
        };
        Some((image.url.clone(), size))
    }

    fn layout(&mut self, msg: &Message, key: (u32, u64)) -> Layout {
        let space = self.galley(" ".into(), TEXT_COLOR).size().x;
        let mut lines = Lines {
            max_width: (self.width - 2.0 * MARGIN_X).max(20.0),
            x: 0.0,
            y: MARGIN_Y,
            space,
            line: Vec::new(),
            items: Vec::new(),
        };
        let dim = msg.disabled;
        let text_color = if dim { DISABLED_COLOR } else { TEXT_COLOR };

        // MessageBuilder::appendChannelName, shown in /mentions.
        if self.show_channel_name && !msg.channel.is_empty() && !msg.channel.starts_with('/') {
            self.text(&mut lines, &format!("#{}", msg.channel), SYSTEM_COLOR, true);
        }
        let time = msg.time.format(TIMESTAMP_FORMAT).to_string();
        self.text(&mut lines, &time, TIMESTAMP_COLOR, true);

        if msg.kind == MessageKind::System {
            for word in &msg.words {
                if let Word::Text(t) = word {
                    self.text(&mut lines, t, SYSTEM_COLOR, true);
                }
            }
        } else {
            self.badges(&mut lines, msg, dim);
            let name_color = if dim {
                DISABLED_COLOR
            } else {
                rgb(msg.name_color)
            };
            if let Some(to) = &msg.whisper_to {
                // appendUsername for a received whisper: `sender -> me:`.
                self.text(&mut lines, &msg.display_name, name_color, true);
                self.text(&mut lines, "->", SYSTEM_COLOR, true);
                self.text(&mut lines, &format!("{to}:"), text_color, true);
            } else if msg.is_action {
                self.text(&mut lines, &msg.display_name, name_color, true);
            } else {
                let name = format!("{}:", msg.display_name);
                self.text(&mut lines, &name, name_color, true);
                if let Some(parent) = &msg.reply_to {
                    self.text(&mut lines, &format!("↪ @{parent}"), SYSTEM_COLOR, true);
                }
            }
            let body_color = if msg.is_action {
                name_color
            } else {
                text_color
            };
            if msg.deleted {
                self.text(&mut lines, "<message deleted>", text_color, true);
            } else {
                self.words(&mut lines, &msg.words, body_color, dim);
            }
        }

        lines.break_line();
        Layout {
            key,
            state: (msg.disabled, msg.deleted),
            height: lines.y + MARGIN_Y,
            highlight: msg
                .highlight_color
                .filter(|_| msg.highlighted && !self.ignore_highlights)
                .map(rgba),
            items: lines.items,
        }
    }

    fn badges(&mut self, lines: &mut Lines, msg: &Message, dim: bool) {
        for badge in &msg.badges {
            let Some(image) = self.badges.get(self.channel, &badge.name, &badge.version) else {
                continue;
            };
            let image = image.clone();
            let Some((url, size)) = self.image(&image.images) else {
                continue;
            };
            let large = image.images.best_for(3.0).map(|i| i.url.clone());
            let item = Item::Image {
                rect: Rect::NOTHING,
                layers: vec![(url, size)],
                tooltip: vec![(large, badge_tooltip(&image.title, badge, msg))],
                dim,
            };
            lines.add(size, false, true, item);
        }
    }

    fn words(&mut self, lines: &mut Lines, words: &[Word], color: Color32, dim: bool) {
        for word in words {
            match word {
                Word::Text(t) => self.text(lines, t, color, true),
                Word::Emote {
                    emote,
                    layers,
                    trailing_space,
                } => {
                    let mut drawn = Vec::new();
                    let mut size = Vec2::ZERO;
                    // The emote gets a large image and its full description;
                    // zero-width layers a small image and their name.
                    let large = emote.images.best_for(3.0).map(|i| i.url.clone());
                    let mut tooltip = vec![(large, emote.tooltip.clone())];
                    if let Some((url, s)) = self.image(&emote.images) {
                        size = size.max(s);
                        drawn.push((url, s));
                    }
                    for layer in layers {
                        if let Some((url, s)) = self.image(&layer.images) {
                            size = size.max(s);
                            drawn.push((url, s));
                        }
                        let small = layer.images.best_for(1.0).map(|i| i.url.clone());
                        tooltip.push((small, layer.name.clone()));
                    }
                    if drawn.is_empty() {
                        self.text(lines, &emote.name, color, *trailing_space);
                        continue;
                    }
                    let item = Item::Image {
                        rect: Rect::NOTHING,
                        layers: drawn,
                        tooltip,
                        dim,
                    };
                    lines.add(size, true, *trailing_space, item);
                }
            }
        }
    }
}

/// `TooltipWidget`: each entry's image at its own pixel size, with its text
/// centered below.
fn show_tooltip(ctx: &egui::Context, images: &mut ImageStore, pointer: Pos2, tooltip: &Tooltip) {
    let ppp = ctx.pixels_per_point();
    let time = ctx.input(|i| i.time);
    egui::Area::new(egui::Id::unique("chat-tooltip"))
        .order(egui::Order::Tooltip)
        .interactable(false)
        .fixed_pos(pointer + vec2(16.0, 16.0))
        .constrain(true)
        .show(ctx, |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                ui.set_max_width(320.0);
                for (url, text) in tooltip {
                    ui.vertical_centered(|ui| {
                        if let Some(img) = url.as_deref().and_then(|u| images.get(u)) {
                            let size = vec2(img.size[0] as f32, img.size[1] as f32) / ppp;
                            ui.image((img.frame_at(time), size));
                        }
                        for line in text.lines() {
                            ui.label(line);
                        }
                    });
                }
            });
        });
}

fn text_item(galley: Arc<Galley>) -> Item {
    Item::Text {
        pos: Pos2::ZERO,
        galley,
    }
}

/// `appendBadges`: sub badges add the months (and tier) to the tooltip.
fn badge_tooltip(title: &str, badge: &chatterino_twitch::Badge, msg: &Message) -> String {
    if badge.name == "subscriber"
        && let Some(info) = msg.badge_info.iter().find(|b| b.name == badge.name)
    {
        // A 4-digit version is tier then months, e.g. 3054 = tier 3.
        let tier = if badge.version.len() > 3 {
            badge.version.chars().next().unwrap_or('1')
        } else {
            '1'
        };
        let tier = if tier == '1' {
            String::new()
        } else {
            format!("Tier {tier}, ")
        };
        return format!("{title} ({tier}{} months)", info.version);
    }
    title.to_owned()
}

fn rgb([r, g, b]: Rgb) -> Color32 {
    Color32::from_rgb(r, g, b)
}

fn rgba(c: Rgba) -> Color32 {
    Color32::from_rgba_unmultiplied(c.r, c.g, c.b, c.a)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chatterino_twitch::Badge;

    #[test]
    fn sub_badge_tooltips_show_months_and_tier() {
        let mut msg = Message::system("");
        msg.badge_info = vec![Badge {
            name: "subscriber".into(),
            version: "14".into(),
        }];
        let badge = |version: &str| Badge {
            name: "subscriber".into(),
            version: version.into(),
        };
        assert_eq!(
            badge_tooltip("Subscriber", &badge("12"), &msg),
            "Subscriber (14 months)"
        );
        assert_eq!(
            badge_tooltip("Subscriber", &badge("3012"), &msg),
            "Subscriber (Tier 3, 14 months)"
        );
        let vip = Badge {
            name: "vip".into(),
            version: "1".into(),
        };
        assert_eq!(badge_tooltip("VIP", &vip, &msg), "VIP");
    }
}
