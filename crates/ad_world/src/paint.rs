//! A layer of dirt, snow, blood or paint on a floor that scripts can wipe away and add to.

use std::collections::BTreeSet;

use ad_core::Color;
use serde::{Deserialize, Serialize};

/// Most cells along one side.
pub const MAX_PAINT_CELLS: u32 = 512;

/// The actor's position is the corner with the smallest X and Z, at the height of the floor.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PaintLayerComponent {
    pub cells_x: u32,
    pub cells_z: u32,
    /// Size of a cell in metres.
    pub cell: f32,
    pub color: Color,
    pub roughness: f32,
    /// Light the paint gives off by itself, so that it can be found in the dark.
    pub glow_color: Color,
    pub glow: f32,
    /// How long a wiped place stays wet and shiny, in seconds.
    pub drying: f32,
    /// What is painted at the start: cells in rows, as `count x value` pairs like `120x0 8x255`.
    #[serde(default)]
    pub start: String,
    #[serde(skip)]
    pub runtime: PaintState,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct PaintState {
    /// 0 is clean, 255 covered.
    pub paint: Vec<u8>,
    /// 0 is dry. Every computer works this out for itself.
    pub wet: Vec<f32>,
    /// Cells that others have not heard about yet.
    pub changed: BTreeSet<u32>,
    /// Grows with every change that can be seen.
    pub revision: u64,
}

impl Default for PaintLayerComponent {
    fn default() -> Self {
        Self {
            cells_x: 40,
            cells_z: 40,
            cell: 0.25,
            color: Color::rgb(0.10, 0.08, 0.05),
            roughness: 0.9,
            glow_color: Color::rgb(0.6, 0.9, 0.3),
            glow: 0.05,
            drying: 20.0,
            start: "1600x255".into(),
            runtime: PaintState::default(),
        }
    }
}

impl PaintLayerComponent {
    pub fn cells(&self) -> usize {
        (self.cells_x.min(MAX_PAINT_CELLS) * self.cells_z.min(MAX_PAINT_CELLS)) as usize
    }

    /// The paint as it is written in the level.
    pub fn starting_paint(&self) -> Vec<u8> {
        let mut paint = Vec::with_capacity(self.cells());
        for run in self.start.split_whitespace() {
            let Some((count, value)) = run.split_once('x') else {
                continue;
            };
            if let (Ok(count), Ok(value)) = (count.parse::<usize>(), value.parse::<u8>()) {
                let room = self.cells() - paint.len();
                paint.extend(std::iter::repeat_n(value, count.min(room)));
            }
        }
        paint.resize(self.cells(), 0);
        paint
    }

    /// The paint as it is now, written like `start`.
    pub fn to_text(&self) -> String {
        let start;
        let paint = if self.runtime.paint.len() == self.cells() {
            &self.runtime.paint
        } else {
            start = self.starting_paint();
            &start
        };
        let runs = paint.chunk_by(|a, b| a == b);
        let runs: Vec<String> = runs.map(|run| format!("{}x{}", run.len(), run[0])).collect();
        runs.join(" ")
    }

    /// Puts back what [`Self::to_text`] wrote. False if it is from a floor of another size.
    pub fn set_text(&mut self, text: &str) -> bool {
        let count = |run: &str| run.split_once('x')?.0.parse::<usize>().ok();
        let cells = text.split_whitespace().map(count);
        if cells.sum::<Option<usize>>() != Some(self.cells()) {
            return false;
        }
        self.prepare();
        let level = std::mem::replace(&mut self.start, text.to_string());
        let paint = self.starting_paint();
        self.start = level;
        for (index, value) in paint.into_iter().enumerate() {
            if self.runtime.paint[index] != value {
                self.runtime.paint[index] = value;
                self.runtime.changed.insert(index as u32);
            }
        }
        self.runtime.revision += 1;
        true
    }

    /// Fills in the runtime state. Call before reading or changing it.
    pub fn prepare(&mut self) {
        if self.runtime.paint.len() != self.cells() {
            self.runtime = PaintState {
                paint: self.starting_paint(),
                wet: vec![0.0; self.cells()],
                changed: BTreeSet::new(),
                revision: 1,
            };
        }
    }

    /// Changes the paint within `radius` of (x, z), given relative to the layer's corner, by
    /// `amount` (1 is a full coat, negative wipes). Returns the area in square metres that was
    /// covered or wiped.
    pub fn brush(&mut self, x: f32, z: f32, radius: f32, amount: f32) -> f32 {
        self.prepare();
        let cell = self.cell.max(0.01);
        let (columns, rows) = (self.cells_x.min(MAX_PAINT_CELLS), self.cells_z.min(MAX_PAINT_CELLS));
        let range = |at: f32, count: u32| {
            let from = ((at - radius) / cell).floor().clamp(0.0, count as f32) as u32;
            let to = ((at + radius) / cell).ceil().clamp(0.0, count as f32) as u32;
            from..to
        };
        let mut sum = 0.0;
        for row in range(z, rows) {
            for column in range(x, columns) {
                let dx = (column as f32 + 0.5) * cell - x;
                let dz = (row as f32 + 0.5) * cell - z;
                // Full strength in the middle, soft towards the edge.
                let force = ((1.0 - dx.hypot(dz) / radius.max(0.01)) * 2.0).clamp(0.0, 1.0);
                if force <= 0.0 {
                    continue;
                }
                let index = (row * columns + column) as usize;
                let old = self.runtime.paint[index];
                let step = amount * force * 255.0;
                // Weak brushes still get there, however short the frame.
                let step = if step.abs() < 1.0 { step.signum() } else { step };
                let new = (f32::from(old) + step).clamp(0.0, 255.0) as u8;
                if amount < 0.0 && self.runtime.wet[index] < force {
                    self.runtime.wet[index] = force;
                    self.runtime.revision += 1;
                }
                if new != old {
                    self.runtime.paint[index] = new;
                    self.runtime.changed.insert(index as u32);
                    self.runtime.revision += 1;
                    sum += f32::from(old.abs_diff(new)) / 255.0;
                }
            }
        }
        sum * cell * cell
    }

