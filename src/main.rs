mod capture;
mod copy;
mod manifest;
mod metadata;
mod plan;
mod verify;

use std::{env, io, path::PathBuf, process::ExitCode};

const USAGE: &str = "Usage:\n  takeout-helper plan --input <Takeout> --output <Fotos>\n  takeout-helper run --copy --input <Takeout> --output <Fotos> [--layout chronological|albums|both] [--write-capture-date]\n  takeout-helper verify --output <Fotos>\n\nSafety:\n  plan writes its JSON report to stdout and never changes files.\n  run requires --copy and will never move or overwrite source files.";

#[derive(Debug, PartialEq, Eq)]
enum Command { Plan { input: PathBuf, output: PathBuf }, Run { input: PathBuf, output: PathBuf, layout: copy::Layout, write_date: bool }, Verify { output: PathBuf }, Help }

fn required_path(value: Option<String>, flag: &str) -> Result<PathBuf, String> { value.map(PathBuf::from).ok_or_else(|| format!("Missing required {flag}.\n\n{USAGE}")) }
fn parse_args<I: IntoIterator<Item = String>>(args: I) -> Result<Command, String> {
    let mut args = args.into_iter(); let Some(command) = args.next() else { return Ok(Command::Help) };
    if matches!(command.as_str(), "help" | "--help" | "-h") { return Ok(Command::Help) }
    let (mut input, mut output, mut copy) = (None, None, false);
    let mut layout = copy::Layout::Chronological;
    let mut write_date = false;
    while let Some(flag) = args.next() { match flag.as_str() { "--input" => input = args.next(), "--output" => output = args.next(), "--copy" => copy = true,
        "--write-capture-date" if command == "run" => write_date = true,
        "--layout" if command == "run" => {
            layout = match args.next().as_deref() {
                Some("chronological") => copy::Layout::Chronological,
                Some("albums") => copy::Layout::Albums,
                Some("both") => copy::Layout::Both,
                _ => return Err(format!("Expected chronological, albums or both after --layout.\n\n{USAGE}")),
            };
        }
        _ => return Err(format!("Unknown option: {flag}\n\n{USAGE}")) } }
    match command.as_str() {
        "plan" => Ok(Command::Plan { input: required_path(input, "--input")?, output: required_path(output, "--output")? }),
        "run" if copy => Ok(Command::Run { input: required_path(input, "--input")?, output: required_path(output, "--output")?, layout, write_date }),
        "run" => Err(format!("Refusing to run without --copy. No files were changed.\n\n{USAGE}")),
        "verify" => Ok(Command::Verify { output: required_path(output, "--output")? }),
        _ => Err(format!("Unknown command: {command}\n\n{USAGE}")),
    }
}
fn main() -> ExitCode {
    match parse_args(env::args().skip(1)) {
        Ok(Command::Plan { input, output }) => {
            match plan::scan(&input, &output)
                .and_then(|report| plan::write_report(io::stdout().lock(), &report))
            {
                Ok(()) => ExitCode::SUCCESS,
                Err(error) => {
                    eprintln!("Cannot produce plan for {}: {error}", input.display());
                    ExitCode::from(2)
                }
            }
        }
        Ok(Command::Run { input, output, layout, write_date }) => {
            match copy::run(&input, &output, layout, write_date)
                .and_then(|report| plan::write_report(io::stdout().lock(), &report))
            {
                Ok(()) => ExitCode::SUCCESS,
                Err(error) => {
                    eprintln!("Cannot complete copy: {error}");
                    ExitCode::from(2)
                }
            }
        }
        Ok(Command::Verify { output }) => {
            match verify::run(&output).and_then(|(report, clean)| {
                plan::write_report(io::stdout().lock(), &report)?;
                Ok(clean)
            }) {
                Ok(true) => ExitCode::SUCCESS,
                Ok(false) => ExitCode::from(1),
                Err(error) => {
                    eprintln!("Cannot verify library: {error}");
                    ExitCode::from(2)
                }
            }
        }
        Ok(Command::Help) => {
            println!("{USAGE}");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("{error}");
            ExitCode::from(2)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plan_requires_input_and_output() {
        assert!(parse_args(["plan", "--input", "Takeout"].map(String::from)).is_err());
    }

    #[test]
    fn run_refuses_without_explicit_copy() {
        let error = parse_args(["run", "--input", "Takeout", "--output", "Fotos"].map(String::from))
            .unwrap_err();
        assert!(error.contains("Refusing to run without --copy"));
    }

    #[test]
    fn run_accepts_explicit_copy() {
        assert_eq!(
            parse_args(["run", "--copy", "--input", "Takeout", "--output", "Fotos"].map(String::from)),
            Ok(Command::Run { input: "Takeout".into(), output: "Fotos".into(), layout: copy::Layout::Chronological, write_date: false })
        );
    }
}
