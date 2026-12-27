//! Running external tools (plugin commands, page captures) with a time limit, never through a shell, starting another Curio, and how this one keeps its memory.

use std::io::{Read, Write};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Has threads share what memory they gave back. Glibc keeps up to eight stocks for each processor, and Curio's many short-lived threads fill them all, several hundred MB nobody uses. To be called before the first thread starts.
pub fn share_memory() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    unsafe {
        libc::mallopt(libc::M_ARENA_MAX, 2);
    }
}

pub struct ProcOutput {
    pub status: Option<i32>,
    pub stdout: Vec<u8>,
    pub stderr: String,
}

/// What a tool may print before it is stopped; a reply that large is a fault, not a result.
pub const MAX_OUTPUT: usize = 64 << 20;
const MAX_STDERR: usize = 1 << 20;
const TIMED_OUT: &str = " timed out after ";

/// The error `run` and its kin give for a tool stopped at its time limit, as against one that failed.
pub(crate) fn timed_out(err: &str) -> bool {
    err.contains(TIMED_OUT)
}

pub fn run(program: &str, args: &[String], stdin: Option<&[u8]>, timeout: Duration) -> Result<ProcOutput, String> {
    run_limited(program, args, stdin, timeout, None, &[], MAX_OUTPUT)
}

/// In `dir`, with `env` added to the environment it inherits.
pub fn run_in(program: &str, args: &[String], stdin: Option<&[u8]>, timeout: Duration, dir: Option<&std::path::Path>, env: &[(String, String)]) -> Result<ProcOutput, String> {
    run_limited(program, args, stdin, timeout, dir, env, MAX_OUTPUT)
}

/// Runs the program and everything it starts as one group: a timeout stops them all, and output still held open by a leftover child doesn't hold up the caller past the deadline.
pub fn run_limited(program: &str, args: &[String], stdin: Option<&[u8]>, timeout: Duration, dir: Option<&std::path::Path>, env: &[(String, String)], max_output: usize) -> Result<ProcOutput, String> {
    let (mut child, group) = start(program, args, stdin, dir, env)?;
    let out_rx = drain(child.stdout.take(), max_output);
    let err_rx = drain(child.stderr.take(), MAX_STDERR);
    let deadline = Instant::now() + timeout;
    let timed_out = || format!("{program}{TIMED_OUT}{}s", timeout.as_secs());
    let status = wait_until(&mut child, &group, deadline).map_err(|e| e.unwrap_or_else(timed_out))?;
    let Ok((stdout, over)) = out_rx.recv_deadline(deadline) else {
        group.kill(&mut child);
        return Err(timed_out());
    };
    let stderr = err_rx.recv_deadline(deadline).map(|(b, _)| String::from_utf8_lossy(&b).to_string()).unwrap_or_default();
    if over {
        return Err(format!("{program} printed more than {} MB", max_output >> 20));
    }
    Ok(ProcOutput { status, stdout, stderr })
}

/// Like `run`, but the output goes to `each` as it is printed and is not kept. Ends the program once `stop` says so.
pub fn run_streamed(program: &str, args: &[String], timeout: Duration, stop: &dyn Fn() -> bool, each: &mut dyn FnMut(&[u8])) -> Result<ProcOutput, String> {
    let (mut child, group) = start(program, args, None, None, &[])?;
    let err_rx = drain(child.stderr.take(), MAX_STDERR);
    let (tx, rx) = crossbeam_channel::bounded::<Vec<u8>>(8);
    if let Some(mut out) = child.stdout.take() {
        std::thread::spawn(move || {
            let mut buf = vec![0u8; 64 << 10];
            while let Ok(n) = out.read(&mut buf) {
                if n == 0 || tx.send(buf[..n].to_vec()).is_err() {
                    break;
                }
            }
        });
    }
    let deadline = Instant::now() + timeout;
    let timed_out = || format!("{program}{TIMED_OUT}{}s", timeout.as_secs());
    loop {
        match rx.recv_timeout(Duration::from_millis(100)) {
            Ok(chunk) => each(&chunk),
            Err(crossbeam_channel::RecvTimeoutError::Disconnected) => break,
            Err(crossbeam_channel::RecvTimeoutError::Timeout) => {}
        }
        if stop() {
            group.kill(&mut child);
            return Err(format!("{program} was stopped"));
        }
        if Instant::now() > deadline {
            group.kill(&mut child);
            return Err(timed_out());
        }
    }
    let status = wait_until(&mut child, &group, deadline).map_err(|e| e.unwrap_or_else(timed_out))?;
    let stderr = err_rx.recv_deadline(deadline).map(|(b, _)| String::from_utf8_lossy(&b).to_string()).unwrap_or_default();
    Ok(ProcOutput { status, stdout: Vec::new(), stderr })
}

