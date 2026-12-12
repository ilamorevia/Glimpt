//! 以采样行的亮度估计双向位移，再用彩色像素验证重叠区。只有能显著解释原画面差异的唯一位移才可信。

use crate::types::CapturedImage;

const COLUMNS: usize = 32;
const CANDIDATES: usize = 6;
type Signature = [u8; COLUMNS];

/// `dy` 表示视区在文档中的位移（像素），向下为正；上下边距为不随正文移动的行数。
#[derive(Clone, Copy, Default)]
pub(super) struct Motion {
    pub dy: i32,
    pub top: u32,
    pub bottom: u32,
}

/// 比较两张同尺寸、正序的视区；返回 `None` 代表没有可信重叠，不能将新帧作为下一次基准。
pub(super) fn between(prev: &CapturedImage, curr: &CapturedImage) -> Option<Motion> {
    let a = signatures(prev);
    let b = signatures(curr);
    if a == b {
        return Some(Motion::default());
    }

    let pairs = a.iter().zip(&b);
    let top = fixed_edge(pairs.clone(), a.len() / 3);
    let bottom = fixed_edge(pairs.clone().rev(), a.len() / 3);
    let end = a.len() - bottom;
    let height = end - top;
    // 最少保留 8 行且约一成的重叠，支持 PageDown 等大步滚动，但不靠零星同色像素盲猜。
    let max_shift = height.saturating_sub((height / 10).max(8)) as i32;
    let mut candidates = [(f64::INFINITY, 0); CANDIDATES];
    for dy in -max_shift..=max_shift {
        if dy == 0 {
            continue;
        }
        let (pa, pb, count) = overlap(top, height, dy);
        let samples = count.min(48);
        let mut error = 0;
        for i in 0..samples {
            let y = i * count / samples;
            error += row_error(&a[pa + y], &b[pb + y]);
        }
        let score = error as f64 / samples as f64;
        if let Some(index) = candidates.iter().position(|&(best, _)| score < best) {
            candidates[index..].rotate_right(1);
            candidates[index] = (score, dy);
        }
    }

    let mut matches: Vec<_> = candidates
        .into_iter()
        .filter(|&(_, dy)| dy != 0)
        .filter_map(|(_, dy)| {
            let (pa, pb, count) = overlap(top, height, dy);
            verify(prev, curr, pa, pb, count).map(|score| (score, dy))
        })
        .collect();
    matches.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
    if let Some(&(best, dy)) = matches.first() {
        // 周期性花纹和重复表格可能同样支持多个方向，拒绝靠枚举顺序决定成图。
        if matches
            .get(1)
            .is_some_and(|&(score, _)| score <= best * 1.2 + 0.01)
        {
            return None;
        }
        return Some(Motion {
            dy,
            top: top as u32,
            bottom: bottom as u32,
        });
    }
    // 只有细小且局部的改动更可能是闪烁光标或悬停，而不是滚动。仍保留此前的可靠帧。
    let changed = pairs.clone().filter(|(a, b)| a != b).count();
    let total: u32 = pairs.map(|(a, b)| row_error(a, b)).sum();
    (changed * 20 <= a.len() || total as usize <= a.len() * COLUMNS / 3)
        .then_some(Motion::default())
}

fn overlap(top: usize, height: usize, dy: i32) -> (usize, usize, usize) {
    (
        top + dy.max(0) as usize,
        top + (-dy).max(0) as usize,
        height - dy.unsigned_abs() as usize,
    )
}

/// 快速回跳到成图内部时，用正文中央三分之一的精确像素定位，重复片段或证据不足时放弃。
pub(super) fn locate(canvas: &CapturedImage, frame: &CapturedImage, reverse: bool) -> Option<i32> {
    let h = frame.height as usize;
    let stride = frame.stride();
    let rows = h / 3..h * 2 / 3;
    if rows.len() < 8 {
        return None;
    }
    let sig = signatures(frame);
    let (y, x, contrast) = rows
        .clone()
        .flat_map(|y| {
            sig[y]
                .iter()
                .zip(&sig[y - 1])
                .enumerate()
                .map(move |(i, (a, b))| (y, i, a.abs_diff(*b)))
        })
        .max_by_key(|&(_, _, contrast)| contrast)?;
    if contrast < 8 {
        return None;
    }
    let x = columns::<COLUMNS>(frame.width)[x];
    let inset = (frame.width / 12).min(16) as usize * 4;
    let mut found = None;
    let mut attempts = 0;
    for pos in 1..(canvas.height - frame.height) as usize {
        let offset = |y: usize| (pos + if reverse { h - 1 - y } else { y }) * stride;
        // 绝大多数位置只比较一对高对比度像素。重复表格限制整块比较次数，避免长图卡住消息循环。
        if [y, y - 1].into_iter().any(|line| {
            let a = offset(line) + x;
            let b = line * stride + x;
            canvas.bgra[a..a + 3] != frame.bgra[b..b + 3]
        }) {
            continue;
        }
        attempts += 1;
        if attempts > 16 {
            return None;
        }
        if rows.clone().all(|line| {
            let a = offset(line);
            let b = line * stride;
            canvas.bgra[a + inset..a + stride - inset] == frame.bgra[b + inset..b + stride - inset]
        }) {
            if found.is_some() {
                return None;
            }
            found = Some(if reverse { -(pos as i32) } else { pos as i32 });
        }
    }
    found
}

