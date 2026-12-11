//! Draws a channel's messages.
//!
//! Each message is one wrapped text layout: timestamp, badges, name, text.
//! Emote images, links and proper virtualized scrolling come in phase 3.

use chatterino_core::{Channel, Message, MessageKind, Rgb};
use chatterino_twitch::Badge;
use eframe::egui::{self, Color32, FontId, TextFormat, text::LayoutJob};

const TEXT_SIZE: f32 = 13.0;
const TIMESTAMP_COLOR: Color32 = Color32::from_gray(120);
const TEXT_COLOR: Color32 = Color32::from_gray(225);
const SYSTEM_COLOR: Color32 = Color32::from_gray(150);
const DISABLED_COLOR: Color32 = Color32::from_gray(95);
const HIGHLIGHT_BG: Color32 = Color32::from_rgb(0x3A, 0x2A, 0x55);

pub fn show(ui: &mut egui::Ui, channel: &Channel) {
    egui::ScrollArea::vertical()
        .id_salt(&channel.name)
        .auto_shrink(false)
        .stick_to_bottom(true)
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            for message in &channel.messages {
                draw_message(ui, message);
            }
        });
}

fn draw_message(ui: &mut egui::Ui, message: &Message) {
    let job = layout(message, ui.available_width());
    let label = egui::Label::new(job).wrap();
    if message.highlighted {
        egui::Frame::new()
            .fill(HIGHLIGHT_BG)
            .inner_margin(egui::Margin::symmetric(2, 1))
            .show(ui, |ui| ui.add(label));
    } else {
        ui.add(label);
    }
}

fn format(color: Color32) -> TextFormat {
    TextFormat {
        font_id: FontId::proportional(TEXT_SIZE),
        color,
        ..TextFormat::default()
    }
}

fn layout(message: &Message, width: f32) -> LayoutJob {
    let mut job = LayoutJob::default();
    job.wrap.max_width = width;

    let dim = message.disabled;
    let text_color = if dim { DISABLED_COLOR } else { TEXT_COLOR };

    job.append(
        &message.time.format("%H:%M").to_string(),
        0.0,
        format(TIMESTAMP_COLOR),
    );

    if message.kind == MessageKind::System {
        job.append(&message.text, 6.0, format(SYSTEM_COLOR));
        return job;
    }

    let mut leading = 6.0;
    for badge in &message.badges {
        if let Some((label, bg)) = badge_style(badge) {
            let mut fmt = format(Color32::WHITE);
            fmt.font_id = FontId::monospace(TEXT_SIZE - 2.0);
            fmt.background = if dim { DISABLED_COLOR } else { bg };
            job.append(label, leading, fmt);
            leading = 3.0;
        }
    }

    let name_color = if dim {
        DISABLED_COLOR
    } else {
        rgb(message.name_color)
    };
    let mut name_fmt = format(name_color);
    name_fmt.font_id = FontId::proportional(TEXT_SIZE);
    job.append(&message.display_name, leading, name_fmt);

    if message.is_action {
        job.append(&message.text, 5.0, format(name_color));
    } else {
        job.append(":", 0.0, format(text_color));
        if let Some(parent) = &message.reply_to {
            job.append(&format!("↪ @{parent}"), 5.0, format(SYSTEM_COLOR));
        }
        let text = if message.deleted {
            "<message deleted>"
        } else {
            &message.text
        };
        job.append(text, 5.0, format(text_color));
    }
    job
}

fn rgb([r, g, b]: Rgb) -> Color32 {
    Color32::from_rgb(r, g, b)
}

/// A short text badge until badge images arrive in phase 3.
fn badge_style(badge: &Badge) -> Option<(&'static str, Color32)> {
    let style = match badge.name.as_str() {
        "broadcaster" => (" B ", Color32::from_rgb(0xE9, 0x19, 0x16)),
        "moderator" => (" M ", Color32::from_rgb(0x00, 0xAD, 0x03)),
        "vip" => (" V ", Color32::from_rgb(0xE0, 0x05, 0xB9)),
        "staff" | "admin" | "global_mod" => (" T ", Color32::from_rgb(0x1F, 0x1F, 0x23)),
        "subscriber" | "founder" => (" S ", Color32::from_rgb(0x8B, 0x5C, 0xF6)),
        "partner" => (" ✓ ", Color32::from_rgb(0x91, 0x46, 0xFF)),
        _ => return None,
    };
    Some(style)
}
