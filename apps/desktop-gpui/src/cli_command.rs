use std::fs::{self, Metadata, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy)]
pub enum Action {
    Install,
    Remove,
    AddToPath,
}

pub struct Status {
    pub installed: bool,
    pub on_path: bool,
    pub conflict: Option<PathBuf>,
    pub path_setup: Option<(PathBuf, bool)>,
}

pub struct CliCommand {
    target: PathBuf,
    link: PathBuf,
    path: Vec<PathBuf>,
    startup: Option<(PathBuf, &'static str)>,
}

impl CliCommand {
    pub fn discover() -> Option<Self> {
        if !cfg!(target_os = "macos") || cfg!(test) {
            return None;
        }
        let exe = std::env::current_exe().ok()?.canonicalize().ok()?;
        let macos = exe.parent()?;
        let contents = macos.parent()?;
        if macos.file_name()? != "MacOS"
            || contents.file_name()? != "Contents"
            || contents.parent()?.extension()? != "app"
        {
            return None;
        }
        let home = std::env::home_dir()?.canonicalize().ok()?;
        let target = contents.join("Resources/cli/t3");
        if !Self::usable(&target) {
            return None;
        }
        let startup = match std::env::var_os("SHELL")
            .as_deref()
            .and_then(|shell| Path::new(shell).file_name())
            .and_then(|name| name.to_str())
        {
            Some("zsh") => config_dir("ZDOTDIR", &home)
                .map(|dir| (dir.join(".zshrc"), "export PATH=\"$PATH:$HOME/.local/bin\"")),
            Some("fish") => config_dir("XDG_CONFIG_HOME", &home.join(".config")).map(|dir| {
                (
                    dir.join("fish/config.fish"),
                    "fish_add_path --append --path \"$HOME/.local/bin\"",
                )
            }),
            _ => None,
        };
        Some(Self {
            target,
            link: home.join(".local/bin/t3"),
            path: std::env::var_os("PATH")
                .map(|path| {
                    std::env::split_paths(&path)
                        .filter(|dir| dir.is_absolute())
                        .collect()
                })
                .unwrap_or_default(),
            startup,
        })
    }

    fn usable(target: &Path) -> bool {
        executable(target)
            && fs::symlink_metadata(target).is_ok_and(|meta| meta.is_file())
            && target.parent().is_some_and(|root| {
                root.join("client/index.html").is_file()
                    && root.join("resource-monitor").is_dir()
                    && root.join("node_modules").is_dir()
            })
    }

    pub fn link(&self) -> &Path {
        &self.link
    }

    fn owns_link(&self) -> bool {
        fs::read_link(&self.link).is_ok_and(|target| target == self.target)
    }

    fn first_on_path(&self) -> Option<PathBuf> {
        self.path
            .iter()
            .map(|dir| dir.join("t3"))
            .find(|path| executable(path))
    }

    pub fn status(&self) -> Status {
        let installed = self.owns_link();
        let first = self.first_on_path();
        let on_path = installed
            && first.as_ref().is_some_and(|path| {
                fs::canonicalize(path).is_ok_and(|target| target == self.target)
            });
        let conflict = first.filter(|_| !on_path).or_else(|| {
            (!installed && !matches!(fs::symlink_metadata(&self.link), Err(e) if e.kind() == io::ErrorKind::NotFound))
                .then(|| self.link.clone())
        });
        let path_setup = if installed && !on_path && conflict.is_none() {
            self.startup.as_ref().map(|(path, line)| {
                let added = open_startup(path, false)
                    .and_then(|mut file| {
                        let mut content = String::new();
                        file.read_to_string(&mut content)?;
                        Ok(has_line(&content, line))
                    })
                    .unwrap_or(false);
                (path.clone(), added)
            })
        } else {
            None
        };
        Status {
            installed,
            on_path,
            conflict,
            path_setup,
        }
    }