fn fixed_edge<'a>(rows: impl Iterator<Item = (&'a Signature, &'a Signature)>, max: usize) -> usize {
    // 允许跨过栏内少数变化列（例如时钟、光标），但需后续静止行佐证，不能把窄正文直接算进固定栏。
    let mut confirmed = 0;
    for (index, (a, b)) in rows.take(max).enumerate() {
        if a == b {
            confirmed = index + 1;
        } else if a.iter().zip(b).filter(|(a, b)| a != b).count() > 3 {
            break;
        }
    }
    confirmed
}

fn columns<const N: usize>(width: u32) -> [usize; N] {
    // 避开两侧的滚动条和窗口边框，窄选区仍保留大部分内容。
    let width = width as usize;
    let inset = (width / 12).min(16);
    std::array::from_fn(|i| (inset + i * (width - inset * 2 - 1) / (N - 1)) * 4)
}

fn signatures(image: &CapturedImage) -> Vec<Signature> {
    let offsets = columns::<COLUMNS>(image.width);
    image
        .bgra
        .chunks_exact(image.stride())
        .map(|row| {
            offsets.map(|x| {
                let b = row[x] as u32;
                let g = row[x + 1] as u32;
                let r = row[x + 2] as u32;
                ((29 * b + 150 * g + 77 * r) >> 8) as u8
            })
        })
        .collect()
}

fn row_error(a: &Signature, b: &Signature) -> u32 {
    a.iter()
        .zip(b)
        .map(|(a, b)| a.abs_diff(*b).min(24) as u32)
        .sum()
}

fn verify(
    prev: &CapturedImage,
    curr: &CapturedImage,
    pa: usize,
    pb: usize,
    count: usize,
) -> Option<f64> {
    let stride = curr.stride();
    let cols = columns::<64>(curr.width);
    let mut aligned = 0u32;
    let mut stationary = 0u32;
    let mut texture = 0u32;
    let mut changed = 0u32;
    let mut exact = 0u32;
    let samples = (count - 1).min(160);
    for i in 0..samples {
        let y = i * (count - 1) / samples;
        let ia = (pa + y) * stride;
        let ib = (pb + y) * stride;
        for &x in &cols {
            let rgb = &curr.bgra[ib + x..ib + x + 3];
            if rgb != &prev.bgra[ib + x..ib + x + 3] {
                changed += 1;
                exact += u32::from(rgb == &prev.bgra[ia + x..ia + x + 3]);
            }
            for c in x..x + 3 {
                let a = prev.bgra[ia + c];
                let b = curr.bgra[ib + c];
                // 单点差异截断，避免悬停高亮或局部动画以极大色差压过其余正文。
                aligned += a.abs_diff(b).min(32) as u32;
                stationary += prev.bgra[ib + c].abs_diff(b).min(32) as u32;
                texture += b.abs_diff(curr.bgra[ib + stride + c]).min(32) as u32;
            }
        }
    }
    // 相似纹理和渐变有时色差很小但没有真实重叠。只在实际变化的像素中检查精确重合率，
    // 避免大片白底给错误位移增加置信度。
    if exact * 3 < changed || exact < 4 {
        return None;
    }
    // 空白边距不能提供位置证据；对齐后须至少消除一半以上差异，且总体偏差要小。
    let channels = (samples * cols.len() * 3) as u32;
    if texture * 8 < channels || aligned >= channels * 5 || aligned * 2 >= stationary {
        return None;
    }
    Some(aligned as f64 / stationary as f64)
}
