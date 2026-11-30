// SPDX-FileCopyrightText: 2026 ShakeWM's Contributors
// SPDX-License-Identifier: BSD-2-Clause OR ISC

//! Software 2D renderer for `ShakeWM`'s built-in status bar (`shakebar`) and reparenting
//! window titlebars.
//!
//! Renders crisp anti-aliased shapes with [`tiny_skia`] and text with [`cosmic_text`], then
//! exports premultiplied BGRA8888 pixel buffers ready for X11 `PutImage` / `MIT-SHM` blitting.

use cosmic_text::{
    Attrs, Buffer, Color as TextColor, Family, FontSystem, Metrics, Shaping, SwashCache,
};
use shakewm_config::{BarConfig, DecorationConfig};
use tiny_skia::{Color, FillRule, Paint, PathBuilder, Pixmap, Rect as SkiaRect, Transform};

/// Rendered BGRA8888 surface ready to be uploaded to an X11 window.
#[derive(Debug, Clone)]
pub struct RenderedSurface {
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// Packed little-endian BGRA pixel data (`width * height * 4` bytes).
    pub bgra: Vec<u8>,
}

/// Snapshot of dynamic status bar content to render.
#[derive(Debug, Clone)]
pub struct BarContent<'a> {
    /// Workspace labels to draw on the left side.
    pub workspaces: &'a [&'a str],
    /// Currently active workspace index.
    pub active_workspace: usize,
    /// Active layout name badge.
    pub layout_name: &'a str,
    /// Focused window title displayed in the center.
    pub focused_title: &'a str,
    /// Right-aligned status text.
    pub status_text: &'a str,
}

/// Stateful 2D renderer caching font discovery and glyph rasterization across frames.
pub struct BarRenderer {
    font_system: FontSystem,
    swash_cache: SwashCache,
}

impl Default for BarRenderer {
    fn default() -> Self {
        Self::new()
    }
}

/// Left margin before the first workspace pill in pixels.
const WS_START_X: i32 = 8;
/// Width of each workspace pill in pixels.
const WS_PILL_W: i32 = 28;
/// Horizontal spacing between workspace pills in pixels.
const WS_PILL_GAP: i32 = 6;

impl BarRenderer {
    /// Creates a new renderer and discovers system fonts via `cosmic-text`.
    pub fn new() -> Self {
        Self {
            font_system: FontSystem::new(),
            swash_cache: SwashCache::new(),
        }
    }

    /// Maps an X coordinate from a `ButtonPress` on the bar window to a zero-based workspace index.
    pub fn workspace_hit_test(x: i32, workspace_count: usize) -> Option<usize> {
        if x < WS_START_X {
            return None;
        }
        let stride = WS_PILL_W + WS_PILL_GAP;
        let rel = x - WS_START_X;
        let idx = usize::try_from(rel / stride).ok()?;
        let in_pill = (rel % stride) < WS_PILL_W;
        (idx < workspace_count && in_pill).then_some(idx)
    }

    /// Renders the built-in status bar for a monitor of `width` pixels.
    pub fn render_bar(
        &mut self,
        width: u32,
        config: &BarConfig,
        content: &BarContent<'_>,
    ) -> Option<RenderedSurface> {
        let w = width.max(1);
        let h = config.height.max(1);
        let mut pixmap = Pixmap::new(w, h)?;
        pixmap.fill(argb_to_skia(config.background));

        let mut cursor_x = WS_START_X;
        for (idx, label) in content.workspaces.iter().enumerate() {
            let pill_w = WS_PILL_W;
            let pill_h = i32::try_from(h.saturating_sub(8)).unwrap_or(16).max(8);
            if idx == content.active_workspace {
                fill_rect(
                    &mut pixmap,
                    cursor_x,
                    4,
                    pill_w,
                    pill_h,
                    argb_to_skia(config.accent),
                );
            }
            let text_color = if idx == content.active_workspace {
                config.background
            } else {
                config.foreground
            };
            self.draw_text(
                &mut pixmap,
                label,
                cursor_x + 8,
                5,
                config.font_size,
                &config.font_family,
                text_color,
            );
            cursor_x += pill_w + WS_PILL_GAP;
        }

        // Layout badge
        self.draw_text(
            &mut pixmap,
            content.layout_name,
            cursor_x + 8,
            5,
            config.font_size,
            &config.font_family,
            config.accent,
        );

        // Centered focused title
        if !content.focused_title.is_empty() {
            let center_x = i32::try_from(w / 3).unwrap_or(0);
            self.draw_text(
                &mut pixmap,
                content.focused_title,
                center_x,
                5,
                config.font_size,
                &config.font_family,
                config.foreground,
            );
        }

        // Right-side status text
        if !content.status_text.is_empty() {
            let approx_w = i32::try_from(content.status_text.len() * 8 + 16).unwrap_or(120);
            let right_x = i32::try_from(w)
                .unwrap_or(0)
                .saturating_sub(approx_w)
                .max(0);
            self.draw_text(
                &mut pixmap,
                content.status_text,
                right_x,
                5,
                config.font_size,
                &config.font_family,
                config.foreground,
            );
        }

        Some(pixmap_to_bgra(&pixmap))
    }

    /// Renders a reparenting window titlebar of `width` pixels.
    pub fn render_titlebar(
        &mut self,
        width: u32,
        title: &str,
        focused: bool,
        config: &DecorationConfig,
    ) -> Option<RenderedSurface> {
        let w = width.max(1);
        let h = config.titlebar_height.max(1);
        let mut pixmap = Pixmap::new(w, h)?;
        let bg = if focused {
            config.border_focused
        } else {
            config.border_unfocused
        };
        pixmap.fill(argb_to_skia(bg));

        if !title.is_empty() {
            self.draw_text(
                &mut pixmap,
                title,
                8,
                4,
                12,
                "monospace",
                config.titlebar_text,
            );
        }

        Some(pixmap_to_bgra(&pixmap))
    }

