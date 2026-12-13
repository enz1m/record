//! A session owns its center-focus mask and scratch buffers only while enabled.
use crate::model::Resolution;
const STEP: usize = 12;
type Cell = [u32; 4];

pub struct Filter {
    res: Resolution,
    mask: Vec<u16>,
    coarse: Vec<Cell>,
    smooth: Vec<Cell>,
    row: Vec<[u32; 3]>,
}
impl Filter {
    pub fn new(res: Resolution) -> Self {
        let (w, h) = res.dims();
        let n = (w as usize).div_ceil(STEP);
        let m = (h as usize).div_ceil(STEP);
        let mask = (0..w * h)
            .map(|i| {
                let x = (i % w) as f32 / w as f32;
                let y = (i / w) as f32 / h as f32;
                let d = (((x - 0.5) / 0.306).powi(2) + ((y - 0.52) / 0.525).powi(2)).sqrt();
                let weight = ((d - 0.65) / 0.42).clamp(0., 1.);
                (weight * weight * (3. - 2. * weight) * 256.).round() as u16
            })
            .collect();
        Self {
            res,
            mask,
            coarse: vec![[0; 4]; n * m],
            smooth: vec![[0; 4]; n * m],
            row: vec![[0; 3]; n + 1],
        }
    }
    pub fn apply(&mut self, frame: &mut [u8]) {
        assert_eq!(frame.len(), self.res.bytes());
        let width = self.res.dims().0 as usize;
        let nw = width.div_ceil(STEP);
        let nh = self.coarse.len() / nw;
        // Reduce in 12-pixel runs: avoid two variable divisions per pixel.
        self.coarse.fill([0; 4]);
        for (y, line) in frame.chunks_exact(width * 4).enumerate() {
            let dst = &mut self.coarse[(y / STEP) * nw..][..nw];
            for (cell, span) in dst.iter_mut().zip(line.chunks(STEP * 4)) {
                let mut accum = [0u32; 3];
                for p in span.as_chunks::<4>().0 {
                    for k in 0..3 {
                        accum[k] += p[k] as u32
                    }
                }
                for k in 0..3 {
                    cell[k] += accum[k]
                }
                cell[3] += (span.len() / 4) as u32;
            }
        }
        for cell in &mut self.coarse {
            for k in 0..3 {
                cell[k] /= cell[3]
            }
        }
        for j in 0..nh {
            for i in 0..nw {
                let mut sum = [0u32; 3];
                for (y, wy) in [(j.saturating_sub(1), 1), (j, 2), ((j + 1).min(nh - 1), 1)] {
                    for (x, wx) in [(i.saturating_sub(1), 1), (i, 2), ((i + 1).min(nw - 1), 1)] {
                        for (k, v) in sum.iter_mut().enumerate() {
                            *v += self.coarse[y * nw + x][k] * wx * wy
                        }
                    }
                }
                for (k, v) in sum.iter().enumerate() {
                    self.smooth[j * nw + i][k] = (v + 8) / 16
                }
            }
        }
        let s = STEP as u32;
        // Bilinear reconstruction is separable. Interpolate the vertical terms
        // once per coarse column per scanline; round only after both axes.
        for (y, line) in frame.chunks_exact_mut(width * 4).enumerate() {
            let y0 = y.saturating_sub(STEP / 2);
            let v = y0 / STEP;
            let dy = (y0 % STEP) as u32;
            let v1 = (v + 1).min(nh - 1);
            for i in 0..nw {
                for k in 0..3 {
                    self.row[i][k] =
                        self.smooth[v * nw + i][k] * (s - dy) + self.smooth[v1 * nw + i][k] * dy;
                }
            }
            self.row[nw] = self.row[nw - 1];
            let mask = &self.mask[y * width..][..width];
            for (x, (px, &a)) in line.as_chunks_mut::<4>().0.iter_mut().zip(mask).enumerate() {
                if a == 0 {
                    continue;
                }
                let u = x.saturating_sub(STEP / 2);
                let dx = (u % STEP) as u32;
                let left = self.row[u / STEP];
                let right = self.row[u / STEP + 1];
                let a = a as u32;
                for k in 0..3 {
                    let bl = (left[k] * (s - dx) + right[k] * dx) / (s * s);
                    px[k] = ((px[k] as u32 * (256 - a) + bl * a + 128) >> 8) as u8;
                }
            }
        }
    }
}
