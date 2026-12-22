//! Where a running program is, about every thousandth of a second of the
//! processor time it uses: what the profiler counts.
//!
//! - Linux: a small library of ours goes into the program (sampler.c), and
//!   notes its own call stack each time the clock says so
//! - Windows: this program looks at the other one from outside, a thread at a
//!   time: stop it, walk its stack, let it go on

use std::path::PathBuf;
use std::time::Duration;

/// A file that was loaded into the program: itself, or a library
pub struct Module {
    pub path: PathBuf,
    pub start: u64,
    pub end: u64,
    /// How far it was moved from where it was linked for
    pub moved: u64,
}

#[derive(Default)]
pub struct Samples {
    /// The program itself comes first
    pub modules: Vec<Module>,
    /// Each time: the addresses of the calls it was in, the innermost first
    pub stacks: Vec<Vec<u64>>,
    /// How much each of them counts for; none: all the same
    pub weights: Vec<u64>,
    /// The processor time it used
    pub cpu: Duration,
}

pub use here::Sampler;

#[cfg(target_os = "linux")]
mod here {
    use std::fs;
    use std::path::Path;

    use super::*;
    use crate::files::failed;
    use crate::paths::text;
    use crate::run::{Capture, Runs, Stream};

    /// As in sampler.c
    const NOTE: usize = 128;
    const NOTES_AT: usize = 65536;
    const TEXT_AT: usize = 64;

    pub struct Sampler {
        file: PathBuf,
        program: PathBuf,
    }

    impl Sampler {
        /// `dir`: a folder for what it needs. `cc`: a C compiler.
        pub async fn new(runs: &Runs, cc: &str, dir: &Path, program: &Path) -> Result<Self, String> {
            let (source, library, file) = (dir.join("sampler.c"), dir.join("sampler.so"), dir.join("samples"));
            fs::write(&source, include_str!("sampler.c")).map_err(failed("open", &source))?;
            fs::write(&file, "").map_err(failed("open", &file))?;
            let args = ["-std=gnu11", "-O2", "-shared", "-fPIC", "-o", &text(&library), &text(&source)].map(String::from).to_vec();
            let r = runs.capture(Capture::new(cc, args, dir)).await;
            if r.code != Some(0) {
                return Err(format!("The profiler's own part doesn't build here: {}", r.error.unwrap_or(r.err)));
            }
            Ok(Sampler { file, program: program.into() })
        }

        pub fn attach(&self, run: Stream) -> Stream {
            run.env("LD_PRELOAD", &text(&self.file.with_file_name("sampler.so"))).env("MHDE_SAMPLES", &text(&self.file))
        }

        /// Once it has ended
        pub fn take(self) -> Samples {
            read(&fs::read(&self.file).unwrap_or_default(), &self.program)
        }
    }

    fn read(file: &[u8], program: &Path) -> Samples {
        let number = |i: usize| file.get(i * 8..i * 8 + 8).map_or(0, |b| u64::from_ne_bytes(b.try_into().unwrap()));
        let said = file.get(TEXT_AT..NOTES_AT).unwrap_or_default();
        let said = String::from_utf8_lossy(&said[..said.iter().position(|b| *b == 0).unwrap_or(said.len())]).into_owned();
        let modules = said.lines().enumerate().filter_map(|(i, l)| {
            let mut parts = l.splitn(4, ' ');
            let mut hex = || u64::from_str_radix(parts.next()?, 16).ok();
            let (moved, start, end) = (hex()?, hex()?, hex()?);
            Some(Module { path: if i == 0 { program.into() } else { parts.next()?.into() }, start, end, moved })
        });
        // one it was in the middle of writing is empty, or short
        let room = file.len().saturating_sub(NOTES_AT) / (NOTE * 8);
        let stacks = (0..room.min(number(0) as usize)).filter_map(|n| {
            let at = NOTES_AT / 8 + n * NOTE;
            let count = (number(at) as usize).min(NOTE - 1);
            (count > 0).then(|| (1..=count).map(|i| number(at + i)).collect())
        });
        Samples { modules: modules.collect(), stacks: stacks.collect(), weights: vec![], cpu: Duration::from_nanos(number(1)) }
    }
}

#[cfg(all(windows, target_arch = "x86_64"))]
mod here {
    use std::collections::HashMap;
    use std::mem::{size_of, zeroed};
    use std::path::Path;
    use std::ptr::null;
    use std::sync::{Arc, Mutex};
    use std::thread::{self, JoinHandle};
    use std::time::Instant;

