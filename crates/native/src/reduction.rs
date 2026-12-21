//! Final preview reduction for the CPU-backed Windows viewer. A point or
//! two-tap filter can lose a thin stroke when several source pixels map to a
//! screen pixel. Use their actual area of coverage, then present 1:1 to GDI.
//! No source pixels, recording buffers or touch coordinates are modified.
use std::time::{Duration, Instant};

const MAX_OUTPUT: usize = 650_000;
const MAX_TAPS: usize = 16;
// The default Study window is 420 logical pixels tall, usually 420–630
// physical pixels. These previews have already passed through the decoder's
// Fit scaler and commonly shrink a further 1.1–1.8× before reaching GDI.
const COMPACT_EDGE: usize = 720;

#[derive(Default)]
pub struct Reduction {
    pixels: Vec<u32>,
    row: Vec<[u16; 4]>,
    previous: Vec<u32>,
    columns: Vec<Span>,
    size: [usize; 4],
    ready: bool,
    slow: u8,
}

#[derive(Clone, Copy)]
struct Span {
    at: usize,
    n: usize,
    weights: [u16; MAX_TAPS],
}

impl Span {
    fn new(input: usize, output: usize, i: usize) -> Self {
        let pos = i * input;
        let at = pos / output;
        let n = (pos + input).div_ceil(output) - at;
        let mut weights = [0; MAX_TAPS];
        // Round cumulative coverage, not the individual tap weights.
        // The sum stays exactly 256, so flat colors are unchanged.
        let mut prev = 0;
        for (j, weight) in weights[..n].iter_mut().enumerate() {
            let end = ((at + j + 1) * output - pos).min(input);
            let cumulative = (end * 256 + input / 2) / input;
            *weight = (cumulative - prev) as u16;
            prev = cumulative;
        }
        Self { at, n, weights }
    }

    #[inline]
    fn color(&self, row: &[[u16; 4]]) -> u32 {
        // Four independent 16-bit lanes in a single multiply and add.
        // Each sum, including the rounding bias, is at most 255*256+128.
        const ROUND: u64 = 0x0080_0080_0080_0080;
        const MASK: u64 = 0x00ff_00ff_00ff_00ff;
        let mut sum = ROUND;
        for (&p, &weight) in row[self.at..self.at + self.n].iter().zip(&self.weights) {
            let packed = u64::from(p[0])
                | (u64::from(p[1]) << 16)
                | (u64::from(p[2]) << 32)
                | (u64::from(p[3]) << 48);
            let c = ((packed + ROUND) >> 8) & MASK;
            sum += c * u64::from(weight);
        }
        let bytes = sum.to_le_bytes();
        u32::from_ne_bytes([bytes[1], bytes[3], bytes[5], bytes[7]])
    }
}

// Recover some contrast in thin neutral strokes after averaging. Only a
// local peak or trough between BOTH neighbors qualifies, so straight edges,
// flat areas and gradients don't acquire a halo. Leave colored pixels alone.
// Keep the original row for the next pass to avoid directional feedback.
fn restore_strokes(pixels: &mut [u32], width: usize, previous: &mut [u32]) {
    let green = |p: u32| ((p >> 8) & 255) as i32;
    let contrast = |a: u32, c: i32, b: u32| {
        let (lo, hi) = (green(a), green(b));
        c - c.clamp(lo.min(hi), lo.max(hi))
    };
    previous.copy_from_slice(&pixels[..width]);
    for y in 1..pixels.len() / width - 1 {
        let (rows, next) = pixels.split_at_mut((y + 1) * width);
        let line = &mut rows[y * width..];
        previous[0] = line[0];
        for x in 1..width - 1 {
            let p = line[x];
            let above = std::mem::replace(&mut previous[x], p);
            let c = green(p);
            if c == 0 || c == 255 || p & 0xffffff != c as u32 * 0x010101 {
                continue;
            }
            let dx = contrast(previous[x - 1], c, line[x + 1]);
            let dy = contrast(above, c, next[x]);
            // Limit the correction to 12 levels. Keep all three channels
            // equal and retain the original high byte.
            let level = (c + ((dx + dy) / 8).clamp(-12, 12)).clamp(0, 255);
            line[x] = (p & 0xff000000) | (level as u32 * 0x010101);
        }
    }
}

