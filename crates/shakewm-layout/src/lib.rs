// SPDX-FileCopyrightText: 2026 ShakeWM's Contributors
// SPDX-License-Identifier: BSD-2-Clause OR ISC

//! Deterministic window layout engine for `ShakeWM`.
//!
//! Supports built-in `MasterStack`, `Dwindle`, and `Floating` strategies as well as
//! user-supplied custom layout callbacks (e.g. evaluated from Rhai).

use bump_scope::Bump;
use serde::{Deserialize, Serialize};
use shakewm_protocol::{LayoutKind, Rect, WindowId};

/// Computed placement for a single managed window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Placement {
    /// Target X11 window identifier.
    pub window: WindowId,
    /// Target frame geometry in screen coordinates.
    pub rect: Rect,
}

/// Parameters controlling how a layout arranges windows within a work area.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct LayoutParams {
    /// Usable screen area after reserving space for bars/struts.
    pub work_area: Rect,
    /// Outer gap between screen edges and windows (pixels).
    pub outer_gap: u32,
    /// Inner gap between adjacent tiled windows (pixels).
    pub inner_gap: u32,
    /// Master area width ratio in `(0.1..=0.9)` for `MasterStack`.
    pub master_ratio: f64,
    /// Number of windows placed in the master column for `MasterStack`.
    pub master_count: usize,
}

impl Default for LayoutParams {
    fn default() -> Self {
        Self {
            work_area: Rect::new(0, 0, 1920, 1080),
            outer_gap: 8,
            inner_gap: 8,
            master_ratio: 0.55,
            master_count: 1,
        }
    }
}

/// Trait implemented by custom layout providers (such as Rhai scripts).
pub trait CustomLayoutProvider {
    /// Computes placements for `windows` under `name` and `params`.
    ///
    /// Returning `None` signals that the layout name is unknown or failed and the caller
    /// should fall back to `MasterStack`.
    fn compute(
        &self,
        name: &str,
        windows: &[WindowId],
        params: LayoutParams,
    ) -> Option<Vec<Placement>>;
}

/// Reusable, bump-allocated layout engine avoiding per-relayout heap churn.
#[derive(Debug, Default)]
pub struct LayoutEngine {
    bump: Bump,
}

impl LayoutEngine {
    /// Creates a new layout engine with an internal bump allocator.
    pub fn new() -> Self {
        Self { bump: Bump::new() }
    }

    /// Computes window placements for `layout` using `windows` and `params`.
    pub fn arrange(
        &mut self,
        layout: &LayoutKind,
        windows: &[WindowId],
        params: LayoutParams,
        custom: Option<&dyn CustomLayoutProvider>,
    ) -> Vec<Placement> {
        self.bump.reset();

        if windows.is_empty() {
            return Vec::new();
        }

        match layout {
            LayoutKind::MasterStack => self.arrange_master_stack(windows, params),
            LayoutKind::Dwindle => self.arrange_dwindle(windows, params),
            LayoutKind::Floating => arrange_floating(windows, params),
            LayoutKind::Custom(name) => custom
                .and_then(|provider| provider.compute(name, windows, params))
                .unwrap_or_else(|| self.arrange_master_stack(windows, params)),
        }
    }

    fn arrange_master_stack(&self, windows: &[WindowId], params: LayoutParams) -> Vec<Placement> {
        let area = params.work_area.inset(params.outer_gap);
        let count = windows.len();
        let master_n = params.master_count.clamp(1, count);
        let stack_n = count.saturating_sub(master_n);

        let mut scratch = bump_scope::BumpVec::with_capacity_in(count, &self.bump);

        if stack_n == 0 {
            split_vertical(area, params.inner_gap, windows, &mut scratch);
            return scratch.into_iter().collect();
        }

        let ratio = params.master_ratio.clamp(0.1, 0.9);
        let gap = params.inner_gap.min(area.width.saturating_sub(2));
        let usable_w = area.width.saturating_sub(gap);
        #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let master_w = (f64::from(usable_w) * ratio).round() as u32;
        let master_w = master_w.clamp(1, usable_w.saturating_sub(1).max(1));
        let stack_w = usable_w.saturating_sub(master_w).max(1);

        let master_rect = Rect::new(area.x, area.y, master_w, area.height);
        let stack_rect = Rect::new(
            area.x
                .saturating_add(master_w.cast_signed())
                .saturating_add(gap.cast_signed()),
            area.y,
            stack_w,
            area.height,
        );

        split_vertical(
            master_rect,
            params.inner_gap,
            &windows[..master_n],
            &mut scratch,
        );
        split_vertical(
            stack_rect,
            params.inner_gap,
            &windows[master_n..],
            &mut scratch,
        );

        scratch.into_iter().collect()
    }