/// The pipe a line came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pipe {
    Out,
    Err,
}

/// How a program run line by line ended, with the last of what it printed.
#[derive(Debug, Default)]
pub struct Lines {
    pub status: Option<i32>,
    pub stdout: String,
    pub stderr: String,
    /// `stop` was set and the program and everything it started were stopped.
    pub stopped: bool,
}

/// Runs the program, handing `line` each line it prints on either pipe as it comes, until it ends, `stop` is set or the deadline passes; keeps the last `keep` bytes of each pipe.
/// A carriage return ends a line too, as progress bars redraw their line with one.
pub fn run_lines(program: &str, args: &[String], stdin: Option<&[u8]>, dir: Option<&std::path::Path>, env: &[(String, String)], timeout: Duration, stop: &std::sync::atomic::AtomicBool, line: &mut dyn FnMut(Pipe, &str), keep: usize) -> Result<Lines, String> {
    let (mut child, group) = start(program, args, stdin, dir, env)?;
    let (tx, rx) = crossbeam_channel::bounded::<(Pipe, String)>(4096);
    let read_lines = |pipe: Option<Box<dyn Read + Send>>, which: Pipe, tx: crossbeam_channel::Sender<(Pipe, String)>| {
        std::thread::spawn(move || {
            let Some(mut p) = pipe else { return };
            let mut buf = vec![0u8; 16 << 10];
            let mut held: Vec<u8> = Vec::new();
            while let Ok(n) = p.read(&mut buf) {
                if n == 0 {
                    break;
                }
                for &b in &buf[..n] {
                    if b == b'\n' || b == b'\r' {
                        if !held.is_empty() && tx.send((which, String::from_utf8_lossy(&held).to_string())).is_err() {
                            return;
                        }
                        held.clear();
                    } else if held.len() < 64 << 10 {
                        held.push(b);
                    }
                }
            }
            if !held.is_empty() {
                let _ = tx.send((which, String::from_utf8_lossy(&held).to_string()));
            }
        })
    };
    read_lines(child.stdout.take().map(|p| Box::new(p) as Box<dyn Read + Send>), Pipe::Out, tx.clone());
    read_lines(child.stderr.take().map(|p| Box::new(p) as Box<dyn Read + Send>), Pipe::Err, tx);
    let mut out = Lines::default();
    let (mut tail_out, mut tail_err) = (std::collections::VecDeque::<String>::new(), std::collections::VecDeque::<String>::new());
    let (mut out_bytes, mut err_bytes) = (0usize, 0usize);
    let mut take = |which: Pipe, s: String, line: &mut dyn FnMut(Pipe, &str)| {
        line(which, &s);
        let (tail, bytes) = if which == Pipe::Out { (&mut tail_out, &mut out_bytes) } else { (&mut tail_err, &mut err_bytes) };
        *bytes += s.len() + 1;
        tail.push_back(s);
        while *bytes > keep && tail.len() > 1 {
            if let Some(old) = tail.pop_front() {
                *bytes = bytes.saturating_sub(old.len() + 1);
            }
        }
    };
    let deadline = Instant::now() + timeout;
    let mut pipes_open = true;
    loop {
        if pipes_open {
            match rx.recv_timeout(Duration::from_millis(50)) {
                Ok((which, s)) => take(which, s, line),
                Err(crossbeam_channel::RecvTimeoutError::Disconnected) => {
                    pipes_open = false;
                }
                Err(crossbeam_channel::RecvTimeoutError::Timeout) => {}
            }
        } else {
            std::thread::sleep(Duration::from_millis(50));
        }
        if stop.load(std::sync::atomic::Ordering::Relaxed) {
            group.kill(&mut child);
            out.stopped = true;
            break;
        }
        if Instant::now() > deadline {
            group.kill(&mut child);
            return Err(format!("{program} was stopped after {}s", timeout.as_secs()));
        }
        match child.try_wait() {
            Ok(Some(s)) => {
                out.status = s.code();
                // what it printed last, while the pipes close
                let end = Instant::now() + Duration::from_secs(2);
                while let Ok((which, s)) = rx.recv_deadline(end) {
                    take(which, s, line);
                }
                break;
            }
            Ok(None) => {}
            Err(e) => {
                group.kill(&mut child);
                return Err(e.to_string());
            }
        }
    }
    out.stdout = tail_out.into_iter().collect::<Vec<_>>().join("\n");
    out.stderr = tail_err.into_iter().collect::<Vec<_>>().join("\n");
    Ok(out)
}

