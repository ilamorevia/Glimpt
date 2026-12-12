//! 根据可靠的画面位移保留起点到当前视区之间的像素。上滚时倒序存行，使两个方向都只改动缓冲区尾部。

mod matching;

use crate::types::CapturedImage;
use matching::Motion;

const MAX_HEIGHT: u32 = 16_384;
const MAX_BGRA_BYTES: u32 = 256 * 1024 * 1024;

/// 按 32 位 BGRA 原图计算允许的总高度（像素），宽度为零或一行超出预算时返回零。
pub(super) fn max_height_for_width(width: u32) -> u32 {
    (MAX_BGRA_BYTES / 4)
        .checked_div(width)
        .unwrap_or(0)
        .min(MAX_HEIGHT)
}

/// `NoOverlap` 不改变结果或匹配基准。`Limit` 表示到达可输出边界，仍可回滚。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum StitchOutcome {
    FirstFrame,
    Changed,
    Unchanged,
    NoOverlap,
    Limit,
}

/// 首屏始终保留原样；有位移时仅额外持有当前视区和一份有向成图，不保存经过的帧列表。
pub(super) struct ScrollStitcher {
    anchor: Option<CapturedImage>,
    endpoint: Option<CapturedImage>,
    canvas: Option<CapturedImage>,
    position: i32,
    max_height: u32,
}

impl ScrollStitcher {
    /// 首次推入合法帧后锁定视区尺寸和本次成图预算。
    pub(super) fn new() -> Self {
        Self {
            anchor: None,
            endpoint: None,
            canvas: None,
            position: 0,
            max_height: MAX_HEIGHT,
        }
    }

    /// 仅用于预览，必须同时读取 `bottom_up()` 来解释行序；未收到首帧时返回 `None`。
    pub(super) fn image(&self) -> Option<&CapturedImage> {
        self.canvas.as_ref().or(self.anchor.as_ref())
    }

    /// 为 `true` 时预览缓冲区的第 0 行在成图底部，适用于正高度的 GDI DIB。
    pub(super) fn bottom_up(&self) -> bool {
        self.position < 0
    }

    /// 当前可靠视区顶部距成图视觉顶部的行数（像素），与存储行序无关。
    pub(super) fn viewport_top(&self) -> u32 {
        self.position.max(0) as u32
    }

    /// 仅在用户要求输出时复制完整正序原图，不消耗会话；取消保存后仍能继续滚动。
    pub(super) fn snapshot(&self) -> Option<CapturedImage> {
        let image = self.image()?;
        let mut result = empty_like(image);
        result.bgra.try_reserve_exact(image.bgra.len()).ok()?;
        append_rows(&mut result.bgra, image, self.bottom_up(), 0, image.height);
        Some(result)
    }