    fn arrange_dwindle(&self, windows: &[WindowId], params: LayoutParams) -> Vec<Placement> {
        let mut remaining = params.work_area.inset(params.outer_gap);
        let mut scratch = bump_scope::BumpVec::with_capacity_in(windows.len(), &self.bump);

        for (idx, &win) in windows.iter().enumerate() {
            let is_last = idx + 1 == windows.len();
            if is_last {
                scratch.push(Placement {
                    window: win,
                    rect: remaining,
                });
                break;
            }

            let split_horizontally = idx % 2 == 0;
            if split_horizontally {
                let gap = params.inner_gap.min(remaining.width.saturating_sub(2));
                let usable = remaining.width.saturating_sub(gap);
                let left_w = (usable / 2).max(1);
                let right_w = usable.saturating_sub(left_w).max(1);

                scratch.push(Placement {
                    window: win,
                    rect: Rect::new(remaining.x, remaining.y, left_w, remaining.height),
                });
                remaining = Rect::new(
                    remaining
                        .x
                        .saturating_add(left_w.cast_signed())
                        .saturating_add(gap.cast_signed()),
                    remaining.y,
                    right_w,
                    remaining.height,
                );
            } else {
                let gap = params.inner_gap.min(remaining.height.saturating_sub(2));
                let usable = remaining.height.saturating_sub(gap);
                let top_h = (usable / 2).max(1);
                let bottom_h = usable.saturating_sub(top_h).max(1);

                scratch.push(Placement {
                    window: win,
                    rect: Rect::new(remaining.x, remaining.y, remaining.width, top_h),
                });
                remaining = Rect::new(
                    remaining.x,
                    remaining
                        .y
                        .saturating_add(top_h.cast_signed())
                        .saturating_add(gap.cast_signed()),
                    remaining.width,
                    bottom_h,
                );
            }
        }

        scratch.into_iter().collect()
    }
}

fn split_vertical(
    area: Rect,
    inner_gap: u32,
    windows: &[WindowId],
    out: &mut bump_scope::BumpVec<Placement, &Bump>,
) {
    let n = windows.len();
    if n == 0 {
        return;
    }
    let n_u32 = u32::try_from(n).unwrap_or(u32::MAX);
    let total_gaps = inner_gap.saturating_mul(n_u32.saturating_sub(1));
    let effective_gap = if total_gaps < area.height {
        inner_gap
    } else {
        0
    };
    let usable_h = area
        .height
        .saturating_sub(effective_gap.saturating_mul(n_u32.saturating_sub(1)));
    let base_h = (usable_h / n_u32).max(1);
    let remainder = usable_h.saturating_sub(base_h.saturating_mul(n_u32));

    let mut cur_y = area.y;
    for (idx, &window) in windows.iter().enumerate() {
        let extra = u32::from(u32::try_from(idx).unwrap_or(u32::MAX) < remainder);
        let h = base_h.saturating_add(extra);
        out.push(Placement {
            window,
            rect: Rect::new(area.x, cur_y, area.width, h),
        });
        cur_y = cur_y
            .saturating_add(h.cast_signed())
            .saturating_add(effective_gap.cast_signed());
    }
}

