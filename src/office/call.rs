//! 会议软件是否正在使用麦克风。只读取 Windows 自己的使用记录，不接触音频。

/// 应用路径或包名里的程序名。
fn is_meeting_app(key: &str) -> bool {
    let key = key.to_ascii_lowercase();
    let name = key.rsplit('#').next().unwrap_or(&key);
    ["wemeetapp.exe", "feishu.exe", "lark.exe", "dingtalk.exe", "ms-teams.exe", "teams.exe", "zoom.exe", "ciscocollabhost.exe", "webex.exe", "wxwork.exe"].contains(&name)
        || name.starts_with("msteams_")
}

#[cfg(windows)]
pub(crate) fn active() -> bool {
    use windows::{core::{w, HSTRING, PCWSTR, PWSTR}, Win32::{Foundation::ERROR_SUCCESS, System::Registry::*}};
    const ROOT: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\CapabilityAccessManager\\ConsentStore\\microphone";
    for branch in [ROOT.to_owned(), format!("{ROOT}\\NonPackaged")] {
        let mut key = HKEY::default();
        if unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, &HSTRING::from(&branch), 0, KEY_READ, &mut key) } != ERROR_SUCCESS { continue; }
        let mut found = false;
        for index in 0..512 {
            let mut name = [0u16; 512];
            let mut len = name.len() as u32;
            if unsafe { RegEnumKeyExW(key, index, PWSTR(name.as_mut_ptr()), &mut len, None, PWSTR::null(), None, None) } != ERROR_SUCCESS { break; }
            if !is_meeting_app(&String::from_utf16_lossy(&name[..len as usize])) { continue; }
            let read = |value: PCWSTR| {
                let (mut data, mut size) = (0u64, 8u32);
                unsafe { RegGetValueW(key, PCWSTR(name.as_ptr()), value, RRF_RT_REG_QWORD, None, Some((&mut data as *mut u64).cast()), Some(&mut size)) }.is_ok().then_some(data)
            };
            // 正在使用时，开始时间已写入而结束时间为 0。
            if read(w!("LastUsedTimeStart")).is_some_and(|start| start > 0) && read(w!("LastUsedTimeStop")) == Some(0) { found = true; break; }
        }
        let _ = unsafe { RegCloseKey(key) };
        if found { return true; }
    }
    false
}

/// 每 3 秒检查一次，关闭后退出本轮监听。
#[cfg(windows)]
pub fn watch(enabled: std::sync::Arc<std::sync::atomic::AtomicBool>, busy: std::sync::Arc<std::sync::atomic::AtomicBool>, repaint: impl Fn() + Send + 'static) {
    use std::sync::atomic::Ordering::Relaxed;
    let _ = std::thread::Builder::new().name("office-call".into()).spawn(move || while enabled.load(Relaxed) {
        let now = active();
        if busy.swap(now, Relaxed) != now { repaint(); }
        std::thread::sleep(std::time::Duration::from_secs(3));
    });
}

#[cfg(test)]
mod tests {
    #[test]
    fn only_known_meeting_apps_count_as_a_call() {
        for key in ["C:#Program Files#Tencent#WeMeet#wemeetapp.exe", "MSTeams_8wekyb3d8bbwe", "D:#Zoom#bin#Zoom.exe"] { assert!(super::is_meeting_app(key), "{key}"); }
        for key in ["C:#Tools#recorder.exe", "C:#fake-zoom.exe", "Microsoft.WindowsSoundRecorder_8wekyb3d8bbwe"] { assert!(!super::is_meeting_app(key), "{key}"); }
    }
}