    /// Sets a cell to what another computer says.
    pub fn set_cell(&mut self, index: u32, value: u8) {
        self.prepare();
        let index = index as usize;
        if let Some(cell) = self.runtime.paint.get_mut(index) {
            if *cell != value {
                if value < *cell {
                    self.runtime.wet[index] = 1.0;
                }
                *cell = value;
                self.runtime.revision += 1;
            }
        }
    }

    /// Painted area in square metres between two corners relative to the layer's own.
    pub fn area(&self, from: [f32; 2], to: [f32; 2]) -> f32 {
        let start;
        let paint = if self.runtime.paint.len() == self.cells() {
            &self.runtime.paint
        } else {
            start = self.starting_paint();
            &start
        };
        let columns = self.cells_x.min(MAX_PAINT_CELLS) as usize;
        let mut sum = 0u64;
        for (index, value) in paint.iter().enumerate().filter(|(_, v)| **v > 0) {
            let x = ((index % columns) as f32 + 0.5) * self.cell;
            let z = ((index / columns) as f32 + 0.5) * self.cell;
            if x >= from[0] && x < to[0] && z >= from[1] && z < to[1] {
                sum += u64::from(*value);
            }
        }
        sum as f32 / 255.0 * self.cell * self.cell
    }

    pub fn dry(&mut self, dt: f32) {
        let step = dt / self.drying.max(0.1);
        let mut any = false;
        for wet in self.runtime.wet.iter_mut().filter(|w| **w > 0.0) {
            *wet = (*wet - step).max(0.0);
            any = true;
        }
        if any {
            self.runtime.revision += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layer() -> PaintLayerComponent {
        PaintLayerComponent {
            cells_x: 8,
            cells_z: 4,
            cell: 0.5,
            start: "8x0 24x255".into(),
            ..Default::default()
        }
    }

    #[test]
    fn a_mop_wipes_what_is_under_it_and_leaves_it_wet() {
        let mut floor = layer();
        assert_eq!(floor.area([0.0, 0.0], [4.0, 2.0]), 6.0);
        assert_eq!(floor.area([0.0, 0.0], [4.0, 0.5]), 0.0, "the first row is clean");
        let mut wiped = 0.0;
        for _ in 0..200 {
            wiped += floor.brush(1.0, 1.25, 0.8, -0.05);
        }
        assert!(wiped > 1.0, "{wiped}");
        assert!((floor.area([0.0, 0.0], [4.0, 2.0]) + wiped - 6.0).abs() < 0.01);
        assert_eq!(floor.runtime.paint[2 * 8 + 1], 0);
        assert_eq!(floor.runtime.paint[2 * 8 + 7], 255, "far away nothing changes");
        assert!(floor.runtime.wet[2 * 8 + 1] > 0.5);
        floor.dry(60.0);
        assert!(floor.runtime.wet.iter().all(|w| *w == 0.0));

        // Another computer follows cell by cell.
        let mut other = layer();
        for index in std::mem::take(&mut floor.runtime.changed) {
            other.set_cell(index, floor.runtime.paint[index as usize]);
        }
        assert_eq!(other.runtime.paint, floor.runtime.paint);
        assert!(other.runtime.wet[2 * 8 + 1] > 0.5);
        other.set_cell(9999, 3);
    }

    #[test]
    fn a_floor_can_be_kept_and_put_back() {
        let mut floor = layer();
        assert_eq!(floor.to_text(), "8x0 24x255");
        floor.brush(1.0, 1.25, 0.8, -0.4);
        let mut later = layer();
        assert!(later.set_text(&floor.to_text()));
        assert_eq!(later.runtime.paint, floor.runtime.paint);
        assert_eq!(later.runtime.changed, floor.runtime.changed);
        assert_eq!(later.start, "8x0 24x255");
        assert!(later.runtime.wet.iter().all(|wet| *wet == 0.0));
        for other in ["", "31x0", "8x0 24", "99999999999999999999x1"] {
            assert!(!later.set_text(other), "{other}");
        }
        assert_eq!(later.runtime.paint, floor.runtime.paint);
    }

    #[test]
    fn broken_level_data_gives_a_clean_floor() {
        let mut floor = layer();
        floor.start = "999999x7 x 3 12x400 nonsense".into();
        assert_eq!(floor.starting_paint(), vec![7; 32]);
        assert_eq!(floor.brush(-50.0, 900.0, 1.0, -1.0), 0.0);
    }
}
