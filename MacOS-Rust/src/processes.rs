use crate::config::{LaunchTarget, LauncherItem};
use plist::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::io;
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::thread;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

const GENERIC_IDS: [&str; 3] = ["org.pythonmac.unspecified", "org.python.python", "com.apple.scripteditor.id"];

#[derive(Clone, Default)]
pub struct Snapshot {
    visibility: HashMap<String, bool>,
    commands: Vec<String>,
}

// Only the background status collector refreshes this cache. Never hold its
// mutex while invoking external commands or launching an application.
static LAST_SNAPSHOT: OnceLock<Mutex<Arc<Snapshot>>> = OnceLock::new();
static PENDING_LAUNCHES: OnceLock<Mutex<HashMap<PathBuf, Instant>>> = OnceLock::new();

fn snapshot_cache() -> &'static Mutex<Arc<Snapshot>> {
    LAST_SNAPSHOT.get_or_init(|| Mutex::new(Arc::new(Snapshot::default())))
}

fn pending_launches() -> &'static Mutex<HashMap<PathBuf, Instant>> {
    PENDING_LAUNCHES.get_or_init(|| Mutex::new(HashMap::new()))
}

pub fn snapshot() -> Snapshot {
    let mut result = Snapshot::default();
    let script = "tell application \"System Events\"\nset output to \"\"\nrepeat with p in application processes\ntry\nset output to output & (bundle identifier of p as text) & tab & (visible of p as text) & linefeed\nend try\nend repeat\nreturn output\nend tell";
    if let Ok(output) = Command::new("/usr/bin/nice").args(["-n","15","/usr/bin/osascript","-e",script]).output() {
        if output.status.success() {
            for line in String::from_utf8_lossy(&output.stdout).lines() {
                if let Some((id, visible))=line.split_once('\t') {
                    let id=id.trim().to_lowercase();
                    if !id.is_empty() { let active=visible.trim().eq_ignore_ascii_case("true"); result.visibility.entry(id).and_modify(|v|*v|=active).or_insert(active); }
                }
            }
        }
    }
    if let Ok(output)=Command::new("/usr/bin/nice").args(["-n","15","/bin/ps","-axo","command="]).output() {
        if output.status.success() { result.commands=String::from_utf8_lossy(&output.stdout).lines().map(str::trim).filter(|v|!v.is_empty()).map(str::to_string).collect(); }
    }
    *snapshot_cache().lock().unwrap_or_else(|e| e.into_inner()) = Arc::new(result.clone());
    result
}

fn app_info(path: &Path) -> (String,String,PathBuf) {
    let fallback=path.file_stem().and_then(|v|v.to_str()).unwrap_or_default().to_string();
    let mut id=String::new(); let mut executable=fallback;
    if let Ok(Value::Dictionary(dict))=Value::from_file(path.join("Contents/Info.plist")) {
        id=dict.get("CFBundleIdentifier").and_then(Value::as_string).unwrap_or_default().trim().to_string();
        if let Some(value)=dict.get("CFBundleExecutable").and_then(Value::as_string).filter(|v|!v.trim().is_empty()) { executable=value.trim().to_string(); }
    }
    let executable_path=path.join("Contents/MacOS").join(&executable);
    (id,executable,executable_path)
}

pub fn is_running(target:&LaunchTarget,snapshot:&Snapshot)->bool {
    if !target.detection.is_empty() { return snapshot.commands.iter().any(|c|c.contains(&target.detection)); }
    if !target.path.exists() { return false; }
    if target.path.extension().and_then(|v|v.to_str()).map(|v|v.eq_ignore_ascii_case("app"))!=Some(true) {
        let target=target.path.canonicalize().unwrap_or_else(|_|target.path.clone()).to_string_lossy().into_owned();
        return snapshot.commands.iter().any(|c|c==&target||c.starts_with(&(target.clone()+" ")));
    }
    let (id,executable,exe_path)=app_info(&target.path);
    let normalized=id.to_lowercase();
    if !normalized.is_empty()&&!GENERIC_IDS.contains(&normalized.as_str()) {
        if let Some(visible)=snapshot.visibility.get(&normalized) {
            if target.path.file_stem().and_then(|v|v.to_str()).map(|v|v.eq_ignore_ascii_case("volanta")).unwrap_or(false) { return *visible; }
            return true;
        }
    }
    let exe=exe_path.to_string_lossy(); let bundle=target.path.to_string_lossy();
    snapshot.commands.iter().any(|c|c==exe.as_ref()||c.starts_with(&(exe.to_string()+" "))||c.contains(bundle.as_ref())||c.split_whitespace().next().map(|v|v.ends_with(&format!("/{executable}"))).unwrap_or(false))
}

