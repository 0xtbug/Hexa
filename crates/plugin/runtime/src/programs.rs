//! Programs on this PC a plugin may run: the manifest's `programs` list,
//! what a call asks for, and finding the program's file.

use std::path::{Path, PathBuf};

/// Programs one plugin may have running at once.
pub const PROGRAMS_MAX: usize = 8;
/// Most bytes one `run` or `write` hands to a program.
pub const PROGRAM_INPUT_MAX: usize = 1024 * 1024;
/// Kept of each output stream of `run`.
pub const PROGRAM_OUTPUT_MAX: usize = 1024 * 1024;
pub const PROGRAM_TIMEOUT_MAX_MS: u32 = 10 * 60 * 1000;
const ARGS_MAX: usize = 32 * 1024;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProgramCommand {
    /// A name from the manifest's list.
    pub program: String,
    pub args: Vec<String>,
    pub cwd: Option<String>,
    pub env: Vec<(String, String)>,
}

/// Whether `name` can be on the manifest's list: a plain file name without
/// a folder or an ending such as `.exe`.
pub fn valid_program_name(name: &str) -> bool {
    let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '+');
    let ending = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase());
    (1..=64).contains(&name.len())
        && name.chars().all(plain)
        && name.starts_with(|c: char| c.is_ascii_alphanumeric())
        && !name.ends_with('.')
        && !matches!(
            ending.as_deref(),
            Some("exe" | "cmd" | "bat" | "com" | "ps1")
        )
}

/// Checks a command against the manifest's list `programs`.
pub fn check_program(command: &ProgramCommand, programs: &[String]) -> Result<(), String> {
    if !programs.contains(&command.program) {
        return Err(format!(
            "{:?} is not in the programs list of plugin.toml",
            command.program
        ));
    }
    let env = command.env.iter().flat_map(|(name, value)| [name, value]);
    let texts = || command.args.iter().chain(env.clone()).chain(&command.cwd);
    if texts().any(|t| t.contains('\0')) {
        return Err("arguments can't hold a NUL character".into());
    }
    if texts().map(String::len).sum::<usize>() > ARGS_MAX {
        return Err("arguments and environment are at most 32 KB in all".into());
    }
    if command
        .env
        .iter()
        .any(|(n, _)| n.is_empty() || n.contains('='))
    {
        return Err("environment names can't be empty or hold \"=\"".into());
    }
    if let Some(cwd) = &command.cwd
        && !Path::new(cwd).is_absolute()
    {
        return Err("cwd is a full path".into());
    }
    Ok(())
}

/// The endings a program's file may have here, best first.
fn endings() -> &'static [&'static str] {
    if cfg!(windows) {
        &["exe", "com", "cmd", "bat"]
    } else {
        &[""]
    }
}

fn runnable(file: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(file) else {
        return false;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        meta.is_file() && meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    meta.is_file()
}

/// Finds `program` in the folders of `path` (the PATH variable). Relative
/// folders are skipped, so where Hexa was started from never decides what
/// runs.
pub fn find_program(program: &str, path: &std::ffi::OsStr) -> Option<PathBuf> {
    std::env::split_paths(path)
        .filter(|dir| dir.is_absolute())
        .flat_map(|dir| {
            endings().iter().map(move |ending| {
                if ending.is_empty() {
                    dir.join(program)
                } else {
                    dir.join(format!("{program}.{ending}"))
                }
            })
        })
        .find(|file| runnable(file))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_plain() {
        for ok in ["git", "docker-compose", "python3.12", "g++"] {
            assert!(valid_program_name(ok), "{ok}");
        }
        for bad in [
            "", "../git", "a/b", "C:\\x", "git.exe", "run.BAT", "-x", "a b", "x.",
        ] {
            assert!(!valid_program_name(bad), "{bad:?}");
        }
    }

    #[test]
    fn commands_are_checked() {
        let list = ["git".to_string()];
        let git = ProgramCommand {
            program: "git".into(),
            args: vec!["status".into()],
            ..Default::default()
        };
        assert!(check_program(&git, &list).is_ok());
        let bad = |c: ProgramCommand| check_program(&c, &list).is_err();
        assert!(bad(ProgramCommand {
            program: "rm".into(),
            ..git.clone()
        }));
        assert!(bad(ProgramCommand {
            args: vec!["a\0b".into()],
            ..git.clone()
        }));
        assert!(bad(ProgramCommand {
            args: vec!["x".repeat(40_000)],
            ..git.clone()
        }));
        assert!(bad(ProgramCommand {
            cwd: Some("here".into()),
            ..git.clone()
        }));
        assert!(bad(ProgramCommand {
            env: vec![("A=B".into(), "c".into())],
            ..git
        }));
    }

    #[test]
    fn programs_are_found_on_path_only() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir
            .path()
            .join(if cfg!(windows) { "tool.exe" } else { "tool" });
        std::fs::write(&file, "").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let path = std::env::join_paths([Path::new("."), dir.path()]).unwrap();
        assert_eq!(find_program("tool", &path), Some(file));
        assert_eq!(find_program("other", &path), None);
        assert_eq!(find_program("tool", std::ffi::OsStr::new(".")), None);
    }
}
