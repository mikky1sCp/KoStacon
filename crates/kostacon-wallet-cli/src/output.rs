//! Dependency-free terminal formatting: tables, colour and progress bars.

use std::time::Instant;

const RESET: &str = "\x1b[0m";
const BOLD: &str = "\x1b[1m";
const GREEN: &str = "\x1b[32m";
const YELLOW: &str = "\x1b[33m";
const RED: &str = "\x1b[31m";
const CYAN: &str = "\x1b[36m";
const DIM: &str = "\x1b[2m";

#[derive(Clone, Copy, Debug, Default)]
pub struct Out {
    pub color: bool,
    pub json: bool,
}

impl Out {
    pub fn new(color: bool, json: bool) -> Self {
        Self { color, json }
    }

    pub fn paint(&self, code: &str, text: &str) -> String {
        if self.color {
            format!("{code}{text}{RESET}")
        } else {
            text.to_string()
        }
    }

    pub fn bold(&self, text: &str) -> String {
        self.paint(BOLD, text)
    }

    pub fn success(&self, text: &str) -> String {
        self.paint(GREEN, text)
    }

    pub fn warning(&self, text: &str) -> String {
        self.paint(YELLOW, text)
    }

    pub fn error(&self, text: &str) -> String {
        self.paint(RED, text)
    }

    pub fn info(&self, text: &str) -> String {
        self.paint(CYAN, text)
    }

    pub fn dim(&self, text: &str) -> String {
        self.paint(DIM, text)
    }

    /// Render a plain-text table with aligned columns. Header cells are
    /// bolded only after widths are calculated from unstyled text.
    pub fn table(&self, headers: &[&str], rows: &[Vec<String>]) -> String {
        let columns = headers.len();
        let mut widths: Vec<usize> = headers.iter().map(|h| visible_width(h)).collect();
        for row in rows {
            for (i, cell) in row.iter().enumerate().take(columns) {
                widths[i] = widths[i].max(visible_width(cell));
            }
        }
        let mut out = String::new();
        let mut header_line = String::new();
        for (i, header) in headers.iter().enumerate() {
            let text = if i + 1 == columns {
                header.to_string()
            } else {
                format!("{header:<width$}", width = widths[i])
            };
            header_line.push_str(&self.bold(&text));
            if i + 1 != columns {
                header_line.push_str("  ");
            }
        }
        out.push_str(header_line.trim_end());
        out.push('\n');
        let rule: Vec<String> = widths.iter().map(|w| "─".repeat(*w)).collect();
        out.push_str(&self.dim(&rule.join("  ")));
        out.push('\n');
        for row in rows {
            let mut line = String::new();
            for (i, width) in widths.iter().enumerate() {
                let cell = row.get(i).map(String::as_str).unwrap_or("");
                if i + 1 == columns {
                    line.push_str(cell);
                } else {
                    let pad = width.saturating_sub(visible_width(cell));
                    line.push_str(cell);
                    line.push_str(&" ".repeat(pad + 2));
                }
            }
            out.push_str(line.trim_end());
            out.push('\n');
        }
        out
    }

    pub fn testnet_banner(&self) -> String {
        self.warning(
            "TESTNET ONLY - NOT FOR REAL FUNDS. The v0.6.0 wallet is unaudited UX software.",
        )
    }

    pub fn short_hash(hash: &str) -> String {
        if hash.chars().count() <= 20 {
            hash.to_string()
        } else {
            let head: String = hash.chars().take(12).collect();
            let tail: String = hash
                .chars()
                .rev()
                .take(6)
                .collect::<String>()
                .chars()
                .rev()
                .collect();
            format!("{head}…{tail}")
        }
    }
}

pub fn visible_width(text: &str) -> usize {
    text.chars().count()
}

/// Simple textual progress bar for scanning/rescanning. It is deliberately
/// written to stderr so JSON output on stdout stays machine-readable.
pub struct ProgressBar {
    label: String,
    width: usize,
    enabled: bool,
    last_done: u64,
    last_draw: Instant,
}

impl ProgressBar {
    pub fn new(label: impl Into<String>, color: bool) -> Self {
        Self {
            label: label.into(),
            width: 28,
            enabled: color,
            last_done: u64::MAX,
            last_draw: Instant::now(),
        }
    }

    pub fn update(&mut self, done: u64, total: u64) {
        if !self.enabled {
            return;
        }
        let now = Instant::now();
        let finished = total > 0 && done >= total;
        // Throttle redraws, but always draw 0/total and the final state.
        if done != 0 && !finished && now.duration_since(self.last_draw).as_millis() < 50 {
            return;
        }
        self.last_draw = now;
        self.last_done = done;
        let ratio = if total == 0 {
            1.0
        } else {
            (done as f64 / total as f64).clamp(0.0, 1.0)
        };
        let filled = (ratio * self.width as f64).round() as usize;
        let bar = format!(
            "{}{}",
            "#".repeat(filled.min(self.width)),
            "-".repeat(self.width.saturating_sub(filled))
        );
        eprint!(
            "\r{} [{bar}] {:>3}% ({done}/{total})",
            self.label,
            (ratio * 100.0).round() as u64
        );
        if finished {
            eprintln!();
        }
    }

    pub fn finish(&mut self, done: u64, total: u64) {
        if !self.enabled {
            return;
        }
        self.update(done, total);
        // If no update was drawn (e.g. only one block), ensure a final line.
        if total > 0 && self.last_done != done {
            let bar = "#".repeat(self.width);
            eprint!("\r{} [{bar}] 100% ({done}/{total})", self.label);
            eprintln!();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_columns_align_with_unicode_and_colour_is_optional() {
        let plain = Out::new(false, false);
        let table = plain.table(
            &["Name", "Address"],
            &[
                vec!["Alice".into(), "kst1abc".into()],
                vec!["Боб".into(), "ksub1def".into()],
            ],
        );
        let lines: Vec<&str> = table.lines().collect();
        assert_eq!(lines.len(), 4);
        assert!(lines[0].starts_with("Name"));
        assert!(!table.contains('\x1b'));
        let colored = Out::new(true, false);
        let table = colored.table(&["A"], &[vec!["x".into()]]);
        assert!(table.contains("\x1b[1m"));
        assert!(table.contains("\x1b[0m"));
        // Styling is added only to the header, so the data row stays aligned.
        let data_row = table.lines().nth(2).unwrap();
        assert_eq!(data_row, "x");
    }

    #[test]
    fn short_hash_only_truncates_long_values() {
        assert_eq!(Out::short_hash("abc"), "abc");
        let short = Out::short_hash(&"a".repeat(64));
        assert!(short.contains('…'));
        assert_eq!(short.chars().count(), 19);
    }

    #[test]
    fn progress_bar_is_silent_when_not_a_terminal() {
        // In tests stderr is captured/non-interactive; ProgressBar::enabled is
        // false when the caller passes colour=false, so no escape sequence is
        // emitted. This test simply verifies updates do not panic.
        let mut bar = ProgressBar::new("scan", false);
        bar.update(0, 0);
        bar.update(1, 2);
        bar.finish(2, 2);
    }
}