impl Reduction {
    pub fn matches(&self, size: [usize; 4]) -> bool {
        self.size == size
    }

    pub fn invalidate(&mut self) {
        self.ready = false;
    }

    // Back off on sustained expense. Do not oscillate between filters while
    // viewing the same size. A resize or new session can try again.
    fn account(&mut self, cost: Duration) {
        if cost >= Duration::from_millis(6) {
            self.slow += 1;
        } else {
            self.slow = self.slow.saturating_sub(1);
        }
    }

    pub fn get(
        &mut self,
        input: &[u32],
        [w, h]: [usize; 2],
        [width, height]: [usize; 2],
    ) -> Option<&[u32]> {
        // Beyond the pixel budget or for small reductions, let Windows
        // filter as before. The limit also bounds the tap count and memory.
        let compact = width.max(height) <= COMPACT_EDGE && width >= 3 && height >= 3;
        if w > 4096
            || h > 4096
            || width == 0
            || height == 0
            || width >= w
            || height >= h
            || (!compact && (width > w / 2 || height > h / 2))
            || width * height > MAX_OUTPUT
            || w > width * (MAX_TAPS - 1)
            || h > height * (MAX_TAPS - 1)
            || input.len() < w * h
        {
            *self = Self::default();
            return None;
        }
        let size = [w, h, width, height];
        if !self.matches(size) {
            *self = Self {
                size,
                pixels: vec![0; width * height],
                columns: (0..width).map(|x| Span::new(w, width, x)).collect(),
                row: vec![[0; 4]; w],
                previous: vec![0; if compact { width } else { 0 }],
                ..Self::default()
            };
        }
        if !self.ready {
            if self.slow >= 4 {
                self.pixels = Vec::new();
                return None;
            }
            let started = Instant::now();
            for (y, out) in self.pixels.chunks_exact_mut(width).enumerate() {
                let span = Span::new(h, height, y);
                self.row.fill([0; 4]);
                let lines = &input[span.at * w..(span.at + span.n) * w];
                for (line, &weight) in lines.chunks_exact(w).zip(&span.weights) {
                    // SAFETY: a shared u32 slice contains only initialized
                    // bytes, with no padding. Borrow its exact byte length
                    // for one SIMD-friendly, contiguous weighted scan.
                    let bytes = unsafe {
                        std::slice::from_raw_parts(
                            line.as_ptr().cast::<u8>(),
                            std::mem::size_of_val(line),
                        )
                    };
                    for (p, &c) in self.row.as_flattened_mut().iter_mut().zip(bytes) {
                        *p += u16::from(c) * weight;
                    }
                }
                for (p, span) in out.iter_mut().zip(&self.columns) {
                    *p = span.color(&self.row);
                }
            }
            if compact {
                restore_strokes(&mut self.pixels, width, &mut self.previous);
            }
            self.ready = true;
            self.account(started.elapsed());
        }
        Some(&self.pixels)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn single_pixel_lines_remain_visible_at_every_phase() {
        // Both horizontal and vertical strokes, including fractional
        // reductions and strokes that straddle two output pixels.
        for (input, output) in [(36, 12), (37, 12), (42, 10), (37, 4)] {
            for x in 0..input {
                let mut down = Reduction::default();
                let mut image = vec![0xff000000; input * input];
                for i in 0..input {
                    image[i * input + x] |= 0x00ff0000;
                    image[x * input + i] |= 0x0000ff00;
                }
                let scaled = down.get(&image, [input, input], [output, output]).unwrap();
                let expected = 255. * output as f64 / input as f64;
                let vertical = scaled[..output]
                    .iter()
                    .map(|c| (c >> 16) & 255)
                    .sum::<u32>();
                let horizontal = scaled
                    .iter()
                    .step_by(output)
                    .map(|c| (c >> 8) & 255)
                    .sum::<u32>();
                for level in [vertical, horizontal] {
                    assert!((f64::from(level) - expected).abs() <= 2.);
                }
            }
        }
    }

    #[test]
    fn fractional_and_rotated_sizes_keep_exact_solid_colors_and_ignore_padding() {
        let mut down = Reduction::default();
        for (w, h, dw, dh) in [(35, 98, 12, 27), (98, 35, 27, 12), (209, 160, 14, 11)] {
            for value in [0xff000000, 0xff132fcd, 0xffffffff] {
                let mut image = vec![value; w * h];
                image.extend([0; 16]);
                down.invalidate();
                let result = down.get(&image, [w, h], [dw, dh]).unwrap();
                assert_eq!(result.len(), dw * dh);
                assert!(result.iter().all(|&c| c == value));
            }
        }
    }

    #[test]
    fn stable_repaints_reuse_pixels_and_a_new_frame_refreshes_them() {
        let mut down = Reduction::default();
        let mut input = vec![0xffffffff; 81];
        let pixels = down.get(&input, [9, 9], [3, 3]).unwrap().as_ptr();
        input.fill(0);
        assert_eq!(down.get(&input, [9, 9], [3, 3]).unwrap()[0], 0xffffffff);
        down.invalidate();
        let output = down.get(&input, [9, 9], [3, 3]).unwrap();
        assert_eq!(pixels, output.as_ptr());
        assert_eq!(output, [0; 9]);
        assert!(down.get(&input, [9, 9], [9, 9]).is_none());
        assert!(down.pixels.is_empty());
        assert!(down.get(&input, [9, 9], [0, 0]).is_none());
        assert!(down.get(&input, [10, 10], [4, 4]).is_none());
    }

    #[test]
    fn compact_viewers_use_coverage_even_with_fit_decoder_frames() {
        let mut down = Reduction::default();
        let input = vec![0xffc1713e; 336 * 720];
        for target in [[193, 420], [241, 525], [290, 630]] {
            let small = down.get(&input, [336, 720], target).unwrap();
            assert!(small.iter().all(|&p| p == 0xffc1713e));
        }
        assert!(down.get(&input, [336, 720], [340, 735]).is_none());
    }

    #[test]
    fn thin_gray_strokes_gain_contrast_but_flat_edges_and_colors_do_not_change() {
        let mut image = [0xff242424; 5 * 5];
        for row in image.as_chunks_mut::<5>().0 {
            row[2] = 0xff808080;
        }
        image[7] = 0xff786696;
        let mut scratch = [0; 5];
        restore_strokes(&mut image, 5, &mut scratch);
        assert_eq!(image[12], 0xff8b8b8b);
        assert_eq!(image[7], 0xff786696);
        assert_eq!(image[11], 0xff242424);
        let mut edge = [0xff202020; 25];
        edge[10..].fill(0xffdddddd);
        let old = edge;
        restore_strokes(&mut edge, 5, &mut scratch);
        assert_eq!(edge, old);
    }

    #[test]
    fn repeated_high_cost_yields_to_windows_until_a_size_change() {
        let mut down = Reduction::default();
        let input = vec![0xff123456; 144];
        down.get(&input, [12, 12], [4, 4]).unwrap();
        down.invalidate();
        down.slow = 0;
        down.account(Duration::from_millis(7));
        down.account(Duration::from_millis(2));
        assert_eq!(down.slow, 0);
        for _ in 0..4 {
            down.account(Duration::from_millis(7));
        }
        assert!(down.get(&input, [12, 12], [4, 4]).is_none());
        assert!(down.pixels.is_empty());
        assert!(down.get(&input, [12, 12], [3, 3]).is_some());
    }
}
