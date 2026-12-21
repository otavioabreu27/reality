use std::io::{self, IsTerminal, Write};
use std::time::{Duration, Instant};

use indicatif::{ProgressBar, ProgressStyle};

/// Narrow user-feedback boundary for all `rlt` commands.
///
/// Interactive TTY invocations render animated spinners and step rails on stderr.
/// Non-TTY streams, `--quiet`, and `--json` suppress ANSI noise completely and
/// keep `stdout` pure for machine-readable output.
pub trait Ui {
    /// Returns true if stderr should show interactive terminal chrome (spinners, colors).
    fn is_interactive(&self) -> bool;

    /// Returns true if `--quiet` is active.
    fn is_quiet(&self) -> bool;

    /// Returns true if `--json` is active.
    fn is_json(&self) -> bool;

    /// Emit a step message (e.g. `• Resolving reality...`).
    fn step(&self, msg: &str);

    /// Run a potentially slow operation with an optional spinner on interactive stderr.
    fn with_spinner<T, F>(&self, msg: &str, f: F) -> T
    where
        F: FnOnce() -> T;

    /// Emit a completion message with elapsed duration.
    fn success(&self, msg: &str, elapsed: Option<Duration>);

    /// Emit a warning message on stderr.
    fn warn(&self, msg: &str);

    /// Emit an error message on stderr.
    fn error(&self, msg: &str);

    /// Emit a plain human-readable line to stdout (suppressed in `--quiet` / `--json`).
    fn println(&self, line: &str);

    /// Emit raw machine-readable JSON to stdout (never decorated).
    fn emit_json(&self, json: &str);
}

/// Narrow interactive prompt port for confirmation and multi-select flows.
///
/// Downstream slices (Git multi-skill selector, global adoption) build on this
/// trait so integration tests can inject deterministic answers without a real PTY.
pub trait Prompter {
    fn confirm(&self, message: &str, default: bool) -> io::Result<bool>;
    fn multi_select(&self, message: &str, items: &[String]) -> io::Result<Vec<usize>>;
}

/// Default `Ui` implementation writing chrome to stderr and payload to stdout.
pub struct TerminalUi {
    interactive: bool,
    quiet: bool,
    json: bool,
}

impl TerminalUi {
    pub fn new(quiet: bool, json: bool) -> Self {
        let stderr_is_tty = io::stderr().is_terminal();
        let no_color = std::env::var_os("NO_COLOR").is_some();
        let interactive = stderr_is_tty && !quiet && !json && !no_color;
        Self {
            interactive,
            quiet,
            json,
        }
    }
}

impl Ui for TerminalUi {
    fn is_interactive(&self) -> bool {
        self.interactive
    }

    fn is_quiet(&self) -> bool {
        self.quiet
    }

    fn is_json(&self) -> bool {
        self.json
    }

    fn step(&self, msg: &str) {
        if self.quiet || self.json {
            return;
        }
        if self.interactive {
            let _ = writeln!(io::stderr(), "│ ◇ {msg}");
        }
    }

    fn with_spinner<T, F>(&self, msg: &str, f: F) -> T
    where
        F: FnOnce() -> T,
    {
        if !self.interactive {
            return f();
        }
        let started = Instant::now();
        let pb = ProgressBar::new_spinner();
        pb.set_style(
            ProgressStyle::with_template("│ {spinner:.cyan} {msg}")
                .unwrap_or_else(|_| ProgressStyle::default_spinner()),
        );
        pb.set_message(msg.to_string());
        pb.enable_steady_tick(Duration::from_millis(80));
        let result = f();
        let ms = started.elapsed().as_millis();
        pb.finish_with_message(format!("{msg} ({ms}ms)"));
        result
    }

    fn success(&self, msg: &str, elapsed: Option<Duration>) {
        if self.quiet || self.json {
            return;
        }
        let suffix = elapsed
            .map(|d| format!(" ({}ms)", d.as_millis()))
            .unwrap_or_default();
        if self.interactive {
            let _ = writeln!(io::stderr(), "└ ✓ {msg}{suffix}");
        } else {
            let _ = writeln!(io::stdout(), "{msg}");
        }
    }

    fn warn(&self, msg: &str) {
        if self.json {
            return;
        }
        if self.interactive {
            let _ = writeln!(io::stderr(), "│ ▲ warning: {msg}");
        } else {
            let _ = writeln!(io::stderr(), "warning: {msg}");
        }
    }

    fn error(&self, msg: &str) {
        if self.interactive {
            let _ = writeln!(io::stderr(), "└ ✗ error: {msg}");
        } else {
            let _ = writeln!(io::stderr(), "error: {msg}");
        }
    }

