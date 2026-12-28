//! Schnelles Nachschlagen, was in der Nähe einer Stelle liegt.

use crate::{GRID_HEIGHT, GRID_WIDTH, Position};

/// Nummern gerader Stücke, sortiert nach den Feldern, in deren Nähe sie liegen. Danach wird in
/// jedem Schritt für jedes Auto mehrmals gefragt, und ein großer Schauplatz hat Hunderte davon.
#[derive(Debug, Default)]
pub(crate) struct Cells(Vec<Vec<u16>>);

impl Cells {
    /// Größe eines Felds in Kacheln.
    const SIZE: f32 = 4.0;
    const COLUMNS: usize = GRID_WIDTH as usize / Self::SIZE as usize + 1;
    const ROWS: usize = GRID_HEIGHT as usize / Self::SIZE as usize + 1;

    /// Sortiert Strecken zwischen zwei Punkten in alle Felder, die ihnen näher als `reach` sind.
    pub(crate) fn sorted(ends: impl Iterator<Item = (Position, Position, f32)>) -> Self {
        let mut cells = vec![Vec::new(); Self::COLUMNS * Self::ROWS];
        for (number, (from, to, reach)) in ends.enumerate() {
            let low = Position { x: from.x.min(to.x) - reach, y: from.y.min(to.y) - reach };
            let high = Position { x: from.x.max(to.x) + reach, y: from.y.max(to.y) + reach };
            for (index, cell) in cells.iter_mut().enumerate() {
                let [x, y] =
                    [index % Self::COLUMNS, index / Self::COLUMNS].map(|at| at as f32 * Self::SIZE);
                if x <= high.x && x + Self::SIZE >= low.x && y <= high.y && y + Self::SIZE >= low.y
                {
                    cell.push(number as u16);
                }
            }
        }
        Self(cells)
    }

    pub(crate) fn at(&self, at: Position) -> impl Iterator<Item = usize> + '_ {
        let [column, row] = [at.x, at.y].map(|value| (value / Self::SIZE) as usize);
        let cell =
            self.0.get(row.min(Self::ROWS - 1) * Self::COLUMNS + column.min(Self::COLUMNS - 1));
        cell.into_iter().flatten().copied().map(usize::from)
    }
}
