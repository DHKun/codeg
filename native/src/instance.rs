//! One running instance per login session.
//!
//! The first launch takes a lock and listens on a Unix socket; any later
//! launch hands its command line to it and exits. That is how a `codeg://`
//! link reaches the window that is already open, and it is also the last line
//! of defence against a launch loop: however many copies get started, one
//! survives.

use std::fs::File;
use std::io::{BufRead as _, BufReader, Write as _};
use std::os::fd::AsRawFd as _;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// How long a second launch waits for the first to start listening: the
/// first may have taken the lock a moment ago and not bound its socket yet.
const HANDOFF_PATIENCE: Duration = Duration::from_secs(3);

pub enum Claim {
    /// This process is the instance; serve later launches with [`Primary::serve`].
    Primary(Primary),
    /// Another instance took the arguments. Exit.
    Forwarded,
}

pub struct Primary {
    listener: UnixListener,
    /// Held for the life of the process; the kernel drops it if we die.
    _lock: File,
}

/// Where the lock and socket live: the per-user, per-session runtime directory.
pub fn runtime_dir() -> PathBuf {
    match std::env::var_os("XDG_RUNTIME_DIR").filter(|dir| !dir.is_empty()) {
        Some(dir) => PathBuf::from(dir).join("codeg-native"),
        // SAFETY: getuid cannot fail.
        None => std::env::temp_dir().join(format!("codeg-native-{}", unsafe { libc::getuid() })),
    }
}

/// Become the instance, or pass `args` to the one that already is.
pub fn claim(dir: &Path, args: &[String]) -> std::io::Result<Claim> {
    use std::os::unix::fs::DirBuilderExt as _;
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
    let socket = dir.join("instance.sock");
    let lock = File::options().create(true).truncate(false).write(true).open(dir.join("instance.lock"))?;

    // SAFETY: flock on a descriptor we own.
    let locked = unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0;
    if locked {
        // Whoever held the lock before is gone, so a socket file here is a
        // leftover and nobody is listening on it.
        let _ = std::fs::remove_file(&socket);
        let listener = UnixListener::bind(&socket)?;
        return Ok(Claim::Primary(Primary { listener, _lock: lock }));
    }

    let deadline = Instant::now() + HANDOFF_PATIENCE;
    loop {
        match hand_over(&socket, args) {
            Ok(()) => return Ok(Claim::Forwarded),
            Err(error) if Instant::now() >= deadline => return Err(error),
            Err(_) => std::thread::sleep(Duration::from_millis(25)),
        }
    }
}

fn hand_over(socket: &Path, args: &[String]) -> std::io::Result<()> {
    let mut stream = UnixStream::connect(socket)?;
    stream.set_read_timeout(Some(Duration::from_secs(2)))?;
    stream.set_write_timeout(Some(Duration::from_secs(2)))?;
    let mut line = serde_json::to_string(args).map_err(std::io::Error::other)?;
    line.push('\n');
    stream.write_all(line.as_bytes())?;
    let mut reply = String::new();
    BufReader::new(stream).read_line(&mut reply)?;
    if reply.trim() == "ok" {
        Ok(())
    } else {
        Err(std::io::Error::other("the running instance did not acknowledge"))
    }
}

impl Primary {
    /// Call `on_launch` with the arguments of every later launch, on a
    /// thread of its own.
    pub fn serve(self, on_launch: impl Fn(Vec<String>) + Send + 'static) {
        let _ = std::thread::Builder::new().name("single-instance".into()).spawn(move || {
            let _lock = self._lock;
            for stream in self.listener.incoming().flatten() {
                let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                let mut line = String::new();
                if BufReader::new(&stream).read_line(&mut line).is_err() {
                    continue;
                }
                let Ok(args) = serde_json::from_str::<Vec<String>>(line.trim()) else { continue };
                let _ = (&stream).write_all(b"ok\n");
                on_launch(args);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    #[test]
    fn a_second_launch_hands_its_arguments_to_the_first() {
        let dir = tempfile::tempdir().unwrap();
        let Claim::Primary(primary) = claim(dir.path(), &[]).unwrap() else {
            panic!("the first launch must become the instance");
        };
        let (seen, launches) = mpsc::channel();
        primary.serve(move |args| {
            let _ = seen.send(args);
        });

        let link = vec!["codeg-native".to_string(), "codeg://session/214".to_string()];
        assert!(matches!(claim(dir.path(), &link).unwrap(), Claim::Forwarded));
        assert_eq!(launches.recv_timeout(Duration::from_secs(2)).unwrap(), link);

        // And again: the instance keeps serving.
        assert!(matches!(claim(dir.path(), &link).unwrap(), Claim::Forwarded));
        assert!(launches.recv_timeout(Duration::from_secs(2)).is_ok());
    }

    #[test]
    fn a_dead_instances_socket_does_not_block_the_next_launch() {
        let dir = tempfile::tempdir().unwrap();
        // What a crashed instance leaves behind: the socket file, no listener,
        // and (because the kernel released it) no lock.
        drop(UnixListener::bind(dir.path().join("instance.sock")).unwrap());
        assert!(dir.path().join("instance.sock").exists());
        assert!(matches!(claim(dir.path(), &[]).unwrap(), Claim::Primary(_)));
    }
}
