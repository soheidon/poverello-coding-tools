use std::path::{Component, Path, PathBuf};

pub(crate) fn install(config: &tauri::utils::config::Config) {
    use std::panic;

    let profile_dir = resolve_webview2_data_directory(config);
    let previous_hook = panic::take_hook();
    panic::set_hook(Box::new(move |panic_info| {
        let panic_text = panic_info.to_string();
        if is_webview2_profile_busy(&panic_text) {
            let diagnostic = webview2_profile_busy_diagnostic(&profile_dir);
            eprintln!("{diagnostic}");
            show_startup_error_dialog(&diagnostic);
        }
        previous_hook(panic_info);
    }));
}

fn resolve_webview2_data_directory(
    config: &tauri::utils::config::Config,
) -> Result<PathBuf, String> {
    let local_app_data = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .ok_or_else(|| "LOCALAPPDATA is not set".to_owned())?;
    let window = config
        .app
        .windows
        .iter()
        .find(|window| window.label == "main")
        .or_else(|| config.app.windows.first())
        .ok_or_else(|| "Tauri configuration has no application window".to_owned())?;

    resolve_webview2_data_directory_from_parts(
        &local_app_data,
        &config.identifier,
        &window.label,
        window.data_directory.as_deref(),
    )
}

fn resolve_webview2_data_directory_from_parts(
    local_app_data: &Path,
    identifier: &str,
    window_label: &str,
    data_directory: Option<&Path>,
) -> Result<PathBuf, String> {
    if let Some(data_directory) = data_directory {
        let is_safe_relative = data_directory.is_relative()
            && data_directory
                .components()
                .all(|component| matches!(component, Component::Normal(_)));
        if !is_safe_relative {
            return Err(format!(
                "Tauri dataDirectory is not a safe relative path: {}",
                data_directory.display()
            ));
        }
        // Tauri 2.12 resolves WindowConfig.dataDirectory relative to
        // dirs::data_local_dir(), then the window label.
        return Ok(local_app_data
            .join(window_label)
            .join(data_directory)
            .join("EBWebView"));
    }

    // Tauri passes local_data_dir/<identifier> to Wry. WebView2's process
    // command line exposes the actual profile directory with its EBWebView
    // child directory, which is what this diagnostic must match.
    Ok(local_app_data.join(identifier).join("EBWebView"))
}

fn is_webview2_profile_busy(panic_text: &str) -> bool {
    let lower = panic_text.to_ascii_lowercase();
    lower.contains("failed to create webview")
        && (lower.contains("0x800700aa") || lower.contains("800700aa"))
}