    #[expect(clippy::too_many_arguments)]
    fn draw_text(
        &mut self,
        pixmap: &mut Pixmap,
        text: &str,
        origin_x: i32,
        origin_y: i32,
        font_size: u32,
        font_family: &str,
        argb: u32,
    ) {
        #[expect(clippy::cast_precision_loss)]
        let size = (font_size.max(8)) as f32;
        let metrics = Metrics::new(size, size * 1.2);
        let mut buffer = Buffer::new(&mut self.font_system, metrics);
        let family = if font_family.eq_ignore_ascii_case("monospace") {
            Family::Monospace
        } else {
            Family::Name(font_family)
        };
        let attrs = Attrs::new().family(family);
        #[expect(clippy::cast_precision_loss)]
        buffer.set_size(
            &mut self.font_system,
            Some(pixmap.width() as f32),
            Some(pixmap.height() as f32),
        );
        buffer.set_text(&mut self.font_system, text, attrs, Shaping::Advanced);
        buffer.shape_until_scroll(&mut self.font_system, false);

        let r = ((argb >> 16) & 0xFF) as u8;
        let g = ((argb >> 8) & 0xFF) as u8;
        let b = (argb & 0xFF) as u8;
        let text_color = TextColor::rgb(r, g, b);

        let width = i32::try_from(pixmap.width()).unwrap_or(0);
        let height = i32::try_from(pixmap.height()).unwrap_or(0);
        let data = pixmap.data_mut();

        buffer.draw(
            &mut self.font_system,
            &mut self.swash_cache,
            text_color,
            |x, y, _w, _h, color| {
                let px = origin_x + x;
                let py = origin_y + y;
                if px < 0 || py < 0 || px >= width || py >= height {
                    return;
                }
                let alpha = u16::from(color.a());
                if alpha == 0 {
                    return;
                }
                let Ok(idx) = usize::try_from((py * width + px) * 4) else {
                    return;
                };
                if idx + 3 >= data.len() {
                    return;
                }
                let inv = 255u16.saturating_sub(alpha);
                data[idx] = blend_channel(color.r(), data[idx], alpha, inv);
                data[idx + 1] = blend_channel(color.g(), data[idx + 1], alpha, inv);
                data[idx + 2] = blend_channel(color.b(), data[idx + 2], alpha, inv);
                data[idx + 3] = 255;
            },
        );
    }
}

fn argb_to_skia(argb: u32) -> Color {
    let a = ((argb >> 24) & 0xFF) as u8;
    let r = ((argb >> 16) & 0xFF) as u8;
    let g = ((argb >> 8) & 0xFF) as u8;
    let b = (argb & 0xFF) as u8;
    Color::from_rgba8(r, g, b, a)
}

fn fill_rect(pixmap: &mut Pixmap, x: i32, y: i32, w: i32, h: i32, color: Color) {
    #[expect(clippy::cast_precision_loss)]
    let Some(rect) = SkiaRect::from_xywh(x as f32, y as f32, w as f32, h as f32) else {
        return;
    };
    let mut pb = PathBuilder::new();
    pb.push_rect(rect);
    let Some(path) = pb.finish() else {
        return;
    };
    let mut paint = Paint::default();
    paint.set_color(color);
    paint.anti_alias = true;
    pixmap.fill_path(
        &path,
        &paint,
        FillRule::Winding,
        Transform::identity(),
        None,
    );
}

#[expect(clippy::cast_possible_truncation)]
const fn blend_channel(src: u8, dst: u8, alpha: u16, inv: u16) -> u8 {
    ((src as u16 * alpha + dst as u16 * inv) / 255) as u8
}

fn pixmap_to_bgra(pixmap: &Pixmap) -> RenderedSurface {
    let src = pixmap.data();
    let mut bgra = Vec::with_capacity(src.len());
    for chunk in src.as_chunks::<4>().0 {
        bgra.push(chunk[2]);
        bgra.push(chunk[1]);
        bgra.push(chunk[0]);
        bgra.push(chunk[3]);
    }
    RenderedSurface {
        width: pixmap.width(),
        height: pixmap.height(),
        bgra,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_bar_and_titlebar_surfaces() {
        let mut renderer = BarRenderer::new();
        let bar_cfg = BarConfig::default();
        let content = BarContent {
            workspaces: &["1", "2", "3"],
            active_workspace: 0,
            layout_name: "master-stack",
            focused_title: "ShakeWM",
            status_text: "v0.1.0",
        };
        let bar = renderer.render_bar(1280, &bar_cfg, &content);
        assert!(bar.is_some());
        if let Some(bar) = bar {
            assert_eq!(bar.width, 1280);
            assert_eq!(bar.height, bar_cfg.height);
            assert_eq!(bar.bgra.len(), (1280 * bar_cfg.height * 4) as usize);
        }

        let dec_cfg = DecorationConfig::default();
        let titlebar = renderer.render_titlebar(600, "Terminal", true, &dec_cfg);
        assert!(titlebar.is_some());
        if let Some(titlebar) = titlebar {
            assert_eq!(titlebar.width, 600);
            assert_eq!(titlebar.height, dec_cfg.titlebar_height);
        }

        assert_eq!(BarRenderer::workspace_hit_test(12, 9), Some(0));
        assert_eq!(BarRenderer::workspace_hit_test(46, 9), Some(1));
        assert_eq!(BarRenderer::workspace_hit_test(4, 9), None);
        assert_eq!(BarRenderer::workspace_hit_test(500, 9), None);
    }
}