fn arrange_floating(windows: &[WindowId], params: LayoutParams) -> Vec<Placement> {
    let area = params.work_area.inset(params.outer_gap);
    let w = (area.width * 2 / 3).max(1);
    let h = (area.height * 2 / 3).max(1);

    windows
        .iter()
        .enumerate()
        .map(|(idx, &window)| {
            let offset = i32::try_from((idx % 8) * 28).unwrap_or(0);
            let x = area
                .x
                .saturating_add(((area.width.saturating_sub(w)) / 2).cast_signed())
                .saturating_add(offset);
            let y = area
                .y
                .saturating_add(((area.height.saturating_sub(h)) / 2).cast_signed())
                .saturating_add(offset);
            Placement {
                window,
                rect: Rect::new(x, y, w, h),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn rects_overlap(a: Rect, b: Rect) -> bool {
        a.x < b.right() && a.right() > b.x && a.y < b.bottom() && a.bottom() > b.y
    }

    #[test]
    fn snapshot_master_stack_four_windows() {
        let mut engine = LayoutEngine::new();
        let placements = engine.arrange(
            &LayoutKind::MasterStack,
            &[1, 2, 3, 4],
            LayoutParams::default(),
            None,
        );
        insta::assert_json_snapshot!(placements, @r#"
        [
          {
            "window": 1,
            "rect": {
              "x": 8,
              "y": 8,
              "width": 1043,
              "height": 1064
            }
          },
          {
            "window": 2,
            "rect": {
              "x": 1059,
              "y": 8,
              "width": 853,
              "height": 350
            }
          },
          {
            "window": 3,
            "rect": {
              "x": 1059,
              "y": 366,
              "width": 853,
              "height": 349
            }
          },
          {
            "window": 4,
            "rect": {
              "x": 1059,
              "y": 723,
              "width": 853,
              "height": 349
            }
          }
        ]
        "#);
    }

    #[test]
    fn snapshot_dwindle_four_windows() {
        let mut engine = LayoutEngine::new();
        let placements = engine.arrange(
            &LayoutKind::Dwindle,
            &[10, 20, 30, 40],
            LayoutParams::default(),
            None,
        );
        insta::assert_json_snapshot!(placements, @r#"
        [
          {
            "window": 10,
            "rect": {
              "x": 8,
              "y": 8,
              "width": 948,
              "height": 1064
            }
          },
          {
            "window": 20,
            "rect": {
              "x": 964,
              "y": 8,
              "width": 948,
              "height": 528
            }
          },
          {
            "window": 30,
            "rect": {
              "x": 964,
              "y": 544,
              "width": 470,
              "height": 528
            }
          },
          {
            "window": 40,
            "rect": {
              "x": 1442,
              "y": 544,
              "width": 470,
              "height": 528
            }
          }
        ]
        "#);
    }

    proptest! {
        #[test]
        fn master_stack_never_overlaps_or_zero_sizes(
            win_count in 1usize..=16,
            width in 400u32..=3840,
            height in 300u32..=2160,
            outer_gap in 0u32..=32,
            inner_gap in 0u32..=24,
        ) {
            let windows: Vec<WindowId> = (1..=u32::try_from(win_count).unwrap_or(1)).collect();
            let params = LayoutParams {
                work_area: Rect::new(0, 0, width, height),
                outer_gap,
                inner_gap,
                master_ratio: 0.55,
                master_count: 1,
            };
            let mut engine = LayoutEngine::new();
            let placements = engine.arrange(&LayoutKind::MasterStack, &windows, params, None);
            prop_assert_eq!(placements.len(), windows.len());
            for p in &placements {
                prop_assert!(p.rect.width >= 1);
                prop_assert!(p.rect.height >= 1);
            }
            for i in 0..placements.len() {
                for j in (i + 1)..placements.len() {
                    prop_assert!(!rects_overlap(placements[i].rect, placements[j].rect));
                }
            }
        }

        #[test]
        fn dwindle_never_overlaps_or_zero_sizes(
            win_count in 1usize..=10,
            width in 640u32..=3840,
            height in 480u32..=2160,
            outer_gap in 0u32..=24,
            inner_gap in 0u32..=16,
        ) {
            let windows: Vec<WindowId> = (1..=u32::try_from(win_count).unwrap_or(1)).collect();
            let params = LayoutParams {
                work_area: Rect::new(0, 0, width, height),
                outer_gap,
                inner_gap,
                master_ratio: 0.55,
                master_count: 1,
            };
            let mut engine = LayoutEngine::new();
            let placements = engine.arrange(&LayoutKind::Dwindle, &windows, params, None);
            prop_assert_eq!(placements.len(), windows.len());
            for p in &placements {
                prop_assert!(p.rect.width >= 1);
                prop_assert!(p.rect.height >= 1);
            }
            for i in 0..placements.len() {
                for j in (i + 1)..placements.len() {
                    prop_assert!(!rects_overlap(placements[i].rect, placements[j].rect));
                }
            }
        }
    }
}