pub fn item_state(item:&LauncherItem,snapshot:&Snapshot)->(bool,bool) {
    let states:Vec<_>=item.targets.iter().map(|t|is_running(t,snapshot)).collect();
    (states.iter().any(|v|*v),!states.is_empty()&&states.iter().all(|v|*v))
}

pub fn launch_item(item:&LauncherItem)->Result<(),String> {
    if item.targets.is_empty() { return Err("Nothing has been configured for this button.".into()); }
    let current = Arc::clone(&snapshot_cache().lock().unwrap_or_else(|e| e.into_inner()));
    let mut errors=Vec::new();
    for target in &item.targets {
        if !target.path.exists() { errors.push(format!("Not found: {}",target.path.display())); continue; }
        if is_running(target,&current) { continue; }
        let path_key = target.path.canonicalize().unwrap_or_else(|_| target.path.clone());
        {
            let mut pending = pending_launches().lock().unwrap_or_else(|e| e.into_inner());
            let now = Instant::now();
            pending.retain(|_, until| *until > now);
            if pending.contains_key(&path_key) { continue; }
            pending.insert(path_key.clone(), now + Duration::from_secs(12));
        }
        let is_bundle = target.path.extension().and_then(|v| v.to_str())
            .is_some_and(|v| v.eq_ignore_ascii_case("app"));
        let result = if is_bundle || (!target.hidden && target.args.is_empty()) {
            let mut command = Command::new("/usr/bin/open");
            command.arg(&target.path);
            if !target.args.is_empty() {
                command.arg("--args").args(&target.args);
            }
            spawn_reaped(command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()))
        } else {
            let mut command = Command::new(&target.path);
            spawn_reaped(command.args(&target.args)
                .current_dir(target.path.parent().unwrap_or(Path::new("/")))
                .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()))
        };
        if let Err(error)=result {
            pending_launches().lock().unwrap_or_else(|e| e.into_inner()).remove(&path_key);
            errors.push(format!("Cannot launch {}: {error}",target.path.display()));
        }
    }
    if errors.is_empty(){Ok(())}else{Err(errors.join("\n\n"))}
}

pub fn quit_item(item:&LauncherItem)->Result<(),String> {
    // Explicit Quit allows a later restart without waiting for the launch guard.
    {
        let mut pending = pending_launches().lock().unwrap_or_else(|e| e.into_inner());
        for target in &item.targets {
            let key = target.path.canonicalize().unwrap_or_else(|_| target.path.clone());
            pending.remove(&key);
        }
    }
    let errors = thread::scope(|scope| {
        let workers: Vec<_> = item.targets.iter().map(|target| {
            scope.spawn(move || quit_target(target))
        }).collect();
        workers.into_iter().filter_map(|worker| match worker.join() {
            Ok(result) => result.err(),
            Err(_) => Some("An app quit worker failed.".into()),
        }).collect::<Vec<_>>()
    });
    if errors.is_empty() { Ok(()) } else { Err(errors.join("\n")) }
}

fn quit_target(target: &LaunchTarget) -> Result<(), String> {
    let mut errors = Vec::new();
    if !target.path.exists(){return Ok(());}
    if target.path.extension().and_then(|v|v.to_str()).map(|v|v.eq_ignore_ascii_case("app"))==Some(true) {
        let(id,_,exe)=app_info(&target.path);
        if !id.is_empty()&&!GENERIC_IDS.contains(&id.to_lowercase().as_str()) {
            let escaped=id.replace('\\',"\\\\").replace('"',"\\\"");
            // Address the application itself, not a System Events process object.
            // The running guard prevents Quit from launching an app that is closed.
            let script = format!(
                "with timeout of 3 seconds\n if application id \"{escaped}\" is running then\n  tell application id \"{escaped}\" to quit\n end if\nend timeout"
            );
            match Command::new("/usr/bin/osascript").args(["-e", &script]).output() {
                Ok(output) if output.status.success() => {
                    // A background bundle may not receive Apple Events even
                    // though its executable is still alive. Give normal Quit
                    // time to finish before falling back to an exact path.
                    if let Err(error) = terminate_exact(&exe, true) {
                        errors.push(format!("Cannot quit {}: {error}", target.path.display()));
                    }
                }
                Ok(output) => {
                    // Some applications report cancellation while completing Quit.
                    // Suppress the original error only after a positive exit check.
                    let original_error = String::from_utf8_lossy(&output.stderr);
                    let timed_out = original_error.contains("(-1712)");
                    let stopped = !timed_out && confirm_app_stopped(&escaped);
                    let exact = matching_pids(&exe);
                    let background = stopped && exact.as_ref().is_ok_and(|pids| !pids.is_empty());
                    if timed_out || (background && !original_error.contains("(-128)")) {
                        if let Err(error) = terminate_exact(&exe, false) {
                            errors.push(format!("Cannot quit {}: {error}", target.path.display()));
                        }
                    } else if !stopped || !exact.is_ok_and(|pids| pids.is_empty()) {
                        errors.push(format!(
                            "Cannot quit {}:\n{}",
                            target.path.display(),
                            String::from_utf8_lossy(&output.stderr).trim(),
                        ));
                    }
                }
                Err(error) => errors.push(format!(
                    "Cannot quit {}: {error}", target.path.display(),
                )),
            }
        } else if let Err(error) = terminate_exact(&exe, false) {
            errors.push(format!("Cannot quit {}: {error}", target.path.display()));
        }
    } else if let Err(error) = terminate_exact(&target.path, false) {
        errors.push(format!("Cannot quit {}: {error}", target.path.display()));
    }
    if errors.is_empty() { Ok(()) } else { Err(errors.join("\n")) }
}

