//! Which cell of a table is where.

use std::collections::HashMap;

use crate::page::Id;

/// A cell and the rows and columns it goes over.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cell {
    pub id: Id,
    pub row: u32,
    pub column: u32,
    pub rows: u32,
    pub columns: u32,
    pub row_header: bool,
    pub column_header: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Grid {
    pub rows: u32,
    pub columns: u32,
    /// In the order of the page.
    pub cells: Vec<Cell>,
    at: HashMap<(u32, u32), usize>,
}

/// What is known of a cell before it has its place.
#[derive(Clone, Copy, Debug, Default)]
pub struct Given {
    pub id: Id,
    pub rows: u32,
    pub columns: u32,
    pub row_header: bool,
    pub column_header: bool,
}

/// (As HTML has it: <https://html.spec.whatwg.org/multipage/#dom-td-colspan>.)
const MOST: u32 = 1000;
/// And of all the places in a table, after which a cell has one: a few cells could else be so
/// large, each of them, that no memory has room for it.
const MOST_PLACES: usize = 1_000_000;

impl Grid {
    /// Of the rows with their cells.
    /// <https://html.spec.whatwg.org/multipage/#forming-a-table>
    pub fn new(rows: &[Vec<Given>]) -> Grid {
        let mut grid = Grid { rows: rows.len() as u32, ..Default::default() };
        for (row, cells) in rows.iter().enumerate() {
            let row = row as u32;
            let mut column = 0;
            for given in cells {
                while grid.at.contains_key(&(row, column)) {
                    column += 1;
                }
                let columns = given.columns.clamp(1, MOST);
                // (0: to the end of the table.)
                let left = grid.rows - row;
                let rows = if given.rows == 0 { left } else { given.rows.min(left) };
                let is_too_much = grid.at.len() + rows as usize * columns as usize > MOST_PLACES;
                let (rows, columns) = if is_too_much { (1, 1) } else { (rows, columns) };
                for r in row..row + rows {
                    for c in column..column + columns {
                        grid.at.entry((r, c)).or_insert(grid.cells.len());
                    }
                }
                grid.cells.push(Cell { id: given.id, row, column, rows, columns, row_header: given.row_header, column_header: given.column_header });
                column += columns;
                grid.columns = grid.columns.max(column);
            }
        }
        grid
    }

    pub fn at(&self, row: u32, column: u32) -> Option<&Cell> {
        self.at.get(&(row, column)).map(|index| &self.cells[*index])
    }

    pub fn cell(&self, id: Id) -> Option<&Cell> {
        self.cells.iter().find(|cell| cell.id == id)
    }

    pub fn index(&self, id: Id) -> Option<usize> {
        self.cells.iter().position(|cell| cell.id == id)
    }

    /// The headers above a cell, the nearest first.
    pub fn column_headers(&self, cell: &Cell) -> Vec<Id> {
        let mut found: Vec<Id> = vec![];
        for row in (0..cell.row).rev() {
            if let Some(above) = self.at(row, cell.column).filter(|above| above.column_header) {
                if !found.contains(&above.id) {
                    found.push(above.id);
                }
            }
        }
        found
    }

    /// Those beside it.
    pub fn row_headers(&self, cell: &Cell) -> Vec<Id> {
        let mut found: Vec<Id> = vec![];
        for column in (0..cell.column).rev() {
            if let Some(beside) = self.at(cell.row, column).filter(|beside| beside.row_header) {
                if !found.contains(&beside.id) {
                    found.push(beside.id);
                }
            }
        }
        found
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cell(id: Id, rows: u32, columns: u32) -> Given {
        Given { id, rows, columns, ..Default::default() }
    }

    /// (`tables.html` of the harness.)
    #[test]
    fn spans() {
        let header = |id| Given { column_header: true, ..cell(id, 1, 1) };
        let beside = Given { row_header: true, ..cell(4, 1, 1) };
        let grid = Grid::new(&[
            vec![header(1), header(2), header(3)],
            vec![beside, cell(5, 1, 2)],
            vec![cell(6, 2, 1), cell(7, 1, 1), cell(8, 1, 1)],
            vec![cell(9, 1, 1), cell(10, 1, 1)],
        ]);
        assert_eq!((grid.rows, grid.columns), (4, 3));
        assert_eq!(grid.at(1, 2).unwrap().id, 5);
        assert_eq!(grid.at(3, 0).unwrap().id, 6);
        assert_eq!(grid.at(3, 1).unwrap().id, 9);
        assert!(grid.at(4, 0).is_none());
        assert_eq!(grid.column_headers(grid.cell(9).unwrap()), [2]);
        assert_eq!(grid.row_headers(grid.cell(5).unwrap()), [4]);
        assert_eq!(grid.row_headers(grid.cell(9).unwrap()), []);
        assert_eq!(grid.index(10), Some(9));
    }

    #[test]
    fn nor_with_many_cells() {
        let rows: Vec<Vec<Given>> = (1..=3000).map(|id| vec![cell(id, 0, 1000)]).collect();
        let grid = Grid::new(&rows);
        assert!(grid.at.len() <= MOST_PLACES + rows.len() && grid.cells.len() == 3000);
    }

    #[test]
    fn a_page_cannot_make_it_huge() {
        let grid = Grid::new(&[vec![cell(1, 0, u32::MAX)], vec![cell(2, u32::MAX, 1)]]);
        assert_eq!((grid.rows, grid.columns), (2, 1001));
    }
}
