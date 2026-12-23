use std::process::{Command, Output, Stdio};

fn run(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_snakewhile")).args(args).stdin(Stdio::null()).output().unwrap()
}

#[test]
fn help_and_version_work_without_a_terminal() {
    assert!(String::from_utf8(run(&["--help"]).stdout).unwrap().contains("Usage: snakewhile"));
    let version = String::from_utf8(run(&["--version"]).stdout).unwrap();
    assert_eq!(version.trim(), concat!("snakewhile ", env!("CARGO_PKG_VERSION")));
}

#[test]
fn mistakes_are_explained() {
    let bad = run(&["--nope"]);
    assert_eq!(bad.status.code(), Some(2));
    assert!(String::from_utf8(bad.stderr).unwrap().contains("--nope"));
    let no_terminal = run(&[]);
    assert_eq!(no_terminal.status.code(), Some(1));
    assert!(String::from_utf8(no_terminal.stderr).unwrap().contains("needs a terminal"));
}
