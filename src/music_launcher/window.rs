//! 只还原当前歌曲所属的已有主窗口。媒体会话提供的名称不用于执行程序或打开链接。
use crate::smtc::player_process;
use windows::Win32::{Foundation::{BOOL,HWND,LPARAM},Graphics::Dwm::{DwmGetWindowAttribute,DWMWA_CLOAKED},UI::WindowsAndMessaging::*};

fn window_pid(window:HWND)->u32 {
    let mut pid=0;
    unsafe{GetWindowThreadProcessId(window,Some(&mut pid));}
    pid
}

fn matches_source(pid:u32,source:&str,exe:Option<&str>)->bool {
    match exe {
        Some(name)=>player_process::image_is(pid,name),
        None=>player_process::app_id_is(pid,source),
    }
}

unsafe fn frame(window:HWND,exe:Option<&str>,known:bool)->Option<bool> {
    let style=GetWindowLongW(window,GWL_STYLE) as u32;
    let extended=GetWindowLongW(window,GWL_EXSTYLE) as u32;
    if style&(WS_CHILD|WS_DISABLED).0!=0 || extended&(WS_EX_TOOLWINDOW|WS_EX_NOACTIVATE).0!=0
        || GetWindow(window,GW_OWNER).is_ok(){return None;}
    let mut cloaked=0u32;
    let _=DwmGetWindowAttribute(window,DWMWA_CLOAKED,(&mut cloaked as *mut u32).cast(),4);
    if cloaked!=0{return None;}
    let mut placement=WINDOWPLACEMENT{length:std::mem::size_of::<WINDOWPLACEMENT>() as u32,..Default::default()};
    GetWindowPlacement(window,&mut placement).ok()?;
    let r=placement.rcNormalPosition;
    if r.right-r.left<300 || r.bottom-r.top<220{return None;}
    // 这些主窗口类也用于各自的播放控制，优先于同进程的歌词、迷你播放等独立窗口。
    let main_class=match exe {
        Some("cloudmusic.exe")=>Some("OrpheusBrowserHost"),
        Some("kugou.exe")=>Some("kugou_ui"),
        Some("kwmusic.exe")=>Some("kwmusicmaindlg"),
        Some("bodian_pc.exe")=>Some("BODIAN_FLUTTER_WIN32_WINDOW"),
        _=>None,
    };
    if let Some(expected)=main_class {
        let mut class=[0u16;128];
        let n=GetClassNameW(window,&mut class).max(0) as usize;
        if String::from_utf16_lossy(&class[..n]).eq_ignore_ascii_case(expected){return Some(true);}
    }
    if style&WS_MINIMIZEBOX.0==0 && extended&WS_EX_APPWINDOW.0==0{return None;}
    // 收到托盘后只允许已知播放器的完整主窗，未知应用只匹配可见或最小化的窗口。
    if !IsWindowVisible(window).as_bool() && (!known || style&WS_MAXIMIZEBOX.0==0){return None;}
    Some(false)
}

fn find(source:&str)->Option<HWND>{
    if !super::can_open(source){return None;}
    let exe=crate::music_volume::executable(source);
    let pids=exe.as_deref().map(player_process::pids_named);
    if pids.as_ref().is_some_and(Vec::is_empty){return None;}
    let known=super::player_index(exe.as_deref().unwrap_or(source)).is_some();
    unsafe extern "system" fn collect(window:HWND,data:LPARAM)->BOOL {
        (*(data.0 as *mut Vec<HWND>)).push(window);
        BOOL(1)
    }
    let mut windows=Vec::<HWND>::new();
    unsafe{EnumWindows(Some(collect),LPARAM((&mut windows as *mut Vec<HWND>) as isize))}.ok()?;
    let mut candidates=Vec::new();
    for window in windows {
        let pid=window_pid(window);
        if pids.as_ref().is_some_and(|ids|!ids.contains(&pid)){continue;}
        let Some(primary)=(unsafe{frame(window,exe.as_deref(),known)})else{continue;};
        if matches_source(pid,source,exe.as_deref()){candidates.push((window,primary));}
    }
    if candidates.iter().any(|(_,primary)|*primary){candidates.retain(|(_,primary)|*primary);}
    let [(window,_)]=candidates.as_slice() else{return None;};
    matches_source(window_pid(*window),source,exe.as_deref()).then_some(*window)
}

pub(super) fn open(source:&str)->bool {
    let Some(window)=find(source) else{return false;};
    unsafe {
        if IsIconic(window).as_bool(){let _=ShowWindowAsync(window,SW_RESTORE);}
        else if !IsWindowVisible(window).as_bool(){let _=ShowWindowAsync(window,SW_SHOW);}
        let _=SetForegroundWindow(window);
        for _ in 0..25 {
            if GetForegroundWindow()==window && IsWindowVisible(window).as_bool() && !IsIconic(window).as_bool(){return true;}
            std::thread::sleep(std::time::Duration::from_millis(16));
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::core::w;

    #[test]
    fn player_window_requires_a_unique_main_frame(){
        let exe=std::env::current_exe().unwrap();
        let name=exe.file_name().unwrap().to_str().unwrap();
        unsafe {
            let create=|extended|CreateWindowExW(extended,w!("STATIC"),w!("播放器"),WS_OVERLAPPEDWINDOW,
                -10000,-10000,980,650,None,None,None,None).unwrap();
            let main=create(WINDOW_EX_STYLE(0));
            let tool=create(WS_EX_TOOLWINDOW);
            let helper=create(WS_EX_NOACTIVATE);
            assert_eq!(find(name),None,"不显示未知程序的隐藏窗口");
            for window in [main,tool,helper] {let _=ShowWindow(window,SW_SHOWNOACTIVATE);}
            assert_eq!(find(name),Some(main));
            assert_eq!(find(exe.to_str().unwrap()),None,"不接受路径");
            assert_eq!(find("其他播放器.exe"),None);
            let another=create(WINDOW_EX_STYLE(0));
            let _=ShowWindow(another,SW_SHOWNOACTIVATE);
            assert_eq!(find(name),None,"同名程序有多个主窗口时不猜测");
            for window in [main,another,tool,helper] {DestroyWindow(window).unwrap();}
        }
    }
}
