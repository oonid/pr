use super::TestResult;

fn run_sh(cmd: &str) -> Result<std::process::Output, String> {
    std::process::Command::new("/bin/sh")
        .args(["-c", cmd])
        .output()
        .map_err(|e| format!("sh: {}", e))
}

pub(crate) struct GitHome(String);

fn real_home(var: &str, dir: &str) -> String {
    std::env::var(var).unwrap_or_else(|_| {
        let home = std::env::var("HOME").unwrap_or_else(|_| "/root".to_string());
        format!("{}/{}", home, dir)
    })
}

impl GitHome {
    pub(crate) fn new() -> Result<Self, String> {
        let dir = format!("/tmp/pit-git-home-{}", std::process::id());
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir(&dir).map_err(|e| format!("mkdir {}: {}", dir, e))?;
        let home = GitHome(dir);
        let out =
            home.run("mkdir -p \"$HOME/.config/git\" && touch \"$HOME/.config/git/config\" 2>&1")?;
        if !out.status.success() {
            return Err(format!(
                "mkdir git config: {:?}",
                std::str::from_utf8(&out.stdout).unwrap_or("")
            ));
        }
        Ok(home)
    }

    pub(crate) fn command(&self, cmd: &str) -> std::process::Command {
        let mut command = std::process::Command::new("/bin/sh");
        command
            .args(["-c", cmd])
            .env("CARGO_HOME", real_home("CARGO_HOME", ".cargo"))
            .env("RUSTUP_HOME", real_home("RUSTUP_HOME", ".rustup"))
            .env("HOME", &self.0)
            .env_remove("XDG_CONFIG_HOME")
            .env_remove("GIT_CONFIG_GLOBAL");
        command
    }

    fn run(&self, cmd: &str) -> Result<std::process::Output, String> {
        self.command(cmd).output().map_err(|e| format!("sh: {}", e))
    }
}

impl Drop for GitHome {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub fn probe() -> bool {
    std::path::Path::new("/usr/bin/git").exists()
}

pub fn test_git_init() -> TestResult {
    let _ = run_sh("rm -rf /root/pit-git 2>&1");
    run_sh("mkdir -p /root/pit-git 2>&1").map_err(|e| format!("mkdir: {}", e))?;
    let home = GitHome::new()?;
    let out = home.run("cd /root/pit-git && git init 2>&1")?;
    let ls = match run_sh("ls -la /root/pit-git/.git/ 2>&1") {
        Ok(o) => std::str::from_utf8(&o.stdout).unwrap_or("").to_string(),
        Err(e) => e,
    };
    let ls2 = match run_sh("ls -la /root/pit-git/.git/refs/ 2>&1") {
        Ok(o) => std::str::from_utf8(&o.stdout).unwrap_or("").to_string(),
        Err(e) => e,
    };
    let _ = run_sh("rm -rf /root/pit-git 2>&1");
    if out.status.success() {
        Ok(())
    } else {
        Err(format!(
            "git init: {:?}\n.git/: {:?}\n.git/refs/: {:?}",
            std::str::from_utf8(&out.stdout).unwrap_or(""),
            ls,
            ls2
        ))
    }
}

pub fn test_git_config() -> TestResult {
    let home = GitHome::new()?;
    let out = home.run("git config --global user.name test 2>&1")?;
    if out.status.success() {
        Ok(())
    } else {
        Err(format!(
            "git config: {:?}",
            std::str::from_utf8(&out.stdout).unwrap_or("")
        ))
    }
}

pub fn test_cargo_new_git() -> TestResult {
    let _ = std::fs::remove_dir_all("/tmp/pit-cargo-git");
    let home = GitHome::new()?;
    let out = home.run("cargo new /tmp/pit-cargo-git 2>&1")?;
    let _ = std::fs::remove_dir_all("/tmp/pit-cargo-git");
    if out.status.success() {
        Ok(())
    } else {
        Err(format!(
            "cargo new (vcs git): {:?}",
            std::str::from_utf8(&out.stdout).unwrap_or("")
        ))
    }
}
