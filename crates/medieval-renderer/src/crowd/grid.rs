//! Who stands near whom: men sorted into squares of the battlefield.

use glam::Vec2;

/// At least the farthest anybody looks for a neighbour.
const SQUARE: f32 = 3.4;

#[derive(Clone, Debug, Default)]
pub(super) struct Grid {
    columns: usize,
    rows: usize,
    /// Where each square's men begin in `men`, and one more.
    starts: Vec<u32>,
    men: Vec<u32>,
    squares: Vec<u32>,
}

impl Grid {
    pub(super) fn fill(&mut self, field: Vec2, men: impl Iterator<Item = Vec2>) {
        self.columns = (field.x / SQUARE).ceil().clamp(1.0, 512.0) as usize;
        self.rows = (field.y / SQUARE).ceil().clamp(1.0, 512.0) as usize;
        self.squares.clear();
        let (columns, rows) = (self.columns, self.rows);
        self.squares.extend(men.map(|at| {
            let [x, y] = square(at, columns, rows);
            (y * columns + x) as u32
        }));
        self.starts.clear();
        self.starts.resize(columns * rows + 1, 0);
        for &square in &self.squares {
            self.starts[square as usize] += 1;
        }
        let mut sum = 0;
        for start in &mut self.starts {
            sum += *start;
            *start = sum;
        }
        self.men.clear();
        self.men.resize(self.squares.len(), 0);
        for (man, &square) in self.squares.iter().enumerate() {
            let start = &mut self.starts[square as usize];
            *start -= 1;
            self.men[*start as usize] = man as u32;
        }
    }

    /// Calls `with` for everybody in the squares about `at`.
    pub(super) fn around(&self, at: Vec2, mut with: impl FnMut(usize)) {
        if self.starts.is_empty() {
            return;
        }
        let [x, y] = square(at, self.columns, self.rows);
        for row in y.saturating_sub(1)..=(y + 1).min(self.rows - 1) {
            let first = row * self.columns + x.saturating_sub(1);
            let last = row * self.columns + (x + 1).min(self.columns - 1);
            let range = self.starts[first] as usize..self.starts[last + 1] as usize;
            for &man in &self.men[range] {
                with(man as usize);
            }
        }
    }
}

fn square(at: Vec2, columns: usize, rows: usize) -> [usize; 2] {
    let on = |value: f32, count: usize| ((value / SQUARE).max(0.0) as usize).min(count - 1);
    [on(at.x, columns), on(at.y, rows)]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn neighbours_are_found_across_squares_and_beyond_the_edge() {
        let men = [
            Vec2::new(3.3, 3.3),
            Vec2::new(3.5, 3.5),
            Vec2::new(30.0, 30.0),
            Vec2::new(-1.0, 2.0),
        ];
        let mut grid = Grid::default();
        grid.fill(Vec2::splat(40.0), men.into_iter());
        let mut found = Vec::new();
        grid.around(men[0], |man| found.push(man));
        found.sort_unstable();
        assert_eq!(found, [0, 1, 3]);
    }
}