fn start(program: &str, args: &[String], stdin: Option<&[u8]>, dir: Option<&std::path::Path>, env: &[(String, String)]) -> Result<(std::process::Child, Group), String> {
    let mut cmd = Command::new(program);
    if let Some(d) = dir {
        cmd.current_dir(d);
    }
    cmd.envs(env.iter().map(|(k, v)| (k, v)));
    cmd.args(args).stdin(if stdin.is_some() { Stdio::piped() } else { Stdio::null() }).stdout(Stdio::piped()).stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    let mut child = cmd.spawn().map_err(|e| format!("could not start {program}: {e}"))?;
    let group = Group::of(&child);
    if let Some(data) = stdin {
        if let Some(mut si) = child.stdin.take() {
            let data = data.to_vec();
            std::thread::spawn(move || {
                let _ = si.write_all(&data);
            });
        }
    }
    Ok((child, group))
}

/// The exit code once the program ends; past the deadline the group is stopped and `Err(None)` returned.
fn wait_until(child: &mut std::process::Child, group: &Group, deadline: Instant) -> Result<Option<i32>, Option<String>> {
    loop {
        match child.try_wait() {
            Ok(Some(s)) => return Ok(s.code()),
            Ok(None) if Instant::now() > deadline => {
                group.kill(child);
                return Err(None);
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(20)),
            Err(e) => {
                group.kill(child);
                return Err(Some(e.to_string()));
            }
        }
    }
}

/// Reads a pipe on its own thread, keeping at most `max` bytes; the flag says more was printed.
fn drain<R: Read + Send + 'static>(pipe: Option<R>, max: usize) -> crossbeam_channel::Receiver<(Vec<u8>, bool)> {
    let (tx, rx) = crossbeam_channel::bounded(1);
    std::thread::spawn(move || {
        let mut b = Vec::new();
        let mut over = false;
        if let Some(p) = pipe {
            let _ = p.take(max as u64 + 1).read_to_end(&mut b);
            if b.len() > max {
                b.truncate(max);
                over = true;
            }
        }
        let _ = tx.send((b, over));
    });
    rx
}

/// The program's process tree: a Job object on Windows, a process group on Unix.
struct Group {
    #[cfg(windows)]
    job: Option<windows::Win32::Foundation::HANDLE>,
    #[cfg(unix)]
    pid: i32,
}

impl Group {
    #[cfg(windows)]
    fn of(child: &std::process::Child) -> Group {
        use std::os::windows::io::AsRawHandle;
        use windows::Win32::Foundation::{CloseHandle, HANDLE};
        use windows::Win32::System::JobObjects::{AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation, SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE};
        let job = unsafe { CreateJobObjectW(None, windows::core::PCWSTR::null()) }.ok().filter(|job| {
            let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            let _ = unsafe { SetInformationJobObject(*job, JobObjectExtendedLimitInformation, &info as *const _ as *const std::ffi::c_void, std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32) };
            let ok = unsafe { AssignProcessToJobObject(*job, HANDLE(child.as_raw_handle())) }.is_ok();
            if !ok {
                let _ = unsafe { CloseHandle(*job) };
            }
            ok
        });
        Group { job }
    }

