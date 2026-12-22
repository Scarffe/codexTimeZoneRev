//! Only a Store Codex operation needs the packaged runner. The UI stays a
//! regular desktop process. No settings or executable paths go on the CLI.
use super::{data_directory, execute_here, process, settings, target, Runtime};
use serde_json::Value;
use std::{
    env, fs,
    os::windows::process::CommandExt,
    path::Path,
    process::{Command, Stdio},
};

const PREFIX: &str = "--codex-operation=";

pub(super) fn is_operation(command: &str) -> bool {
    matches!(command, "launch" | "check_launch" | "repair_launch")
}

pub(super) fn is_runner() -> bool {
    // A DLL caller such as a test harness must never re-execute itself.
    env::current_exe().is_ok_and(|exe| {
        exe.file_name()
            .is_some_and(|name| name.eq_ignore_ascii_case("codex_timezone.exe"))
    })
}

pub(super) fn run(dir: &Path, command: &str, payload: Value) -> Result<Value, String> {
    let root = dir.join("context-bootstrap");
    fs::create_dir_all(&root).map_err(|e| e.to_string())?;
    let job = tempfile::Builder::new()
        .prefix("op-")
        .rand_bytes(32)
        .tempdir_in(root)
        .map_err(|e| e.to_string())?;
    let id = job.path().file_name().unwrap().to_string_lossy();
    let request = serde_json::to_vec(&(command, payload)).map_err(|e| e.to_string())?;
    fs::write(job.path().join("request.json"), request).map_err(|e| e.to_string())?;
    let status = Command::new(env::current_exe().map_err(|e| e.to_string())?)
        .arg(format!("{PREFIX}{id}"))
        .creation_flags(0x08000000)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|e| format!("无法启动 Codex 包身份引导：{e}"))?;
    if !status.success() {
        return Err(format!(
            "Codex 包身份交接失败，请检查 {}。",
            dir.join("context.log").display()
        ));
    }
    let response = fs::read(job.path().join("response.json")).map_err(|e| e.to_string())?;
    serde_json::from_slice(&response).map_err(|e| e.to_string())?
}

fn valid_id(id: &str) -> bool {
    id.strip_prefix("op-")
        .is_some_and(|s| s.len() == 32 && s.bytes().all(|b| b.is_ascii_alphanumeric()))
}

fn perform() -> Result<(), String> {
    let id = env::args_os()
        .filter_map(|s| s.to_str()?.strip_prefix(PREFIX).map(str::to_owned))
        .find(|s| valid_id(s))
        .ok_or("无效的 Codex 请求编号")?;
    let dir = data_directory()?;
    let job = dir.join("context-bootstrap").join(id);
    let request = job.join("request.json");
    let bytes = fs::read(&request).map_err(|e| e.to_string())?;
    fs::remove_file(request).map_err(|e| e.to_string())?;
    let (command, payload): (String, Value) =
        serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
    let result = (|| -> Result<Value, String> {
        if !is_operation(&command) || process::unpackaged_host() {
            return Err("拒绝无效的 Codex 包操作。".into());
        }
        let _runtime = Runtime::new()?;
        let s = settings(&payload, &dir)?;
        if target::for_launch(&s.executable)?.package.is_none() {
            return Err("Codex 客户端已变更，请重新选择。".into());
        }
        execute_here(dir, &command, payload)
    })();
    let response = serde_json::to_vec(&result).map_err(|e| e.to_string())?;
    fs::write(job.join("response.json"), response).map_err(|e| e.to_string())
}

// The runner validates the actual package and handoff token before this call.
#[no_mangle]
pub extern "C" fn launcher_run_codex_operation() -> i32 {
    if matches!(std::panic::catch_unwind(perform), Ok(Ok(()))) {
        0
    } else {
        1
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_codex_operations_can_enter_the_package() {
        for allowed in ["check_launch", "launch", "repair_launch"] {
            assert!(is_operation(allowed));
        }
        for excluded in ["launch_antigravity", "save", "bootstrap", "discover", ""] {
            assert!(!is_operation(excluded));
        }
        assert!(valid_id("op-0123456789abcdef0123456789ABCDEF"));
        assert!(!valid_id("op-../0123456789abcdef0123456789ABC"));
        assert!(!valid_id("op-"));
    }
}
