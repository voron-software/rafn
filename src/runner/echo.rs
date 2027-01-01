//! Which lines of a benchmark's output are shown.
//!
//! A benchmarked program that logs every request can print hundreds of
//! thousands of lines that differ only in their numbers. Shown in full they
//! bury the results and slow the run down, so a run of similar lines is cut
//! short and counted.

/// How many similar lines in a row are shown before the rest are hidden.
const SHOWN_IN_A_ROW: usize = 20;

/// Decides line by line, for one output stream.
#[derive(Debug, Default)]
pub struct RepeatFilter {
    shape: String,
    in_a_row: usize,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Verdict {
    /// Similar lines hidden just before this one, if it ends their run.
    pub hidden_before: usize,
    pub show: bool,
}

impl RepeatFilter {
    pub fn next(&mut self, line: &str) -> Verdict {
        let shape = shape(line);
        let hidden_before = if shape == self.shape {
            0
        } else {
            let hidden = self.hidden();
            self.shape = shape;
            self.in_a_row = 0;
            hidden
        };
        self.in_a_row += 1;
        Verdict {
            hidden_before,
            show: self.in_a_row <= SHOWN_IN_A_ROW,
        }
    }

    /// How many lines of the current run are hidden so far.
    pub fn hidden(&self) -> usize {
        self.in_a_row.saturating_sub(SHOWN_IN_A_ROW)
    }
}

/// The line with every number replaced by one `0`, so that lines that differ
/// only in a timestamp, counter or duration have the same shape.
fn shape(line: &str) -> String {
    let mut shape = String::with_capacity(line.len());
    let mut in_number = false;
    for c in line.chars() {
        let digit = c.is_ascii_digit();
        if !digit {
            shape.push(c);
        } else if !in_number {
            shape.push('0');
        }
        in_number = digit;
    }
    shape
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_flood_of_lines_differing_in_numbers_is_cut_short_and_counted() {
        let mut filter = RepeatFilter::default();
        let shown = (0..1000)
            .filter(|i| {
                let line = format!("12:00:{i} INFO request finished latency={i} ms");
                filter.next(&line).show
            })
            .count();
        assert_eq!(shown, SHOWN_IN_A_ROW);
        assert_eq!(filter.hidden(), 1000 - SHOWN_IN_A_ROW);

        let next = filter.next("parse/10  time: [1.0 ns 1.1 ns 1.2 ns]");
        assert_eq!(
            next,
            Verdict {
                hidden_before: 1000 - SHOWN_IN_A_ROW,
                show: true
            }
        );
        assert_eq!(filter.hidden(), 0);
    }

    #[test]
    fn different_lines_are_all_shown() {
        let mut filter = RepeatFilter::default();
        for i in 0..1000 {
            let line = if i % 2 == 0 {
                "Compiling a"
            } else {
                "Compiling b"
            };
            assert_eq!(
                filter.next(line),
                Verdict {
                    hidden_before: 0,
                    show: true
                }
            );
        }
    }
}
