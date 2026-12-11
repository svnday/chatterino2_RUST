//! Downloads, decodes and caches emote and badge images.
//!
//! Plays the role of Chatterino's `messages/Image.cpp`: an image is fetched
//! the first time something asks for it, decoded off the UI thread
//! (including every frame of animated GIF and WebP images), and kept as
//! textures. Animated images pick their frame from the clock, so every copy
//! of an emote animates in step, as in Chatterino.

use std::collections::HashMap;
use std::io::Cursor;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

use eframe::egui::{self, ColorImage, TextureHandle, TextureId, TextureOptions};
use image::{AnimationDecoder, ImageFormat};
use tokio::runtime::Handle;

/// `readFrames`: like Chrome and Firefox, frames of 10 ms or less are shown
/// for 100 ms, and no frame is shorter than 20 ms.
fn frame_delay(delay: image::Delay) -> Duration {
    let delay = Duration::from(delay);
    if delay <= Duration::from_millis(10) {
        Duration::from_millis(100)
    } else {
        delay.max(Duration::from_millis(20))
    }
}

/// A decoded image, uploaded to the GPU.
pub struct LoadedImage {
    /// Size in pixels.
    pub size: [u32; 2],
    frames: Vec<(TextureHandle, Duration)>,
    total: Duration,
}

impl LoadedImage {
    pub fn is_animated(&self) -> bool {
        self.frames.len() > 1
    }

    /// The frame to show `time` seconds after start.
    pub fn frame_at(&self, time: f64) -> TextureId {
        if !self.is_animated() || self.total.is_zero() {
            return self.frames[0].0.id();
        }
        let total = self.total.as_secs_f64();
        let mut t = Duration::from_secs_f64(time.rem_euclid(total));
        for (texture, delay) in &self.frames {
            if t < *delay {
                return texture.id();
            }
            t -= *delay;
        }
        self.frames[0].0.id()
    }
}

enum Entry {
    Loading,
    Ready(LoadedImage),
    Failed,
}

/// A message from a loading task: the image at a URL, or `None` if it
/// failed, and whether this is the whole image or only its first frame.
type Done = (String, Option<Decoded>, bool);

/// Pixels and frame delays, from the decoding thread.
struct Decoded {
    size: [u32; 2],
    frames: Vec<(ColorImage, Duration)>,
}

pub struct ImageStore {
    runtime: Handle,
    client: reqwest::Client,
    ctx: egui::Context,
    entries: HashMap<String, Entry>,
    done_tx: Sender<Done>,
    done_rx: Receiver<Done>,
    /// Goes up whenever an image finishes loading, since that can change
    /// the size of what's drawn.
    pub generation: u64,
}

impl ImageStore {
    pub fn new(runtime: Handle, client: reqwest::Client, ctx: egui::Context) -> Self {
        let (done_tx, done_rx) = channel();
        Self {
            runtime,
            client,
            ctx,
            entries: HashMap::new(),
            done_tx,
            done_rx,
            generation: 0,
        }
    }

    /// The image at `url`, starting a download the first time it's asked
    /// for. `None` while loading or if it failed.
    pub fn get(&mut self, url: &str) -> Option<&LoadedImage> {
        if !self.entries.contains_key(url) {
            self.entries.insert(url.to_owned(), Entry::Loading);
            self.start(url.to_owned());
        }
        match self.entries.get(url) {
            Some(Entry::Ready(image)) => Some(image),
            _ => None,
        }
    }

