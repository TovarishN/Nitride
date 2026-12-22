use serde_json::{Value, json};
use std::collections::HashSet;
use std::io::{self, BufRead, Write};
use std::ops::ControlFlow;
use std::path::Path;

pub fn run(
    manifest: &Path,
    sources: &[String],
    granted: &[String],
) -> Result<bool, Box<dyn std::error::Error>> {
    let mut input = io::stdin().lock();
    let mut output = io::stdout().lock();
    let mut debugger = Debugger {
        stepping: true,
        stopped: false,
        breakpoints: HashSet::new(),
    };
    let mut io_error = Ok(());
    let mut result = nitride_cli::run_project_files(
        manifest,
        sources,
        granted,
        Some(
            &mut |event| match debugger.event(event, &mut input, &mut output) {
                Ok(flow) => flow,
                Err(error) => {
                    io_error = Err(error);
                    ControlFlow::Break(())
                }
            },
        ),
    )?;
    io_error?;
    result["event"] = json!("exit");
    result["stopped"] = json!(debugger.stopped);
    write_event(&mut output, &result)?;
    Ok(result["ok"] == true)
}

struct Debugger {
    stepping: bool,
    stopped: bool,
    breakpoints: HashSet<(String, u64)>,
}

impl Debugger {
    fn event(
        &mut self,
        mut event: Value,
        input: &mut impl BufRead,
        output: &mut impl Write,
    ) -> io::Result<ControlFlow<()>> {
        if event["event"] == "value" {
            write_event(output, &event)?;
            return Ok(ControlFlow::Continue(()));
        }
        let path = event["path"].as_str().unwrap_or_default();
        let line = event["line"].as_u64().unwrap_or_default();
        if !self.stepping && !self.breakpoints.contains(&(path.to_owned(), line)) {
            return Ok(ControlFlow::Continue(()));
        }
        event["event"] = json!("paused");
        write_event(output, &event)?;
        let mut command = String::new();
        loop {
            command.clear();
            if input.read_line(&mut command)? == 0 || command.trim() == "quit" {
                self.stopped = true;
                return Ok(ControlFlow::Break(()));
            }
            match command.trim() {
                "step" => {
                    self.stepping = true;
                    return Ok(ControlFlow::Continue(()));
                }
                "continue" => {
                    self.stepping = false;
                    return Ok(ControlFlow::Continue(()));
                }
                command => {
                    if let Some((path, line)) = breakpoint(command) {
                        self.breakpoints.insert((path.to_owned(), line));
                    } else {
                        write_event(
                            output,
                            &json!({"event":"error","message":"expected step, continue, break <path>:<line>, or quit"}),
                        )?;
                    }
                }
            }
        }
    }
}

fn breakpoint(command: &str) -> Option<(&str, u64)> {
    let (path, line) = command.strip_prefix("break ")?.rsplit_once(':')?;
    let line = line.parse().ok()?;
    (!path.is_empty() && line > 0).then_some((path, line))
}

fn write_event(out: &mut impl Write, event: &Value) -> io::Result<()> {
    writeln!(out, "{event}")?;
    out.flush()
}