    #[cfg(unix)]
    fn of(child: &std::process::Child) -> Group {
        Group { pid: child.id() as i32 }
    }

    #[cfg(not(any(windows, unix)))]
    fn of(_: &std::process::Child) -> Group {
        Group {}
    }

    fn kill(&self, child: &mut std::process::Child) {
        #[cfg(windows)]
        if let Some(job) = self.job {
            let _ = unsafe { windows::Win32::System::JobObjects::TerminateJobObject(job, 1) };
        }
        #[cfg(unix)]
        unsafe {
            libc::killpg(self.pid, libc::SIGKILL);
        }
        let _ = child.kill();
        let _ = child.wait();
    }
}

impl Drop for Group {
    fn drop(&mut self) {
        #[cfg(windows)]
        if let Some(job) = self.job {
            let _ = unsafe { windows::Win32::Foundation::CloseHandle(job) };
        }
    }
}

/// Starts another process of this program, which may outlive this one.
#[cfg(not(windows))]
pub fn start_curio(args: &[&std::ffi::OsStr]) -> std::io::Result<()> {
    let mut child = Command::new(std::env::current_exe()?).args(args).spawn()?;
    std::thread::spawn(move || child.wait());
    Ok(())
}

/// Starts another process of this program, which may outlive this one.
/// `Command` would hand it every handle that can be inherited, and `tiny_http` keeps such a one of each connection to the web API, which then stays open without anybody to answer once this process ends.
#[cfg(windows)]
pub fn start_curio(args: &[&std::ffi::OsStr]) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows::core::{PCWSTR, PWSTR};
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{CreateProcessW, PROCESS_CREATION_FLAGS, PROCESS_INFORMATION, STARTUPINFOW};
    let (quote, slash) = (u16::from(b'"'), u16::from(b'\\'));
    let mut line = vec![];
    for arg in std::iter::once(std::env::current_exe()?.as_os_str()).chain(args.iter().copied()) {
        // no path has a quote in it, but a backslash at its end would take the closing one for a part of it
        line.push(quote);
        line.extend(arg.encode_wide());
        let ending = line.iter().rev().take_while(|&&c| c == slash).count();
        line.extend(std::iter::repeat_n(slash, ending));
        line.extend([quote, u16::from(b' ')]);
    }
    line.push(0);
    let how = STARTUPINFOW { cb: std::mem::size_of::<STARTUPINFOW>() as u32, ..Default::default() };
    let mut started = PROCESS_INFORMATION::default();
    unsafe {
        CreateProcessW(PCWSTR::null(), Some(PWSTR(line.as_mut_ptr())), None, None, false, PROCESS_CREATION_FLAGS(0), None, PCWSTR::null(), &how, &mut started)?;
        let _ = CloseHandle(started.hThread);
        let _ = CloseHandle(started.hProcess);
    }
    Ok(())
}

/// Replace `{input}`, `{output}`, `{size}` placeholders in a command template. What is put in is taken as it is, also a file's name with such a word in braces.
pub fn expand(template: &[String], vars: &[(&str, String)]) -> Vec<String> {
    template
        .iter()
        .map(|a| {
            let mut out = String::with_capacity(a.len());
            let mut rest = a.as_str();
            while let Some(at) = rest.find('{') {
                out.push_str(&rest[..at]);
                rest = &rest[at..];
                match vars.iter().find_map(|(k, v)| Some((rest[1..].strip_prefix(k)?.strip_prefix('}')?, v))) {
                    Some((after, v)) => {
                        out.push_str(v);
                        rest = after;
                    }
                    None => {
                        out.push('{');
                        rest = &rest[1..];
                    }
                }
            }
            out + rest
        })
        .collect()
}
