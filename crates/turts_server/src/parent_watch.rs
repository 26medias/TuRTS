//! `--exit-when-stdin-closes`: stop the server when its parent is gone.
//!
//! The program that starts the server as a child process (solo play, `turts_client --solo`) holds
//! the write end of the pipe that is the standard input of the server. When that program ends for
//! any reason, also a kill with SIGKILL, the operating system closes the pipe. A thread of the
//! server reads the pipe, sees the end of the stream, and asks the app to exit. This needs no
//! operating system call that only one platform has: a Windows parent that dies closes its handles
//! in the same way.

use std::io::Read;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use bevy::app::{App, AppExit, Last};
use bevy::prelude::{MessageWriter, Res, Resource};

/// Set by the reader thread when the standard input has ended.
#[derive(Resource, Clone)]
pub struct StdinClosed(Arc<AtomicBool>);

/// Start the reader thread and add the system that exits the app. The thread ends the process
/// together with the app, so it needs no join.
pub fn install(app: &mut App) {
    let closed = Arc::new(AtomicBool::new(false));
    spawn_reader(std::io::stdin(), closed.clone());
    app.insert_resource(StdinClosed(closed));
    app.add_systems(Last, exit_when_closed);
}

/// Read `input` to its end, or to its first error, and then set `closed`. The bytes are dropped.
fn spawn_reader(mut input: impl Read + Send + 'static, closed: Arc<AtomicBool>) {
    std::thread::Builder::new()
        .name("parent-watch".into())
        .spawn(move || {
            let mut sink = [0u8; 256];
            loop {
                match input.read(&mut sink) {
                    Ok(0) => break,
                    Ok(_) => {}
                    Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
                    Err(_) => break,
                }
            }
            closed.store(true, Ordering::SeqCst);
        })
        .expect("the parent-watch thread starts");
}

fn exit_when_closed(closed: Res<StdinClosed>, mut exit: MessageWriter<AppExit>) {
    if closed.0.load(Ordering::SeqCst) {
        eprintln!("turts_server: standard input ended, so the parent is gone: exit");
        exit.write(AppExit::Success);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;
    use std::time::{Duration, Instant};

    fn wait_for(flag: &AtomicBool) -> bool {
        let end = Instant::now() + Duration::from_secs(5);
        while Instant::now() < end {
            if flag.load(Ordering::SeqCst) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        false
    }

    /// The flag goes up at the end of the stream, and not before.
    #[test]
    fn the_flag_is_set_when_the_input_ends() {
        let closed = Arc::new(AtomicBool::new(false));
        spawn_reader(Cursor::new(vec![1u8; 1000]), closed.clone());
        assert!(wait_for(&closed), "the reader did not see the end");
    }

    /// A pipe with a writer is not an end: the flag stays down until the writer is dropped.
    #[test]
    fn an_open_pipe_keeps_the_flag_down_until_the_writer_goes() {
        let (reader, writer) = std::io::pipe().expect("a pipe");
        let closed = Arc::new(AtomicBool::new(false));
        spawn_reader(reader, closed.clone());
        std::thread::sleep(Duration::from_millis(200));
        assert!(
            !closed.load(Ordering::SeqCst),
            "the flag rose with a writer open"
        );
        drop(writer);
        assert!(wait_for(&closed), "the reader did not see the writer go");
    }

    #[test]
    fn the_system_asks_the_app_to_exit_once_the_flag_is_up() {
        use bevy::prelude::*;
        let mut app = App::new();
        let flag = Arc::new(AtomicBool::new(false));
        app.add_plugins(bevy::app::ScheduleRunnerPlugin::default());
        app.insert_resource(StdinClosed(flag.clone()));
        app.add_systems(Last, exit_when_closed);
        app.update();
        assert!(app.should_exit().is_none());
        flag.store(true, Ordering::SeqCst);
        app.update();
        assert_eq!(app.should_exit(), Some(AppExit::Success));
    }
}