    pub fn run(&self, action: Action) -> io::Result<()> {
        let directory = self.link.parent().unwrap();
        check_directory(directory)?;
        if matches!(action, Action::Remove) {
            return self.remove_link(directory);
        }

        if !Self::usable(&self.target) {
            return Err(io::Error::other(
                "The bundled t3 runtime is missing or incomplete.",
            ));
        }
        let status = self.status();
        if let Some(path) = status.conflict {
            return Err(io::Error::other(format!(
                "Another t3 is present at {}.",
                path.display()
            )));
        }
        match action {
            Action::Install => {
                if !status.installed {
                    fs::create_dir_all(directory)?;
                    check_directory(directory)?;
                    if !Self::usable(&self.target) {
                        return Err(io::Error::other("The bundled t3 runtime has changed."));
                    }
                    symlink(&self.target, &self.link)?;
                }
            }
            Action::AddToPath => {
                let Some((path, line)) = &self.startup else {
                    return Err(io::Error::other(
                        "This shell's PATH must be configured manually.",
                    ));
                };
                if !status.installed {
                    return Err(io::Error::other("Install the t3 command first."));
                }
                if !status.on_path {
                    if !self.owns_link() || self.first_on_path().is_some() {
                        return Err(io::Error::other(
                            "The installed t3 command or PATH has changed.",
                        ));
                    }
                    let directory = path.parent().unwrap();
                    check_directory(directory)?;
                    fs::create_dir_all(directory)?;
                    check_directory(directory)?;
                    let mut file = open_startup(path, true)?;
                    // Serialize app instances sharing the same startup file.
                    use std::os::fd::AsRawFd;
                    if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX) } != 0 {
                        return Err(io::Error::last_os_error());
                    }
                    let mut content = String::new();
                    file.read_to_string(&mut content)?;
                    if !self.owns_link() || !Self::usable(&self.target) {
                        return Err(io::Error::other("The installed t3 command has changed."));
                    }
                    if !has_line(&content, line) {
                        check_directory(directory)?;
                        let metadata = file.metadata()?;
                        if metadata.nlink() != 1
                            || !same_file(&metadata, &fs::symlink_metadata(path)?)
                        {
                            return Err(io::Error::other("The shell startup file has changed."));
                        }
                        file.write_all(format!("\n{line}\n").as_bytes())?;
                    }
                }
            }
            Action::Remove => unreachable!(),
        }
        Ok(())
    }

    fn remove_link(&self, directory: &Path) -> io::Result<()> {
        let changed = || io::Error::other("The installed t3 link has changed.");
        if !self.owns_link() {
            return Err(changed());
        }
        let id = getrandom::u64().map_err(io::Error::other)?;
        let recovery = directory.join(format!(".t3-remove-{id:016x}"));
        use std::os::unix::fs::DirBuilderExt;
        fs::DirBuilder::new().mode(0o700).create(&recovery)?;
        let moved = recovery.join("t3");
        let result = (|| {
            check_directory(directory)?;
            fs::rename(&self.link, &moved)?;
            if fs::read_link(&moved).is_ok_and(|target| target == self.target) {
                return fs::remove_file(&moved);
            }
            // A replacement can win the race with the rename. Put it back without
            // overwriting anything that has since appeared at the install path.
            if restore_without_overwrite(&moved, &self.link).is_ok() {
                return Err(changed());
            }
            Err(io::Error::other(format!(
                "The t3 command changed. Its previous entry was preserved at {}.",
                moved.display()
            )))
        })();
        let _ = fs::remove_dir(recovery);
        result
    }
}

#[cfg(target_os = "macos")]
fn restore_without_overwrite(source: &Path, destination: &Path) -> io::Result<()> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;

    let source = CString::new(source.as_os_str().as_bytes())?;
    let destination = CString::new(destination.as_os_str().as_bytes())?;
    // SAFETY: both C strings remain valid for the call. The exclusive rename preserves an
    // entry a different process has since placed at the destination.
    if unsafe { libc::renamex_np(source.as_ptr(), destination.as_ptr(), libc::RENAME_EXCL) } == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

#[cfg(not(target_os = "macos"))]
fn restore_without_overwrite(source: &Path, destination: &Path) -> io::Result<()> {
    fs::hard_link(source, destination)?;
    fs::remove_file(source)
}

