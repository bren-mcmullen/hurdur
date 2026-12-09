use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::Command;

pub(crate) fn command_for_argv_in_dir(program: &str, args: &[String], cwd: &Path) -> Command {
    let program = program_for_cwd(program, cwd);
    let mut command = command_for_program(program.as_os_str());
    command.args(args).current_dir(cwd);
    command
}

pub(crate) fn program_for_cwd(program: &str, cwd: &Path) -> PathBuf {
    let path = Path::new(program);
    if path.is_relative() && program.contains('/') {
        let relative = path.strip_prefix(Path::new(".")).unwrap_or(path);
        cwd.join(relative)
    } else {
        path.to_path_buf()
    }
}

fn command_for_program(program: &OsStr) -> Command {
    crate::noninteractive_process::command(program)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_explicit_relative_program_against_working_directory() {
        let cwd = Path::new("plugin-root");

        assert_eq!(program_for_cwd("./bin/tool", cwd), cwd.join("bin/tool"));
        assert_eq!(program_for_cwd("tool", cwd), PathBuf::from("tool"));
    }
}