    /// 推入同一截图区域的正序 BGRA 帧。不能确认位移时等待重新匹配，不填补未知内容。
    pub(super) fn push_frame(&mut self, mut frame: CapturedImage) -> StitchOutcome {
        if frame.width == 0
            || frame.height == 0
            || frame.stride().checked_mul(frame.height as usize) != Some(frame.bgra.len())
        {
            return StitchOutcome::NoOverlap;
        }
        let Some(anchor) = self.anchor.as_ref() else {
            let limit = self.max_height.min(max_height_for_width(frame.width));
            if frame.height > limit {
                return StitchOutcome::Limit;
            }
            self.max_height = limit;
            let full = frame.height == limit;
            self.anchor = Some(frame);
            return if full {
                StitchOutcome::Limit
            } else {
                StitchOutcome::FirstFrame
            };
        };
        if (frame.width, frame.height) != (anchor.width, anchor.height) {
            return StitchOutcome::NoOverlap;
        }

        let room = (self.max_height - frame.height) as i32;
        let full = self.position.abs() == room;
        // 大幅回滚时新视区可能已不再与末屏重叠，但仍能直接在首屏上定位。
        let matched = self
            .endpoint
            .as_ref()
            .and_then(|prev| matching::between(prev, &frame))
            .map(|motion| (self.position, motion))
            .or_else(|| matching::between(anchor, &frame).map(|motion| (0, motion)))
            .or_else(|| {
                // 在已成图的正文内找到整屏匹配时，可直接以该位置为基准，仍按正文中部裁切。
                let pos = matching::locate(self.canvas.as_ref()?, &frame, self.bottom_up())?;
                Some((pos, Motion::default()))
            });
        let Some((base, motion)) = matched else {
            return if full {
                StitchOutcome::Limit
            } else {
                StitchOutcome::NoOverlap
            };
        };
        let measured = base + motion.dy;
        let next = measured.clamp(-room, room);
        if next == self.position {
            return if full {
                StitchOutcome::Limit
            } else {
                StitchOutcome::Unchanged
            };
        }
        if next == 0 {
            self.endpoint = None;
            self.canvas = None;
        } else {
            let reverse = next < 0;
            let restart = base.signum() != next.signum();
            let canvas = self.canvas.get_or_insert_with(|| empty_like(anchor));
            let height = frame.height + next.unsigned_abs();
            let bytes = height as usize * frame.stride();
            // Vec 自动倍增可能超过原图预算；在修改像素之前尝试扩容，失败仍保留之前的成图。
            if bytes > canvas.bgra.capacity() {
                let budget = self.max_height as usize * frame.stride();
                let reserve = bytes.max(canvas.bgra.capacity() * 2).min(budget);
                if canvas
                    .bgra
                    .try_reserve_exact(reserve - canvas.bgra.len())
                    .is_err()
                {
                    if canvas.bgra.is_empty() {
                        self.canvas = None;
                    }
                    return StitchOutcome::Limit;
                }
            }

            let excess = measured.unsigned_abs() - next.unsigned_abs();
            join(
                canvas,
                restart.then_some(anchor),
                &frame,
                motion,
                reverse,
                measured.unsigned_abs(),
                excess,
            );
            // 越界的实拍帧不代表最终视区，必须用裁到上限的像素重建匹配基准，否则回滚会过早缩短。
            if excess != 0 {
                let stride = frame.stride();
                for y in motion.top..frame.height - motion.bottom {
                    let row = if reverse { frame.height - 1 - y } else { y };
                    let src = (next.unsigned_abs() + row) as usize * stride;
                    let dst = y as usize * stride;
                    frame.bgra[dst..dst + stride].copy_from_slice(&canvas.bgra[src..src + stride]);
                }
            }
            self.endpoint = Some(frame);
        }
        self.position = next;
        if next.abs() == room {
            StitchOutcome::Limit
        } else {
            StitchOutcome::Changed
        }
    }
}

fn empty_like(image: &CapturedImage) -> CapturedImage {
    CapturedImage {
        bgra: Vec::new(),
        ..*image
    }
}

// 从重叠正文中部接合，固定栏仅留在两端。越过起点时改从首屏取前半段，丢弃反方向的历史。
fn join(
    canvas: &mut CapturedImage,
    restart: Option<&CapturedImage>,
    frame: &CapturedImage,
    motion: Motion,
    reverse: bool,
    distance: u32,
    excess: u32,
) {
    let (start, footer, dy) = if reverse {
        (motion.bottom, motion.top, -motion.dy)
    } else {
        (motion.top, motion.bottom, motion.dy)
    };
    let end = frame.height - footer;
    let seam = ((start + end) as i32 - dy) as u32 / 2;
    let keep = distance + seam;
    if let Some(anchor) = restart {
        canvas.bgra.clear();
        append_rows(&mut canvas.bgra, anchor, reverse, 0, keep);
    } else {
        canvas.bgra.truncate(keep as usize * frame.stride());
    }
    append_rows(&mut canvas.bgra, frame, reverse, seam, end - excess);
    append_rows(&mut canvas.bgra, frame, reverse, end, frame.height);
    canvas.height = frame.height + distance - excess;
    debug_assert_eq!(canvas.bgra.len(), canvas.height as usize * canvas.stride());
}

fn append_rows(out: &mut Vec<u8>, frame: &CapturedImage, reverse: bool, start: u32, end: u32) {
    let stride = frame.stride();
    if reverse {
        for row in (frame.height - end..frame.height - start).rev() {
            let pos = row as usize * stride;
            out.extend_from_slice(&frame.bgra[pos..pos + stride]);
        }
    } else {
        out.extend_from_slice(&frame.bgra[start as usize * stride..end as usize * stride]);
    }
}

#[cfg(test)]
mod tests;