    fn println(&self, line: &str) {
        if self.quiet || self.json {
            return;
        }
        let _ = writeln!(io::stdout(), "{line}");
    }

    fn emit_json(&self, json: &str) {
        let _ = writeln!(io::stdout(), "{json}");
    }
}

/// Default interactive `Prompter` using standard terminal I/O.
///
/// Supports filterable multi-select by letting users type a substring filter,
/// then choose comma-separated indices (e.g. `1,3`), ranges (`1-3`), or `all`.
#[derive(Debug, Default)]
pub struct TerminalPrompter;

impl Prompter for TerminalPrompter {
    fn confirm(&self, message: &str, default: bool) -> io::Result<bool> {
        let suffix = if default { "[Y/n]" } else { "[y/N]" };
        eprint!("{message} {suffix} ");
        io::stderr().flush()?;
        let mut input = String::new();
        io::stdin().read_line(&mut input)?;
        let trimmed = input.trim().to_ascii_lowercase();
        if trimmed.is_empty() {
            return Ok(default);
        }
        Ok(matches!(trimmed.as_str(), "y" | "yes"))
    }

    fn multi_select(&self, message: &str, items: &[String]) -> io::Result<Vec<usize>> {
        if items.is_empty() {
            return Ok(Vec::new());
        }

        let mut visible: Vec<usize> = (0..items.len()).collect();
        loop {
            eprintln!("{message}");
            for (pos, &idx) in visible.iter().enumerate() {
                eprintln!("  [{}] {}", pos + 1, items[idx]);
            }
            eprint!(
                "Select items (e.g. 1,3 or 1-3 or all), or /<filter> to narrow (empty cancels): "
            );
            io::stderr().flush()?;

            let mut line = String::new();
            let bytes = io::stdin().read_line(&mut line)?;
            if bytes == 0 {
                return Ok(Vec::new());
            }
            let input = line.trim();
            if input.is_empty() {
                return Ok(Vec::new());
            }
            if let Some(filter) = input.strip_prefix('/') {
                let needle = filter.trim().to_ascii_lowercase();
                if needle.is_empty() {
                    visible = (0..items.len()).collect();
                } else {
                    visible = (0..items.len())
                        .filter(|&i| items[i].to_ascii_lowercase().contains(&needle))
                        .collect();
                }
                if visible.is_empty() {
                    eprintln!("No items matched '{needle}'. Showing all items.");
                    visible = (0..items.len()).collect();
                }
                continue;
            }
            if input.eq_ignore_ascii_case("all") {
                return Ok(visible);
            }

            let mut selected = Vec::new();
            let mut valid = true;
            for part in input.split(',') {
                let token = part.trim();
                if token.is_empty() {
                    continue;
                }
                if let Some((start_s, end_s)) = token.split_once('-') {
                    match (
                        start_s.trim().parse::<usize>(),
                        end_s.trim().parse::<usize>(),
                    ) {
                        (Ok(s), Ok(e)) if s >= 1 && e >= s && e <= visible.len() => {
                            for p in s..=e {
                                let idx = visible[p - 1];
                                if !selected.contains(&idx) {
                                    selected.push(idx);
                                }
                            }
                        }
                        _ => {
                            valid = false;
                            break;
                        }
                    }
                } else if let Ok(num) = token.parse::<usize>() {
                    if num >= 1 && num <= visible.len() {
                        let idx = visible[num - 1];
                        if !selected.contains(&idx) {
                            selected.push(idx);
                        }
                    } else {
                        valid = false;
                        break;
                    }
                } else {
                    valid = false;
                    break;
                }
            }

            if valid && !selected.is_empty() {
                return Ok(selected);
            }
            eprintln!("Invalid selection '{input}'. Enter numbers, ranges, 'all', or '/<filter>'.");
        }
    }
}

/// Silent `Ui` implementation suitable for unit tests and background helpers.
#[derive(Debug, Default)]
pub struct SilentUi;

impl Ui for SilentUi {
    fn is_interactive(&self) -> bool {
        false
    }
    fn is_quiet(&self) -> bool {
        true
    }
    fn is_json(&self) -> bool {
        false
    }
    fn step(&self, _msg: &str) {}
    fn with_spinner<T, F>(&self, _msg: &str, f: F) -> T
    where
        F: FnOnce() -> T,
    {
        f()
    }
    fn success(&self, _msg: &str, _elapsed: Option<Duration>) {}
    fn warn(&self, _msg: &str) {}
    fn error(&self, _msg: &str) {}
    fn println(&self, _line: &str) {}
    fn emit_json(&self, _json: &str) {}
}
