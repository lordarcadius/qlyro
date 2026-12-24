//! A name for the program of a process that stays the same after a restart or an update.

use std::ffi::OsStr;
use std::fs;
use std::path::Path;

/// Programs that run a script or another program, which tells the apps apart.
const RUNNERS: [&str; 9] = [
    "python", "perl", "ruby", "node", "gjs", "java", "bash", "dash", "electron",
];
/// Options of `java` whose value comes as the next argument.
const WITH_VALUE: [&str; 5] = ["-cp", "-classpath", "--class-path", "-p", "--module-path"];
/// An AppImage runs from a new folder each time: `.mount_`, a part of its name, and this many random characters.
const MOUNT_RANDOM: usize = 6;

/// Returns `None` when the process is gone.
pub fn program_of(pid: u32) -> Option<String> {
    let process = Path::new("/proc").join(pid.to_string());
    let read = |name: &str| fs::read(process.join(name)).unwrap_or_default();
    if let Some(app) = flatpak_app(&String::from_utf8_lossy(&read("cgroup"))) {
        return Some(app);
    }
    let program = match fs::read_link(process.join("exe")) {
        Ok(path) => name_of(&path.to_string_lossy(), || arguments(&read("cmdline"))),
        // A process that protects itself hides the path of its program, but not how it was started.
        Err(_) => arguments(&read("cmdline"))
            .first()
            .and_then(|start| Path::new(start).file_name())
            .map_or_else(
                || String::from_utf8_lossy(&read("comm")).trim_end().into(),
                |name| name.to_string_lossy().into(),
            ),
    };
    let program = program.replace(char::is_control, " ");
    (!program.is_empty()).then_some(program)
}

fn arguments(cmdline: &[u8]) -> Vec<String> {
    cmdline
        .split(|byte| *byte == 0)
        .filter(|argument| !argument.is_empty())
        .map(|argument| String::from_utf8_lossy(argument).into())
        .collect()
}

fn flatpak_app(cgroup: &str) -> Option<String> {
    let (_, scope) = cgroup.split_once("/app-flatpak-")?;
    let (app, _) = scope.split_once(".scope")?.0.rsplit_once('-')?;
    Some(format!("flatpak {app}"))
}

fn name_of(path: &str, arguments: impl Fn() -> Vec<String>) -> String {
    let path = path.strip_suffix(" (deleted)").unwrap_or(path);
    let mut parts: Vec<&str> = path.split('/').collect();
    if let ["", "snap", _, _, ..] = parts[..] {
        parts.remove(3);
    }
    for part in &mut parts {
        if part.starts_with(".mount_") {
            let end = part.len().saturating_sub(MOUNT_RANDOM);
            *part = part.get(..end).unwrap_or(part);
        }
    }
    let program = parts.join("/");
    let file = parts.last().unwrap_or(&"");
    let is_runner = RUNNERS.iter().any(|runner| {
        let version = file.strip_prefix(runner);
        version.is_some_and(|v| v.chars().all(|c| c.is_ascii_digit() || c == '.'))
    });
    if !is_runner {
        return program;
    }
    match script(&arguments()) {
        Some(script) => format!("{program} {script}"),
        None => program,
    }
}

/// The first argument that is not an option.
fn script(arguments: &[String]) -> Option<String> {
    let mut rest = arguments.iter().skip(1);
    while let Some(argument) = rest.next() {
        if WITH_VALUE.contains(&argument.as_str()) {
            rest.next();
        } else if !argument.starts_with('-') {
            return Some(argument.clone());
        }
    }
    None
}

/// The last part of the program's name, for people.
pub fn short_name(program: &str) -> String {
    let last = program.rsplit(' ').next().unwrap_or(program);
    let file = Path::new(last).file_name().and_then(OsStr::to_str);
    file.unwrap_or(last).into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::{Command, Stdio};

    fn name(path: &str, line: &str) -> String {
        name_of(path, || line.split(' ').map(Into::into).collect())
    }

    #[test]
    fn a_name_survives_updates_and_restarts() {
        assert_eq!(name("/usr/bin/gedit", "gedit a.txt"), "/usr/bin/gedit");
        assert_eq!(name("/opt/App/app (deleted)", "app"), "/opt/App/app");
        let snap = "/snap/firefox/usr/lib/firefox/firefox";
        assert_eq!(name("/snap/firefox/5437/usr/lib/firefox/firefox", ""), snap);
        let image = "/tmp/.mount_KeePas/usr/bin/keepassxc";
        assert_eq!(
            name("/tmp/.mount_KeePasAb12Cd/usr/bin/keepassxc", ""),
            image
        );
    }

    #[test]
    fn a_script_is_not_its_interpreter() {
        let line = "python3 -u /opt/app/main.py --flag";
        let program = "/usr/bin/python3.10 /opt/app/main.py";
        assert_eq!(name("/usr/bin/python3.10", line), program);
        assert_eq!(
            name("/usr/bin/python3.10", "python3"),
            "/usr/bin/python3.10"
        );
        assert_eq!(name("/opt/dashlane", "dashlane a.txt"), "/opt/dashlane");
        let line = "java -Xmx1g -cp /a.jar:/b.jar com.example.Main file";
        assert_eq!(
            name("/jvm/bin/java", line),
            "/jvm/bin/java com.example.Main"
        );
        let line = "java -jar /opt/app.jar";
        assert_eq!(name("/jvm/bin/java", line), "/jvm/bin/java /opt/app.jar");
        assert_eq!(short_name("/jvm/bin/java /opt/app.jar"), "app.jar");
        assert_eq!(short_name("/usr/bin/gedit"), "gedit");
    }

    #[test]
    fn a_flatpak_is_known_by_its_id() {
        let scope = "0::/user.slice/app.slice/app-flatpak-app.devsuite.Ptyxis-4242.scope\n";
        let app = "flatpak app.devsuite.Ptyxis";
        assert_eq!(flatpak_app(scope).as_deref(), Some(app));
        assert_eq!(flatpak_app("0::/user.slice/app-gnome-gedit-1.scope"), None);
    }

    #[test]
    fn reads_a_running_process_and_a_missing_one() {
        let own = std::env::current_exe().unwrap();
        assert_eq!(
            program_of(std::process::id()).unwrap(),
            own.to_str().unwrap()
        );
        assert_eq!(program_of(u32::MAX), None);
    }

    #[test]
    fn names_a_process_that_protects_itself() {
        let protect = "import ctypes, time; ctypes.CDLL(None).prctl(4, 0, 0, 0, 0); print('ready', flush=True); time.sleep(9)";
        let mut process = Command::new("/usr/bin/python3")
            .args(["-c", protect])
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut ready = [0; 5];
        std::io::Read::read_exact(process.stdout.as_mut().unwrap(), &mut ready).unwrap();
        let hidden = fs::read_link(format!("/proc/{}/exe", process.id())).is_err();
        let name = program_of(process.id());
        process.kill().unwrap();
        process.wait().unwrap();
        assert!(hidden);
        assert_eq!(name.as_deref(), Some("python3"));
    }
}