    use windows_sys::Win32::Foundation::{CloseHandle, FILETIME, HANDLE, INVALID_HANDLE_VALUE, WAIT_TIMEOUT};
    use windows_sys::Win32::Media::{timeBeginPeriod, timeEndPeriod};
    use windows_sys::Win32::System::Diagnostics::Debug::*;
    use windows_sys::Win32::System::Diagnostics::ToolHelp::*;
    use windows_sys::Win32::System::SystemInformation::IMAGE_FILE_MACHINE_AMD64;
    use windows_sys::Win32::System::Threading::*;
    use windows_sys::Win32::System::WindowsProgramming::QueryThreadCycleTime;

    use super::*;
    use crate::run::{Runs, Stream};

    /// How many calls deep, and how many times at most
    const DEEP: usize = 128;
    const MOST: usize = 40_000;
    /// A few hundredths of a millisecond. Stopping a thread costs it some
    /// thousands: one that only waits would look busy because we looked.
    const HARDLY: u64 = 100_000;

    pub struct Sampler {
        watching: Arc<Mutex<Option<JoinHandle<Samples>>>>,
    }

    impl Sampler {
        pub async fn new(_: &Runs, _: &str, _: &Path, _: &Path) -> Result<Self, String> {
            Ok(Sampler { watching: Default::default() })
        }

        pub fn attach(&self, run: Stream) -> Stream {
            let watching = self.watching.clone();
            run.on_start(move |pid| *watching.lock().unwrap() = Some(thread::spawn(move || watch(pid))))
        }

        pub fn take(self) -> Samples {
            let watching = self.watching.lock().unwrap().take();
            watching.and_then(|w| w.join().ok()).unwrap_or_default()
        }
    }

    /// Closed when it's done with
    struct Handle(HANDLE);
    impl Handle {
        fn new(h: HANDLE) -> Option<Self> {
            (!h.is_null() && h != INVALID_HANDLE_VALUE).then_some(Handle(h))
        }
    }
    impl Drop for Handle {
        fn drop(&mut self) {
            // SAFETY: it's ours, and this is the last use of it
            unsafe { CloseHandle(self.0) };
        }
    }

    /// Windows wants this one at a multiple of 16
    #[repr(align(16))]
    struct Registers(CONTEXT);