/// Runs only after a failed Quit, on the existing action worker thread.
/// One verifier process allows two seconds for asynchronous shutdown; a failed
/// or unexpected response is never treated as proof that the app has stopped.
fn confirm_app_stopped(escaped_bundle_id: &str) -> bool {
    let script = format!(
        "repeat 8 times\n\
         delay 0.25\n\
         if not (application id \"{escaped_bundle_id}\" is running) then\n\
         return true\n\
         end if\n\
         end repeat\n\
         return false"
    );
    match Command::new("/usr/bin/nice")
        .args(["-n", "15", "/usr/bin/osascript", "-e", &script])
        .output()
    {
        Ok(output) => output.status.success()
            && String::from_utf8_lossy(&output.stdout).trim() == "true",
        Err(_) => false,
    }
}

fn process_path(pid: i32) -> Option<PathBuf> {
    let mut buffer = [0u8; 4096];
    let length = unsafe { libc::proc_pidpath(pid, buffer.as_mut_ptr().cast(), buffer.len() as u32) };
    if length <= 0 { return None; }
    let end = buffer.iter().position(|byte| *byte == 0)?;
    let path = PathBuf::from(OsStr::from_bytes(&buffer[..end]));
    Some(path.canonicalize().unwrap_or(path))
}

fn matching_pids(path: &Path) -> io::Result<Vec<i32>> {
    let target = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    let output = Command::new("/bin/ps").args(["-x", "-o", "pid="]).output()?;
    if !output.status.success() {
        return Err(io::Error::other("could not list processes"));
    }
    Ok(String::from_utf8_lossy(&output.stdout).split_whitespace()
        .filter_map(|value| value.parse::<i32>().ok())
        .filter(|&pid| pid > 1 && pid as u32 != std::process::id()
            && process_path(pid).as_ref() == Some(&target))
        .collect())
}

fn terminate_exact(path: &Path, allow_graceful_exit: bool) -> io::Result<()> {
    let target = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    let mut pids = matching_pids(&target)?;
    let still_matches = |pid: i32| process_path(pid).as_ref() == Some(&target);
    if allow_graceful_exit {
        for _ in 0..8 {
            if pids.is_empty() { return Ok(()); }
            thread::sleep(Duration::from_millis(250));
            pids.retain(|pid| still_matches(*pid));
        }
    }
    for &pid in &pids {
        if still_matches(pid) && unsafe { libc::kill(pid, libc::SIGTERM) } != 0 {
            let error = io::Error::last_os_error();
            if error.raw_os_error() != Some(libc::ESRCH) { return Err(error); }
        }
    }
    for _ in 0..8 {
        if !pids.iter().copied().any(still_matches) { return Ok(()); }
        thread::sleep(Duration::from_millis(250));
    }
    if pids.iter().copied().any(still_matches) {
        Err(io::Error::other("process is still running after SIGTERM"))
    } else {
        Ok(())
    }
}

/// Keep ownership of each child until its exit status has been collected.
/// Waiting is blocking in the OS, not polling, and never blocks the UI thread.
pub fn spawn_reaped(command: &mut Command) -> io::Result<()> {
    let mut child = command.spawn()?;
    thread::spawn(move || {
        loop {
            match child.wait() {
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                _ => break,
            }
        }
    });
    Ok(())
}
