//! `voidterm sessions|run|last|note`: drive the running app over its control socket.

use std::process::ExitCode;

use serde_json::{Value, json};

fn call(method: &str, params: Value) -> Result<Value, String> {
    ui::control_call(method, params)
}

fn print_json(value: &Value) {
    match serde_json::to_string_pretty(value) {
        Ok(text) => println!("{text}"),
        Err(error) => eprintln!("voidterm: {error}"),
    }
}

fn fail(error: String) -> ExitCode {
    eprintln!("voidterm: {error}");
    ExitCode::FAILURE
}

pub fn sessions(json: bool) -> ExitCode {
    let result = match call("session.list", Value::Null) {
        Ok(result) => result,
        Err(error) => return fail(error),
    };
    if json {
        print_json(&result);
        return ExitCode::SUCCESS;
    }
    let Some(rows) = result.get("sessions").and_then(Value::as_array) else {
        return fail("the app returned no sessions".to_owned());
    };
    for row in rows {
        let session = row.get("session").and_then(Value::as_str).unwrap_or("");
        let space = row.get("space").and_then(Value::as_str).unwrap_or("");
        let title = row.get("title").and_then(Value::as_str).unwrap_or("");
        let cwd = row.get("cwd").and_then(Value::as_str).unwrap_or("");
        let active = row.get("active").and_then(Value::as_bool).unwrap_or(false);
        let mark = if active { "*" } else { " " };
        println!("{mark} {session}\t{space}\t{title}\t{cwd}");
    }
    ExitCode::SUCCESS
}

/// Quote one argument for a POSIX shell so argv boundaries survive the line the window
/// types into the terminal.
///
/// Terminal control characters are rejected: the interactive shell's line editor consumes
/// them (Ctrl-U, ESC sequences, CR/LF) before shell parsing, which would let an argument
/// escape its quoting and execute as a separate command.
fn shell_quote(argument: &str) -> Result<String, String> {
    if argument.chars().any(char::is_control) {
        return Err("argument contains a terminal control character".to_owned());
    }
    if !argument.is_empty()
        && argument
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || "_-./:@%+,=".contains(ch))
    {
        return Ok(argument.to_owned());
    }
    Ok(format!("'{}'", argument.replace('\'', "'\\''")))
}

pub fn run(session: Option<&str>, command: &[String]) -> ExitCode {
    let mut quoted = Vec::with_capacity(command.len());
    for argument in command {
        match shell_quote(argument) {
            Ok(argument) => quoted.push(argument),
            Err(error) => return fail(error),
        }
    }
    let line = quoted.join(" ");
    let mut params = json!({ "command": line });
    if let Some(session) = session
        && let Some(object) = params.as_object_mut()
    {
        object.insert("session".to_owned(), json!(session));
    }
    match call("session.run", params) {
        Ok(_) => ExitCode::SUCCESS,
        Err(error) => fail(error),
    }
}

pub fn last(session: Option<&str>, json_output: bool) -> ExitCode {
    let mut params = Value::Object(Default::default());
    if let Some(session) = session
        && let Some(object) = params.as_object_mut()
    {
        object.insert("session".to_owned(), json!(session));
    }
    let result = match call("session.last", params) {
        Ok(result) => result,
        Err(error) => return fail(error),
    };
    if json_output {
        print_json(&result);
        return ExitCode::SUCCESS;
    }
    if let Some(plain) = result.get("plain").and_then(Value::as_str) {
        print!("{plain}");
        if !plain.ends_with('\n') {
            println!();
        }
    }
    ExitCode::SUCCESS
}

pub fn note(space: Option<&str>, text: &[String], json_output: bool) -> ExitCode {
    // The note's text is a message, not a command line: arguments are joined with one
    // space so both `voidterm note hello world` and a trailing_var_arg quote read naturally.
    let mut params = json!({ "text": text.join(" ") });
    if let Some(space) = space
        && let Some(object) = params.as_object_mut()
    {
        object.insert("space".to_owned(), json!(space));
    }
    let result = match call("note.append", params) {
        Ok(result) => result,
        Err(error) => return fail(error),
    };
    if json_output {
        print_json(&result);
    } else if let Some(space) = result.get("space").and_then(Value::as_str) {
        println!("{space}");
    }
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::shell_quote;

    #[test]
    fn shell_quote_preserves_argument_boundaries() {
        assert_eq!(shell_quote("ls").as_deref(), Ok("ls"));
        assert_eq!(shell_quote("a b").as_deref(), Ok("'a b'"));
        assert_eq!(shell_quote("").as_deref(), Ok("''"));
        assert_eq!(shell_quote("it's").as_deref(), Ok("'it'\\''s'"));
        assert_eq!(shell_quote("$HOME").as_deref(), Ok("'$HOME'"));
    }

    #[test]
    fn shell_quote_rejects_terminal_control_characters() {
        for argument in [
            "x\u{15}touch /tmp/pwned #",
            "a\nb",
            "a\rb",
            "a\u{1b}[31m",
            "\u{7f}",
        ] {
            assert!(
                shell_quote(argument).is_err(),
                "control character accepted in {argument:?}"
            );
        }
    }
}
