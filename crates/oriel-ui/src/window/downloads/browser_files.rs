//! Files that the browser has kept without telling the user. They are in no queue, so they
//! are remembered here, and only until the program ends.

use super::direct::Row;
use std::{
    collections::VecDeque,
    sync::{Mutex, MutexGuard},
};

const MOST_FILES: usize = 20;
/// The numbers of the queue are far below.
const FIRST_ID: u64 = 1 << 63;

struct File {
    row: Row,
    /// The newest download in the queue when this file came.
    after: Option<u64>,
}

struct Files {
    files: VecDeque<File>,
    next_id: u64,
}

static FILES: Mutex<Files> = Mutex::new(Files::new());

fn files() -> MutexGuard<'static, Files> {
    FILES.lock().unwrap_or_else(|error| error.into_inner())
}

impl Files {
    const fn new() -> Self {
        Self {
            files: VecDeque::new(),
            next_id: FIRST_ID,
        }
    }

    fn add(&mut self, mut row: Row, queue: &[Row]) {
        // Clicked again, the same file replaces its old row.
        let is_same = |old: &File| old.row.name == row.name && old.row.folder == row.folder;
        self.files.retain(|old| !is_same(old));
        row.id = self.next_id;
        self.next_id += 1;
        self.files.push_back(File {
            row,
            after: queue.last().map(|row| row.id),
        });
        if self.files.len() > MOST_FILES {
            self.files.pop_front();
        }
    }

    /// Both together, the oldest first.
    fn merge(&self, queue: &[Row]) -> Vec<Row> {
        let place_of = |file: &File| {
            let place = queue.iter().position(|row| Some(row.id) == file.after);
            place.map_or(0, |place| place + 1)
        };
        let mut rows = Vec::with_capacity(queue.len() + self.files.len());
        for place in 0..=queue.len() {
            if place > 0 {
                rows.push(queue[place - 1].clone());
            }
            let files = self.files.iter().filter(|file| place_of(file) == place);
            rows.extend(files.map(|file| file.row.clone()));
        }
        rows
    }
}

pub(super) fn add(row: Row) {
    files().add(row, &super::direct::rows());
}

pub(super) fn merge(queue: &[Row]) -> Vec<Row> {
    files().merge(queue)
}

#[cfg(test)]
mod tests {
    use super::*;
    use oriel_downloader::Phase;

    fn file(name: &str) -> Row {
        Row {
            name: name.into(),
            ..Row::sample(0, Phase::Complete)
        }
    }

    fn download(id: u64) -> Row {
        Row::sample(id, Phase::Downloading)
    }

    fn ids(rows: &[Row]) -> Vec<u64> {
        rows.iter().map(|row| row.id).collect()
    }

    #[test]
    fn each_file_has_one_row_with_a_number_of_its_own() {
        let mut files = Files::new();
        for name in ["one.pdf", "two.pdf", "one.pdf"] {
            files.add(file(name), &[]);
        }
        let rows = files.merge(&[]);
        let rows: Vec<_> = rows.iter().map(|row| (&*row.name, row.id)).collect();
        assert_eq!(rows, [("two.pdf", FIRST_ID + 1), ("one.pdf", FIRST_ID + 2)]);
    }

    #[test]
    fn the_oldest_files_are_forgotten() {
        let mut files = Files::new();
        for number in 0..=MOST_FILES {
            files.add(file(&number.to_string()), &[]);
        }
        let rows = files.merge(&[]);
        assert_eq!(rows.len(), MOST_FILES);
        assert_eq!(rows[0].name, "1");
    }

    #[test]
    fn files_stand_between_the_downloads_that_came_before_and_after() {
        let mut files = Files::new();
        files.add(file("first.pdf"), &[]);
        files.add(file("second.pdf"), &[download(1)]);
        files.add(file("third.pdf"), &[download(1), download(2)]);
        let queue = [download(1), download(2), download(3)];
        let (first, second, third) = (FIRST_ID, FIRST_ID + 1, FIRST_ID + 2);
        assert_eq!(ids(&files.merge(&queue)), [first, 1, second, 2, third, 3]);
        // The download that a file came after may have left the list.
        assert_eq!(ids(&files.merge(&queue[1..])), [first, second, 2, third, 3]);
    }
}