    /// Uploads images that finished decoding. Call once per frame.
    pub fn poll(&mut self) {
        while let Ok((url, decoded, complete)) = self.done_rx.try_recv() {
            // A first-frame preview never replaces a finished image.
            if !complete && !matches!(self.entries.get(&url), Some(Entry::Loading)) {
                continue;
            }
            let entry = match decoded {
                Some(decoded) => {
                    let frames: Vec<_> = decoded
                        .frames
                        .into_iter()
                        .enumerate()
                        .map(|(i, (pixels, delay))| {
                            let texture = self.ctx.load_texture(
                                format!("{url}#{i}"),
                                pixels,
                                TextureOptions::LINEAR,
                            );
                            (texture, delay)
                        })
                        .collect();
                    let total = frames.iter().map(|(_, d)| *d).sum();
                    Entry::Ready(LoadedImage {
                        size: decoded.size,
                        frames,
                        total,
                    })
                }
                None => Entry::Failed,
            };
            self.entries.insert(url, entry);
            self.generation += 1;
        }
    }

    fn start(&self, url: String) {
        let client = self.client.clone();
        let done = self.done_tx.clone();
        let ctx = self.ctx.clone();
        self.runtime.spawn(async move {
            let started = std::time::Instant::now();
            let decoded = match fetch(&client, &url).await {
                Ok(bytes) => {
                    let len = bytes.len();
                    let download_ms = started.elapsed().as_millis();
                    let started = std::time::Instant::now();
                    let preview_url = url.clone();
                    let preview_done = done.clone();
                    let preview_ctx = ctx.clone();
                    let decoded = tokio::task::spawn_blocking(move || {
                        // Show the first frame of an animation while the
                        // rest decodes.
                        decode(&bytes, &mut |first| {
                            let _ = preview_done.send((preview_url.clone(), Some(first), false));
                            preview_ctx.request_repaint();
                        })
                    })
                    .await
                    .unwrap_or_else(|e| Err(e.to_string()));
                    match decoded {
                        Ok(d) => {
                            let ms = started.elapsed().as_millis();
                            let frames = d.frames.len();
                            tracing::debug!(%url, bytes = len, download_ms, decode_ms = ms, frames, "image loaded");
                            Some(d)
                        }
                        Err(err) => {
                            tracing::warn!(%url, bytes = len, %err, "image could not be decoded");
                            None
                        }
                    }
                }
                Err(err) => {
                    tracing::warn!(%url, %err, "image download failed");
                    None
                }
            };
            let _ = done.send((url, decoded, true));
            ctx.request_repaint();
        });
    }
}

async fn fetch(client: &reqwest::Client, url: &str) -> Result<Vec<u8>, reqwest::Error> {
    let url = chatterino_providers::resolve_url(url);
    let response = client.get(url).send().await?.error_for_status()?;
    Ok(response.bytes().await?.to_vec())
}

/// Decodes PNG, JPEG, GIF and WebP, keeping every frame of animations.
///
/// An animation that breaks partway keeps the frames before the break, and
/// one that can't be read as an animation at all falls back to its first
/// frame, so a picky file still shows something.
fn decode(bytes: &[u8], preview: &mut dyn FnMut(Decoded)) -> Result<Decoded, String> {
    let format = image::guess_format(bytes).map_err(|e| e.to_string())?;
    let animated = match format {
        ImageFormat::Gif => image::codecs::gif::GifDecoder::new(Cursor::new(bytes))
            .map_err(|e| e.to_string())
            .map(|d| collect_frames(d.into_frames(), preview)),
        ImageFormat::WebP => image::codecs::webp::WebPDecoder::new(Cursor::new(bytes))
            .map_err(|e| e.to_string())
            .and_then(|d| {
                if d.has_animation() {
                    Ok(collect_frames(d.into_frames(), preview))
                } else {
                    Err(String::new())
                }
            }),
        _ => Err(String::new()),
    };
    let frames = match animated {
        Ok((frames, None)) => frames,
        Ok((frames, Some(err))) if !frames.is_empty() => {
            tracing::debug!(%err, kept = frames.len(), "animation cut short");
            frames
        }
        result => {
            if let Some(err) = result.err().filter(|e| !e.is_empty()) {
                tracing::debug!(%err, "animation unreadable; using still image");
            }
            let still = image::load_from_memory_with_format(bytes, format)
                .map_err(|e| e.to_string())?
                .into_rgba8();
            vec![image::Frame::new(still)]
        }
    };
    if frames.is_empty() {
        return Err("no frames".into());
    }
    Ok(to_decoded(frames))
}

