use std::io::{self, Read};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const MAX_OUTPUT: u64 = 256 * 1024;
const POLL: Duration = Duration::from_millis(20);

/// Java prints properties to stderr on most runtimes, stdout on some wrappers.
/// A shared pipe avoids deadlock and bounds the total amount retained.
pub(super) fn run(
    mut command: Command,
    timeout: Duration,
    cancelled: &impl Fn() -> bool,
) -> io::Result<Vec<u8>> {
    if cancelled() {
        return Err(io::ErrorKind::Interrupted.into());
    }
    let (reader, writer) = io::pipe()?;
    command
        .stdin(Stdio::null())
        .stdout(writer.try_clone()?)
        .stderr(writer);
    let drain = std::thread::Builder::new()
        .name("java-properties".into())
        .spawn(move || {
            let mut bytes = Vec::new();
            reader.take(MAX_OUTPUT + 1).read_to_end(&mut bytes)?;
            if bytes.len() as u64 > MAX_OUTPUT {
                return Err(io::ErrorKind::InvalidData.into());
            }
            Ok::<_, io::Error>(bytes)
        })?;
    let mut child = command.spawn()?;
    drop(command);
    let start = Instant::now();
    let result = (|| {
        let mut output = None;
        let mut drain = Some(drain);
        loop {
            if cancelled() {
                return Err(io::ErrorKind::Interrupted.into());
            }
            if start.elapsed() >= timeout {
                return Err(io::ErrorKind::TimedOut.into());
            }
            if drain.as_ref().is_some_and(|thread| thread.is_finished()) {
                let thread = drain.take().unwrap();
                output = Some(
                    thread
                        .join()
                        .map_err(|_| io::Error::other("Java output reader failed"))??,
                );
            }
            if let Some(status) = child.try_wait()? {
                if !status.success() {
                    return Err(io::Error::other(format!("Java exited with {status}")));
                }
                if let Some(bytes) = output {
                    return Ok(bytes);
                }
            }
            std::thread::sleep(POLL);
        }
    })();
    if result.is_err() {
        let _ = child.kill();
        let _ = child.wait();
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(mode: &str) -> Command {
        let mut cmd = Command::new(std::env::current_exe().unwrap());
        cmd.args(["--exact", "java::probe::tests::probe_child", "--nocapture"])
            .env("NACL_TEST_JAVA_PROBE", mode);
        cmd
    }

    #[test]
    fn probe_child() {
        match std::env::var("NACL_TEST_JAVA_PROBE").as_deref() {
            Ok("sleep") => std::thread::sleep(Duration::from_secs(10)),
            Ok("large") => eprint!("{}", "x".repeat(MAX_OUTPUT as usize + 1)),
            Ok("both") => {
                println!("java.vendor = fixture");
                eprintln!("java.version = 21");
            }
            _ => {}
        }
    }

    #[test]
    fn reads_both_streams_and_rejects_excess_output() {
        let limit = Duration::from_secs(5);
        let output = run(fixture("both"), limit, &|| false).unwrap();
        let text = String::from_utf8(output).unwrap();
        assert!(text.contains("java.vendor = fixture"));
        assert!(text.contains("java.version = 21"));
        assert_eq!(
            run(fixture("large"), limit, &|| false).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
    }

    #[test]
    fn stops_a_stalled_process_on_timeout_or_cancellation() {
        let start = Instant::now();
        let timeout = run(fixture("sleep"), Duration::from_millis(200), &|| false);
        assert_eq!(timeout.unwrap_err().kind(), io::ErrorKind::TimedOut);
        let cancel_at = Instant::now() + Duration::from_millis(150);
        let cancelled = run(fixture("sleep"), Duration::from_secs(5), &|| {
            Instant::now() >= cancel_at
        });
        assert_eq!(cancelled.unwrap_err().kind(), io::ErrorKind::Interrupted);
        assert!(start.elapsed() < Duration::from_secs(4));
    }
}