fn webview2_profile_busy_diagnostic(profile_dir: &Result<PathBuf, String>) -> String {
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    const POWERSHELL_DIAGNOSTIC: &str = r#"
$ErrorActionPreference = 'Stop'
$profile = [IO.Path]::GetFullPath($env:POVERELLO_WEBVIEW_DATA_DIR).TrimEnd('\')
$processes = @(Get-CimInstance Win32_Process)
$byId = @{}
foreach ($process in $processes) { $byId[[string]$process.ProcessId] = $process }
$matches = @($processes | Where-Object {
  $_.Name -ieq 'msedgewebview2.exe' -and $_.CommandLine -and
  $_.CommandLine.IndexOf($profile, [StringComparison]::OrdinalIgnoreCase) -ge 0
} | Select-Object -First 12 | ForEach-Object {
  $parent = $byId[[string]$_.ParentProcessId]
  [pscustomobject]@{
    webViewPid = [int]$_.ProcessId
    parentPid = [int]$_.ParentProcessId
    parentName = if ($parent) { [string]$parent.Name } else { 'unknown' }
  }
})
ConvertTo-Json -InputObject $matches -Compress
"#;

    let profile_dir = match profile_dir {
        Ok(path) => path,
        Err(error) => {
            return format!(
                "ERROR: WebView2 のユーザーデータ領域を特定できません: {error}\nHRESULT: 0x800700AA（リソース使用中）"
            );
        }
    };

    let query = Command::new("powershell.exe")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            POWERSHELL_DIAGNOSTIC,
        ])
        .env("POVERELLO_WEBVIEW_DATA_DIR", profile_dir)
        .creation_flags(CREATE_NO_WINDOW)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .and_then(|mut child| {
            let deadline = Instant::now() + Duration::from_secs(5);
            loop {
                match child.try_wait() {
                    Ok(Some(_)) => return child.wait_with_output(),
                    Ok(None) if Instant::now() < deadline => {
                        std::thread::sleep(Duration::from_millis(100));
                    }
                    Ok(None) => {
                        let _ = child.kill();
                        let _ = child.wait();
                        return Err(std::io::Error::new(
                            std::io::ErrorKind::TimedOut,
                            "process lookup exceeded 5 seconds",
                        ));
                    }
                    Err(error) => {
                        let _ = child.kill();
                        let _ = child.wait();
                        return Err(error);
                    }
                }
            }
        });

    let mut message = format!(
        "ERROR: WebView2 の起動に失敗しました。別プロセスが同じデータ領域を使用している可能性があります。\nHRESULT: 0x800700AA（リソース使用中）\nWebView2 データ領域: {}\n\n",
        profile_dir.display()
    );

    match query {
        Ok(output) if output.status.success() => {
            match serde_json::from_slice::<Vec<WebView2ProfileProcess>>(&output.stdout) {
                Ok(processes) if !processes.is_empty() => {
                    message.push_str(
                        "同じデータ領域をコマンドラインに含む WebView2 プロセス（競合候補）:\n",
                    );
                    for process in processes {
                        message.push_str(&format!(
                            "- 親プロセス: {} (PID {}) / WebView2 PID {}\n",
                            process.parent_name, process.parent_pid, process.webview_pid
                        ));
                    }
                    message.push_str("\n該当プロセスを確認し、必要ならアプリを通常終了してから再起動してください。プロセスは自動終了していません。");
                }
                Ok(_) => message.push_str(
                    "一致する WebView2 プロセスは見つかりませんでした。コマンドラインにデータ領域を表示しないプロセス、または別のリソースが原因の可能性があります。プロセスは自動終了していません。",
                ),
                Err(error) => message.push_str(&format!(
                    "プロセス情報を解析できませんでした: {error}\nプロセスは自動終了していません。"
                )),
            }
        }
        Ok(output) => message.push_str(&format!(
            "プロセス照合に失敗しました（PowerShell exit code: {}）。\n{}\nプロセスは自動終了していません。",
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        )),
        Err(error) => message.push_str(&format!(
            "プロセス照合を実行できませんでした: {error}\nプロセスは自動終了していません。"
        )),
    }

    message
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct WebView2ProfileProcess {
    webview_pid: u32,
    parent_pid: u32,
    parent_name: String,
}

fn show_startup_error_dialog(message: &str) {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_OK};

    let title: Vec<u16> = std::ffi::OsStr::new("Poverello 起動エラー")
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let body: Vec<u16> = std::ffi::OsStr::new(message)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();

    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            body.as_ptr(),
            title.as_ptr(),
            MB_OK | MB_ICONERROR,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::resolve_webview2_data_directory_from_parts;
    use std::path::Path;

    #[test]
    fn default_directory_uses_the_identifier_from_runtime_tauri_config() {
        let resolved = resolve_webview2_data_directory_from_parts(
            Path::new(r"C:\Users\Sohei\AppData\Local"),
            "com.soheidon.anthro-bridge.development",
            "main",
            None,
        )
        .expect("default profile directory should resolve");

        assert_eq!(
            resolved,
            Path::new(
                r"C:\Users\Sohei\AppData\Local\com.soheidon.anthro-bridge.development\EBWebView",
            )
        );
    }

    #[test]
    fn relative_data_directory_uses_tauri_window_resolution() {
        let resolved = resolve_webview2_data_directory_from_parts(
            Path::new(r"C:\Users\Sohei\AppData\Local"),
            "com.soheidon.anthro-bridge.development",
            "main",
            Some(Path::new("PoverelloDev/WebView2")),
        )
        .expect("safe relative dataDirectory should resolve");

        assert_eq!(
            resolved,
            Path::new(r"C:\Users\Sohei\AppData\Local\main\PoverelloDev\WebView2\EBWebView")
        );
    }

    #[test]
    fn unsafe_data_directory_is_rejected() {
        let result = resolve_webview2_data_directory_from_parts(
            Path::new(r"C:\Users\Sohei\AppData\Local"),
            "com.soheidon.anthro-bridge.development",
            "main",
            Some(Path::new(r"..\anthro-bridge")),
        );

        assert!(result.is_err());
    }
}