fn to_decoded(frames: Vec<image::Frame>) -> Decoded {
    let size = frames
        .first()
        .map_or([0, 0], |f| [f.buffer().width(), f.buffer().height()]);
    let frames = frames
        .into_iter()
        .map(|frame| {
            let delay = frame_delay(frame.delay());
            let buffer = frame.into_buffer();
            let pixels = ColorImage::from_rgba_unmultiplied(
                [buffer.width() as usize, buffer.height() as usize],
                buffer.as_raw(),
            );
            (pixels, delay)
        })
        .collect();
    Decoded { size, frames }
}

/// Every frame up to the first error, and that error. The first frame also
/// goes to `preview` as soon as it's decoded.
fn collect_frames(
    frames: image::Frames<'_>,
    preview: &mut dyn FnMut(Decoded),
) -> (Vec<image::Frame>, Option<String>) {
    let mut out = Vec::new();
    for frame in frames {
        match frame {
            Ok(frame) => {
                if out.is_empty() {
                    preview(to_decoded(vec![frame.clone()]));
                }
                out.push(frame);
            }
            Err(err) => return (out, Some(err.to_string())),
        }
    }
    (out, None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::codecs::gif::{GifEncoder, Repeat};
    use image::{Delay, Frame, RgbaImage};

    #[test]
    fn decodes_png() {
        let mut png = Vec::new();
        RgbaImage::new(4, 3)
            .write_to(&mut Cursor::new(&mut png), ImageFormat::Png)
            .unwrap();
        let decoded = decode(&png, &mut |_| {}).unwrap();
        assert_eq!(decoded.size, [4, 3]);
        assert_eq!(decoded.frames.len(), 1);
    }

    fn three_frame_gif() -> Vec<u8> {
        let mut gif = Vec::new();
        {
            let mut encoder = GifEncoder::new(&mut gif);
            for _ in 0..3 {
                let frame = Frame::new(RgbaImage::from_pixel(8, 8, image::Rgba([9, 9, 9, 255])));
                encoder.encode_frame(frame).unwrap();
            }
        }
        gif
    }

    #[test]
    fn keeps_frames_before_a_broken_one() {
        let mut gif = three_frame_gif();
        // Cut into the last frame's data.
        gif.truncate(gif.len() - 6);
        let decoded = decode(&gif, &mut |_| {}).unwrap();
        assert!((1..3).contains(&decoded.frames.len()));
    }

    #[test]
    fn decodes_every_gif_frame() {
        let mut gif = Vec::new();
        {
            let mut encoder = GifEncoder::new(&mut gif);
            encoder.set_repeat(Repeat::Infinite).unwrap();
            for ms in [100, 50] {
                let frame = Frame::from_parts(
                    RgbaImage::new(2, 2),
                    0,
                    0,
                    Delay::from_numer_denom_ms(ms, 1),
                );
                encoder.encode_frame(frame).unwrap();
            }
        }
        let mut previews = Vec::new();
        let decoded = decode(&gif, &mut |p| previews.push(p.frames.len())).unwrap();
        assert_eq!(previews, [1], "the first frame is previewed once");
        assert_eq!(decoded.frames.len(), 2);
        assert_eq!(decoded.frames[0].1, Duration::from_millis(100));
        assert_eq!(decoded.frames[1].1, Duration::from_millis(50));
    }

    #[test]
    fn frame_delays_follow_browsers() {
        let ms = |n| frame_delay(Delay::from_numer_denom_ms(n, 1));
        assert_eq!(ms(0), Duration::from_millis(100));
        assert_eq!(ms(10), Duration::from_millis(100));
        assert_eq!(ms(15), Duration::from_millis(20));
        assert_eq!(ms(40), Duration::from_millis(40));
    }

    #[test]
    fn rejects_garbage() {
        assert!(decode(b"not an image", &mut |_| {}).is_err());
    }
}
