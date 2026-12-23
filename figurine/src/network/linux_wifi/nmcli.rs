//! NetworkManager command execution and exit status translation.
use super::{super::pairing::SECRET_PREFIX, config::NMCLI_WAIT_SECS};
use std::{
    io::{Error, ErrorKind, Result, Write},
    process::{Command, Stdio},
};

pub(super) type Nmcli = Box<dyn Fn(&[&str], Option<&str>) -> Result<String> + Send + Sync>;

pub(super) fn nmcli(args: &[&str], password: Option<&str>) -> Result<String> {
    run(
        Command::new("nmcli")
            .env("LC_ALL", "C")
            .args(["--wait", NMCLI_WAIT_SECS])
            .args(args),
        password,
    )
}

fn run(command: &mut Command, password: Option<&str>) -> Result<String> {
    let mut child = command
        .stdin(if password.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| Error::new(error.kind(), format!("Could not run nmcli: {error}")))?;
    // Always reap the child, including when nmcli exits before reading the pipe.
    let written = if let Some(password) = password {
        let mut input = child.stdin.take().expect("piped nmcli stdin");
        writeln!(input, "{SECRET_PREFIX}{password}")
    } else {
        Ok(())
    };
    let output = child.wait_with_output()?;
    if output.status.success() {
        written?;
        return Ok(String::from_utf8_lossy(&output.stdout)
            .trim_end_matches('\n')
            .to_owned());
    }
    let message = String::from_utf8_lossy(&output.stderr);
    Err(failure(output.status.code(), message.trim()))
}

fn failure(code: Option<i32>, message: &str) -> Error {
    // Exit 4 covers both bad secrets and temporary activation failures.
    // LC_ALL=C above makes explicit authentication diagnostics recognizable.
    let lower = message.to_ascii_lowercase();
    if [
        "secrets were required",
        "no secrets",
        "invalid password",
        "wrong password",
        "authentication failed",
        "invalid psk",
        "incorrect password",
    ]
    .iter()
    .any(|reason| lower.contains(reason))
    {
        return Error::new(
            ErrorKind::PermissionDenied,
            "Wi-Fi authentication failed. Check the band passphrase and password file.",
        );
    }
    let kind = match code {
        Some(3) => ErrorKind::TimedOut,
        Some(4) => ErrorKind::NotConnected,
        _ => ErrorKind::Other,
    };
    Error::new(kind, format!("nmcli failed: {message}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn password_pipe_contains_one_network_manager_entry() {
        let entry = run(Command::new("cat").arg("/dev/stdin"), Some("test secret")).unwrap();
        assert_eq!(entry, "802-11-wireless-security.psk:test secret");
    }

    #[test]
    fn activation_errors_distinguish_credentials_from_temporary_failures() {
        let auth = failure(Some(4), "Secrets were required, but not provided");
        assert_eq!(auth.kind(), ErrorKind::PermissionDenied);
        assert_eq!(
            failure(Some(4), "AP disappeared").kind(),
            ErrorKind::NotConnected
        );
        assert_eq!(failure(Some(3), "timeout").kind(), ErrorKind::TimedOut);
        assert_eq!(failure(Some(2), "bad argument").kind(), ErrorKind::Other);
    }
}