fn check_directory(directory: &Path) -> io::Result<()> {
    for ancestor in directory.ancestors() {
        match fs::symlink_metadata(ancestor) {
            Ok(metadata) if metadata.is_dir() && ancestor.canonicalize()? == ancestor => {
                return Ok(());
            }
            Ok(_) => return Err(io::Error::other("The directory has been redirected.")),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
    }
    Err(io::Error::other("No existing parent directory."))
}

fn config_dir(name: &str, fallback: &Path) -> Option<PathBuf> {
    match std::env::var_os(name).filter(|value| !value.is_empty()) {
        Some(value) => {
            let path = PathBuf::from(value);
            path.is_absolute().then_some(path)
        }
        None => Some(fallback.into()),
    }
}

fn executable(path: &Path) -> bool {
    fs::metadata(path).is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
}

fn open_startup(path: &Path, append: bool) -> io::Result<fs::File> {
    let file = OpenOptions::new()
        .read(true)
        .append(append)
        .create(append)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    let metadata = file.metadata()?;
    if !metadata.is_file() || metadata.nlink() != 1 {
        return Err(io::Error::other(
            "The shell startup path must be an unshared regular file.",
        ));
    }
    Ok(file)
}

fn same_file(open: &Metadata, current: &Metadata) -> bool {
    open.dev() == current.dev() && open.ino() == current.ino()
}

fn has_line(content: &str, line: &str) -> bool {
    content.lines().any(|existing| existing.trim() == line)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    struct Fixture(PathBuf);

    impl Fixture {
        fn new() -> Self {
            let root = std::env::temp_dir().canonicalize().unwrap();
            let unique = getrandom::u64().unwrap();
            let root = root.join(format!("gpui cli '{unique}"));
            fs::create_dir(&root).unwrap();
            Self(root)
        }

        fn command(&self) -> CliCommand {
            let runtime = self.0.join("Example.app/Contents/Resources/cli");
            fs::create_dir_all(runtime.join("client")).unwrap();
            fs::write(runtime.join("client/index.html"), "").unwrap();
            fs::create_dir(runtime.join("resource-monitor")).unwrap();
            fs::create_dir(runtime.join("node_modules")).unwrap();
            let target = runtime.join("t3");
            fs::write(&target, "#!/bin/sh\nprintf '%s\\n' \"$@\"\nexit 7\n").unwrap();
            fs::set_permissions(&target, fs::Permissions::from_mode(0o755)).unwrap();
            CliCommand {
                target,
                link: self.0.join(".local/bin/t3"),
                path: vec![],
                startup: Some((
                    self.0.join(".zshrc"),
                    "export PATH=\"$PATH:$HOME/.local/bin\"",
                )),
            }
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn installs_runs_and_removes_with_idempotent_path_setup() {
        let fixture = Fixture::new();
        let mut cli = fixture.command();
        let (startup, line) = cli.startup.clone().unwrap();
        fs::write(&startup, "existing content without a newline").unwrap();
        cli.run(Action::Install).unwrap();
        assert!(cli.status().installed);
        let output = Command::new(cli.link())
            .args(["two words", "$literal"])
            .output()
            .unwrap();
        assert_eq!(output.stdout, b"two words\n$literal\n");
        assert_eq!(output.status.code(), Some(7));
        cli.run(Action::AddToPath).unwrap();
        cli.run(Action::AddToPath).unwrap();
        assert_eq!(
            fs::read_to_string(&startup).unwrap(),
            format!("existing content without a newline\n{line}\n")
        );
        assert_eq!(cli.status().path_setup, Some((startup.clone(), true)));
        cli.path.push(cli.link().parent().unwrap().to_owned());
        assert!(cli.status().on_path);
        cli.run(Action::Remove).unwrap();
        assert!(!cli.link().exists());
        assert!(fs::read_to_string(startup).unwrap().contains(line));
    }

    #[test]
    fn preserves_conflicting_commands_and_refuses_stale_actions() {
        let fixture = Fixture::new();
        let cli = fixture.command();
        fs::create_dir_all(cli.link().parent().unwrap()).unwrap();
        fs::write(cli.link(), "another command").unwrap();
        assert!(cli.run(Action::Install).is_err());
        assert!(cli.run(Action::Remove).is_err());
        assert_eq!(fs::read_to_string(cli.link()).unwrap(), "another command");

        fs::remove_file(cli.link()).unwrap();
        symlink("missing", cli.link()).unwrap();
        assert!(cli.run(Action::Install).is_err());
        assert!(cli.run(Action::Remove).is_err());
        assert_eq!(fs::read_link(cli.link()).unwrap(), Path::new("missing"));

        fs::remove_file(cli.link()).unwrap();
        cli.run(Action::Install).unwrap();
        fs::remove_file(&cli.target).unwrap();
        assert!(cli.run(Action::AddToPath).is_err());
        assert!(!cli.startup.as_ref().unwrap().0.exists());
        cli.run(Action::Remove).unwrap();
    }

    #[test]
    fn refuses_to_follow_shell_startup_symlinks() {
        let fixture = Fixture::new();
        let cli = fixture.command();
        let other = fixture.0.join("other");
        fs::write(&other, "existing settings\n").unwrap();
        symlink(&other, &cli.startup.as_ref().unwrap().0).unwrap();
        cli.run(Action::Install).unwrap();
        assert!(cli.run(Action::AddToPath).is_err());
        assert_eq!(fs::read_to_string(other).unwrap(), "existing settings\n");
    }

    #[test]
    fn refuses_redirected_directories_and_preserves_replaced_links() {
        let fixture = Fixture::new();
        let mut cli = fixture.command();
        let other = fixture.0.join("other");
        let redirected = fixture.0.join("redirected");
        fs::create_dir(&other).unwrap();
        symlink(&other, &redirected).unwrap();
        let (path, _) = cli.startup.as_mut().unwrap();
        *path = redirected.join("nested/.zshrc");
        cli.run(Action::Install).unwrap();
        assert!(cli.run(Action::AddToPath).is_err());
        assert!(!other.join("nested").exists());

        let moved = fixture.0.join("moved");
        let replacement = fixture.0.join("replacement");
        symlink(&other, &moved).unwrap();
        fs::write(&replacement, "existing command").unwrap();
        assert!(restore_without_overwrite(&moved, &replacement).is_err());
        assert_eq!(fs::read_link(&moved).unwrap(), other);
        assert_eq!(
            fs::read_to_string(&replacement).unwrap(),
            "existing command"
        );
        fs::remove_file(&replacement).unwrap();
        restore_without_overwrite(&moved, &replacement).unwrap();
        assert_eq!(fs::read_link(replacement).unwrap(), other);
        assert!(!moved.is_symlink());
    }
}
