use std::os::fd::AsFd;
use std::os::unix::process::CommandExt;
use std::time::Instant;

use rustix::fs::{OFlags, fcntl_getfl, fcntl_setfl};
use rustix::process::{Pid, Signal, kill_process_group};

use super::*;

pub(super) fn run(
    program: &Path,
    args: &[OsString],
    input: &[u8],
    limit: usize,
    timeout: Duration,
) -> Result<PipedOutput, ProcessError> {
    if timeout.is_zero() {
        return Err(ProcessError::DeadlineExceeded(timeout));
    }
    let started = Instant::now();
    let mut child = Command::new(program)
        .args(args)
        .process_group(0)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(ProcessError::Spawn)?;
    let result = transfer(&mut child, input, limit, started, timeout);
    if result.is_err() {
        // Before success the direct child has not been reaped. Its PID names the owned group
        // even if it exited and another process in the group still holds a pipe.
        if let Some(group) = i32::try_from(child.id()).ok().and_then(Pid::from_raw) {
            let _ = kill_process_group(group, Signal::KILL);
        }
        stop(&mut child);
    }
    result
}

fn nonblocking(fd: impl AsFd) -> Result<(), ProcessError> {
    fcntl_getfl(&fd)
        .and_then(|flags| fcntl_setfl(&fd, flags | OFlags::NONBLOCK))
        .map_err(|e| ProcessError::PipeMode(e.into()))
}

fn read_pipe(
    pipe: &mut Option<impl Read>,
    output: &mut Vec<u8>,
    limit: usize,
    stream: &'static str,
) -> Result<bool, ProcessError> {
    let Some(reader) = pipe.as_mut() else {
        return Ok(false);
    };
    let mut buffer = [0; 8192];
    let remaining = limit - output.len();
    let capacity = remaining.saturating_add(1).min(buffer.len());
    match reader.read(&mut buffer[..capacity]) {
        Ok(0) => *pipe = None,
        Ok(n) if n > remaining => return Err(ProcessError::OutputLimit { stream, limit }),
        Ok(n) => output.extend_from_slice(&buffer[..n]),
        Err(e) if e.kind() == io::ErrorKind::Interrupted => return Ok(true),
        Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Ok(false),
        Err(source) => return Err(ProcessError::Read { stream, source }),
    }
    Ok(true)
}

fn write_pipe(
    pipe: &mut Option<impl Write>,
    input: &mut &[u8],
    error: &mut Option<io::Error>,
) -> bool {
    let Some(writer) = pipe.as_mut() else {
        return false;
    };
    match writer.write(input) {
        Ok(0) => *error = Some(io::ErrorKind::WriteZero.into()),
        Ok(n) => *input = &input[n..],
        Err(e) if e.kind() == io::ErrorKind::Interrupted => return true,
        Err(e) if e.kind() == io::ErrorKind::WouldBlock => return false,
        Err(e) => *error = Some(e),
    }
    if input.is_empty() || error.is_some() {
        *pipe = None;
    }
    true
}

fn transfer(
    child: &mut Child,
    mut input: &[u8],
    limit: usize,
    started: Instant,
    timeout: Duration,
) -> Result<PipedOutput, ProcessError> {
    let (Some(stdin), Some(stdout), Some(stderr)) =
        (child.stdin.take(), child.stdout.take(), child.stderr.take())
    else {
        return Err(ProcessError::MissingPipe);
    };
    nonblocking(&stdin)?;
    nonblocking(&stdout)?;
    nonblocking(&stderr)?;
    let (mut stdin, mut stdout, mut stderr) = (
        (!input.is_empty()).then_some(stdin),
        Some(stdout),
        Some(stderr),
    );
    let (mut output, mut diagnostics, mut input_error) = (Vec::new(), Vec::new(), None);
    loop {
        if started.elapsed() >= timeout {
            return Err(ProcessError::DeadlineExceeded(timeout));
        }
        let written = write_pipe(&mut stdin, &mut input, &mut input_error);
        let captured = read_pipe(&mut stdout, &mut output, limit, "stdout")?;
        let diagnosed = read_pipe(&mut stderr, &mut diagnostics, limit, "stderr")?;
        if stdin.is_none()
            && stdout.is_none()
            && stderr.is_none()
            && let Some(status) = child.try_wait().map_err(ProcessError::Wait)?
        {
            return Ok(PipedOutput {
                output: Output {
                    status,
                    stdout: output,
                    stderr: diagnostics,
                },
                input_error,
            });
        }
        if !(written || captured || diagnosed) {
            thread::sleep(
                timeout
                    .saturating_sub(started.elapsed())
                    .min(Duration::from_millis(5)),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shell(
        script: &str,
        input: &[u8],
        limit: usize,
        timeout: Duration,
    ) -> Result<PipedOutput, ProcessError> {
        run(
            Path::new("/bin/sh"),
            &["-c".into(), script.into()],
            input,
            limit,
            timeout,
        )
    }

    #[test]
    fn deadline_bounds_running_children_and_inherited_or_closed_pipes() {
        for script in [
            "exec /bin/sleep 30",
            "/bin/sleep 30 & exit 0",
            "exec 0<&- 1>&- 2>&-; exec /bin/sleep 30",
        ] {
            let timeout = Duration::from_millis(100);
            let started = Instant::now();
            let result = shell(script, b"", 64, timeout);
            assert!(
                matches!(result, Err(ProcessError::DeadlineExceeded(bound)) if bound == timeout)
            );
            assert!(started.elapsed() < Duration::from_secs(5), "{script}");
        }
    }

    #[test]
    fn timed_pipes_preserve_input_outputs_and_early_stdin_error() {
        let timeout = Duration::from_secs(5);
        let input = vec![7; 262_144];
        let echoed = shell(
            "printf diagnostic >&2; exec cat",
            &input,
            input.len(),
            timeout,
        )
        .unwrap();
        assert!(echoed.output.status.success());
        assert_eq!(echoed.output.stdout, input);
        assert_eq!(echoed.output.stderr, b"diagnostic");
        assert!(echoed.input_error.is_none());
        let rejected = shell("exec 0<&-; printf refused >&2; exit 3", &input, 64, timeout).unwrap();
        assert_eq!(rejected.output.status.code(), Some(3));
        assert_eq!(rejected.output.stderr, b"refused");
        assert_eq!(
            rejected.input_error.map(|error| error.kind()),
            Some(io::ErrorKind::BrokenPipe)
        );
        assert!(matches!(
            shell("printf 12", b"", 1, timeout),
            Err(ProcessError::OutputLimit {
                stream: "stdout",
                limit: 1
            })
        ));
    }
}
