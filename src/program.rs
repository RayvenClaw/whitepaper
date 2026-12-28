//! Other programs, which may hang.
use anyhow::{Result, bail};
use std::{
    io::Read,
    process::{Child, ExitStatus},
    sync::mpsc,
    time::Duration,
};

/// Wait for a program and read what it writes. One that takes longer than `limit` is stopped.
pub fn finish(mut child: Child, limit: Duration) -> Result<(ExitStatus, Vec<u8>, Vec<u8>)> {
    fn all(from: Option<impl Read + Send + 'static>) -> mpsc::Receiver<Vec<u8>> {
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let mut b = vec![];
            if let Some(mut f) = from {
                let _ = f.read_to_end(&mut b);
            }
            let _ = tx.send(b);
        });
        rx
    }
    let (out, err) = (all(child.stdout.take()), all(child.stderr.take()));
    // it closes its output when it ends
    let Ok(out) = out.recv_timeout(limit) else {
        let _ = child.kill();
        let _ = child.wait();
        bail!("stopped after {} minutes", limit.as_secs() / 60);
    };
    Ok((child.wait()?, out, err.recv().unwrap_or_default()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::{Command, Stdio};

    #[test]
    fn a_program_that_hangs_is_stopped() {
        let run = |script: &str, ms| {
            let c = Command::new("sh")
                .args(["-c", script])
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap();
            finish(c, Duration::from_millis(ms))
        };
        let t = std::time::Instant::now();
        assert!(run("exec sleep 30", 200).is_err());
        assert!(t.elapsed() < Duration::from_secs(10));
        let (status, out, err) = run("echo text; echo trouble >&2; exit 3", 10_000).unwrap();
        assert_eq!(status.code(), Some(3));
        assert_eq!((&out[..], &err[..]), (&b"text\n"[..], &b"trouble\n"[..]));
    }
}
