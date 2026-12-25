//! The remote picture. Decoded areas are collected here and shown together, so the screen never shows half a frame.
//! The connection never waits for the interface: while that is busy, changes add up and go out as one frame.

/// Side of the squares in which changes are tracked.
const TILE: usize = 64;

#[derive(Default)]
pub struct Picture {
    width: usize,
    height: usize,
    /// RGBA in memory order.
    px: Vec<u32>,
    changed: Vec<bool>,
    count: usize,
}

impl Picture {
    fn columns(&self) -> usize {
        self.width.div_ceil(TILE)
    }
    /// How many squares changed since the last `take`.
    pub fn changed(&self) -> usize {
        self.count
    }
    /// Paints 0x00RRGGBB pixels at x, y. True if the picture has a new size.
    /// Servers often send areas again that look the same; those do not count as changes.
    pub fn paint(&mut self, src: &[u32], x: usize, y: usize, w: usize, size: (usize, usize)) -> bool {
        let new = (self.width, self.height) != size;
        if new {
            (self.width, self.height) = size;
            self.px = vec![0xFF00_0000; size.0 * size.1];
            self.changed = vec![true; self.columns() * size.1.div_ceil(TILE)];
            self.count = self.changed.len();
        }
        if w == 0 || x + w > self.width {
            return new;
        }
        let columns = self.columns();
        for (row, line) in src.chunks_exact(w).enumerate().take(self.height.saturating_sub(y)) {
            let start = (y + row) * self.width;
            let mut from = 0;
            while from < w {
                let column = (x + from) / TILE;
                let to = ((column + 1) * TILE - x).min(w);
                let old = &mut self.px[start + x + from..start + x + to];
                let mut diff = 0;
                for (o, s) in old.iter_mut().zip(&line[from..to]) {
                    let p = (s.swap_bytes() >> 8) | 0xFF00_0000;
                    diff |= *o ^ p;
                    *o = p;
                }
                let tile = (y + row) / TILE * columns + column;
                if diff != 0 && !self.changed[tile] {
                    self.changed[tile] = true;
                    self.count += 1;
                }
                from = to;
            }
        }
        new
    }
    /// Everything that changed, as one message: width, height, number of areas, 0, then x, y, width and height of each
    /// area (all u16 LE), then the RGBA pixels of each area.
    pub fn take(&mut self) -> Vec<u8> {
        let columns = self.columns();
        // Neighbours in a row form a strip, and equal strips below each other form one area
        let (mut areas, mut open): (Vec<[usize; 4]>, Vec<usize>) = (vec![], vec![]);
        for (r, row) in self.changed.chunks(columns.max(1)).enumerate() {
            let (mut c, mut next) = (0, vec![]);
            while c < columns {
                if !row[c] {
                    c += 1;
                    continue;
                }
                let from = c;
                while c < columns && row[c] {
                    c += 1
                }
                match open.iter().find(|&&i| areas[i][0] == from && areas[i][2] == c) {
                    Some(&i) => {
                        areas[i][3] = r + 1;
                        next.push(i)
                    }
                    None => {
                        areas.push([from, r, c, r + 1]);
                        next.push(areas.len() - 1)
                    }
                }
            }
            open = next;
        }
        self.changed.fill(false);
        self.count = 0;
        let mut out = Vec::new();
        let mut head = vec![self.width, self.height, areas.len(), 0];
        for a in &mut areas {
            *a = [a[0] * TILE, a[1] * TILE, (a[2] * TILE).min(self.width), (a[3] * TILE).min(self.height)];
            head.extend([a[0], a[1], a[2] - a[0], a[3] - a[1]])
        }
        out.reserve_exact(head.len() * 2 + areas.iter().map(|a| (a[2] - a[0]) * (a[3] - a[1]) * 4).sum::<usize>());
        out.extend(head.iter().flat_map(|n| (*n as u16).to_le_bytes()));
        for [l, t, r, b] in areas {
            for y in t..b {
                out.extend(self.px[y * self.width + l..y * self.width + r].iter().flat_map(|p| p.to_le_bytes()))
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn areas(b: &[u8]) -> Vec<[u16; 4]> {
        let v: Vec<u16> = b.chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        v[4..4 + v[2] as usize * 4].chunks(4).map(|c| [c[0], c[1], c[2], c[3]]).collect()
    }
    #[test]
    fn collects_only_real_changes() {
        let mut p = Picture::default();
        assert!(p.paint(&[0x112233], 150, 70, 1, (200, 130)));
        let b = p.take();
        assert_eq!(areas(&b), [[0, 0, 200, 130]]);
        assert_eq!(b.len(), 16 + 200 * 130 * 4);
        let at = 16 + (70 * 200 + 150) * 4;
        assert_eq!(b[at..at + 4], [0x11, 0x22, 0x33, 0xFF]);
        // The same pixel again changes nothing
        assert!(!p.paint(&[0x112233], 150, 70, 1, (200, 130)));
        assert_eq!(p.changed(), 0);
        // Many small updates become few areas, cut at the edge
        for x in 0..200 {
            p.paint(&[0xFFFFFF; 130], x, 0, 1, (200, 130));
        }
        assert_eq!(p.changed(), 12);
        p.take();
        p.paint(&[1, 1], 63, 0, 2, (200, 130));
        p.paint(&[1], 199, 129, 1, (200, 130));
        assert_eq!(areas(&p.take()), [[0, 0, 128, 64], [192, 128, 8, 2]]);
        // Outside of the picture: ignored
        p.paint(&[7; 4], 198, 0, 4, (200, 130));
        assert_eq!(p.changed(), 0);
    }
}