    fn watch(pid: u32) -> Samples {
        // the stack walker works for one program at a time
        static WALKER: Mutex<()> = Mutex::new(());
        let _one = WALKER.lock().unwrap_or_else(|e| e.into_inner());
        let mut samples = Samples::default();
        // SAFETY: the structures passed to Windows are ours, of the size they
        // say they are, and live until each call returns; the handles are open.
        unsafe {
            let Some(process) = Handle::new(OpenProcess(PROCESS_QUERY_INFORMATION | PROCESS_VM_READ | PROCESS_SYNCHRONIZE, 0, pid)) else { return samples };
            let process = process.0;
            SymSetOptions(SYMOPT_DEFERRED_LOADS | SYMOPT_FAIL_CRITICAL_ERRORS);
            if SymInitializeW(process, null(), 0) == 0 {
                return samples;
            }
            timeBeginPeriod(1);
            // it looks for a moment, a thousand times a second: on a busy
            // computer too
            SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL);
            let mut threads: HashMap<u32, (Handle, u64)> = HashMap::new();
            let (begun, mut looked) = (Instant::now(), None::<Instant>);
            while WaitForSingleObject(process, 1) == WAIT_TIMEOUT && samples.stacks.len() < MOST {
                // new threads and libraries come mostly at the start; making
                // the lists takes a while itself, so not at every look
                let age = begun.elapsed().as_millis() as u64;
                let often = Duration::from_millis((age / 4).clamp(5, 100));
                if looked.is_none_or(|t| t.elapsed() > often) {
                    looked = Some(Instant::now());
                    if modules(pid, &mut samples.modules) {
                        SymRefreshModuleList(process);
                    }
                    find_threads(pid, &mut threads);
                }
                for (thread, cycles) in threads.values_mut() {
                    // one that's waiting for something isn't using the processor
                    let mut now = 0;
                    if QueryThreadCycleTime(thread.0, &mut now) == 0 || now.saturating_sub(*cycles) < HARDLY {
                        continue;
                    }
                    let used = now - std::mem::replace(cycles, now);
                    let stack = stack(process, thread.0);
                    if !stack.is_empty() {
                        samples.stacks.push(stack);
                        samples.weights.push(used);
                    }
                }
            }
            timeEndPeriod(1);
            // still going, but there's enough: the time so far
            let mut times: [FILETIME; 4] = zeroed();
            let [made, ended, kernel, user] = &mut times;
            GetProcessTimes(process, made, ended, kernel, user);
            let ticks = |t: &FILETIME| (t.dwHighDateTime as u64) << 32 | t.dwLowDateTime as u64;
            samples.cpu = Duration::from_nanos((ticks(kernel) + ticks(user)) * 100);
            SymCleanup(process);
        }
        samples
    }

    /// The calls a thread is in. Nothing here may wait for the thread: it's
    /// stopped.
    unsafe fn stack(process: HANDLE, thread: HANDLE) -> Vec<u64> {
        let mut found = Vec::with_capacity(DEEP);
        // SAFETY: as in `watch`; the thread goes on whatever happens in between
        unsafe {
            if SuspendThread(thread) == u32::MAX {
                return found;
            }
            let mut registers = Registers(zeroed());
            let r = &mut registers.0;
            r.ContextFlags = CONTEXT_FULL_AMD64;
            if GetThreadContext(thread, r) != 0 {
                let mut frame: STACKFRAME64 = zeroed();
                for (part, at) in [(&mut frame.AddrPC, r.Rip), (&mut frame.AddrStack, r.Rsp), (&mut frame.AddrFrame, r.Rbp)] {
                    (part.Offset, part.Mode) = (at, AddrModeFlat);
                }
                while found.len() < DEEP {
                    let more = StackWalk64(IMAGE_FILE_MACHINE_AMD64 as u32, process, thread, &mut frame, (&raw mut *r).cast(), None, Some(SymFunctionTableAccess64), Some(SymGetModuleBase64), None);
                    if more == 0 || frame.AddrPC.Offset == 0 {
                        break;
                    }
                    // a return address is after the call: the call is the
                    // line we want
                    found.push(frame.AddrPC.Offset - u64::from(!found.is_empty()));
                }
            }
            ResumeThread(thread);
        }
        found
    }

    /// Did that change them?
    unsafe fn modules(pid: u32, known: &mut Vec<Module>) -> bool {
        let before = known.len();
        // SAFETY: as in `watch`
        unsafe {
            let Some(list) = Handle::new(CreateToolhelp32Snapshot(TH32CS_SNAPMODULE, pid)) else { return false };
            let mut m: MODULEENTRY32W = zeroed();
            m.dwSize = size_of::<MODULEENTRY32W>() as u32;
            let mut more = Module32FirstW(list.0, &mut m);
            while more != 0 {
                let start = m.modBaseAddr as u64;
                if !known.iter().any(|k| k.start == start) {
                    let end = m.szExePath.iter().position(|c| *c == 0).unwrap_or(m.szExePath.len());
                    known.push(Module { path: String::from_utf16_lossy(&m.szExePath[..end]).into(), start, end: start + m.modBaseSize as u64, moved: start });
                }
                more = Module32NextW(list.0, &mut m);
            }
        }
        known.len() != before
    }

    unsafe fn find_threads(pid: u32, known: &mut HashMap<u32, (Handle, u64)>) {
        // SAFETY: as in `watch`
        unsafe {
            let Some(list) = Handle::new(CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0)) else { return };
            let mut t: THREADENTRY32 = zeroed();
            t.dwSize = size_of::<THREADENTRY32>() as u32;
            let mut more = Thread32First(list.0, &mut t);
            while more != 0 {
                if t.th32OwnerProcessID == pid
                    && !known.contains_key(&t.th32ThreadID)
                    && let Some(h) = Handle::new(OpenThread(THREAD_SUSPEND_RESUME | THREAD_GET_CONTEXT | THREAD_QUERY_INFORMATION, 0, t.th32ThreadID))
                {
                    known.insert(t.th32ThreadID, (h, 0));
                }
                more = Thread32Next(list.0, &mut t);
            }
        }
    }
}

#[cfg(not(any(target_os = "linux", all(windows, target_arch = "x86_64"))))]
mod here {
    use std::path::Path;

    use super::*;
    use crate::run::{Runs, Stream};

    pub struct Sampler;

    impl Sampler {
        pub async fn new(_: &Runs, _: &str, _: &Path, _: &Path) -> Result<Self, String> {
            Err("The profiler works on Linux (WSL too) and on 64-bit Windows, not on this system".into())
        }
        pub fn attach(&self, run: Stream) -> Stream {
            run
        }
        pub fn take(self) -> Samples {
            Samples::default()
        }
    }
}
