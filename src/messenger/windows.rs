//! Windows 消息客户端的通用生命周期、窗口检查和后台唤起。
use super::{AccountHistory,Capture,Messenger,OpenError,Target,Unread};
use crate::model::{Settings,WechatWakeMethod,KeyCombination};
use std::{collections::HashMap,sync::mpsc,time::{Duration,Instant}};
use windows::{core::{w,PCWSTR,PWSTR},Win32::{
    Foundation::{CloseHandle,HWND,LPARAM},
    System::{Registry::{RegGetValueW,HKEY,RRF_RT_REG_SZ},Threading::{OpenProcess,QueryFullProcessImageNameW,PROCESS_NAME_WIN32,PROCESS_QUERY_LIMITED_INFORMATION}},
    UI::WindowsAndMessaging::*,
}};

#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub(crate) struct TaskbarNotice {pub(crate) pid:u32,pub(crate) window:isize,pub(crate) started:Option<u64>}

pub(crate) trait TaskbarSource {
    fn registered(&self)->bool;
    fn take(&self)->Vec<TaskbarNotice>;
    fn forget(&self,pid:u32);
}
pub(crate) struct NativeAdapter {
    pub paths:fn()->Vec<String>,
    pub main_frame:fn(&str,u32,u32)->bool,
    pub accounts:Option<fn(&[String])->Option<Vec<Target>>>,
    pub ready:fn(Target)->bool,
    pub strict_window:bool,
    pub open:fn(Target,&[String],bool)->Result<Target,OpenError>,
    pub taskbar:Option<fn(eframe::egui::Context)->Result<Box<dyn TaskbarSource>,String>>,
}
pub(crate) fn client_paths(source:Messenger)->Vec<String>{(source.adapter().native.paths)()}
pub(crate) fn client_main_frame(source:Messenger,class:&str,style:u32,extended:u32)->bool{(source.adapter().native.main_frame)(class,style,extended)}
pub(crate) fn frame_style(class:&str,style:u32,extended:u32)->bool{
    let frame=(WS_SYSMENU|WS_MINIMIZEBOX).0;let resizable=(WS_CAPTION|WS_THICKFRAME|WS_MINIMIZEBOX).0;
    style&WS_CHILD.0==0
        && (style&frame==frame || (class.starts_with("Qt") || class=="Chrome_WidgetWin_1") && style&resizable==resizable)
        && extended&(WS_EX_TOOLWINDOW|WS_EX_NOACTIVATE).0==0
}
pub fn describe_foreground()->String{unsafe{let window=GetForegroundWindow();format!("{:#x} {} 进程 {}",window.0 as usize,class_name(window),window_pid(window))}}
pub fn trace(line:impl AsRef<str>){crate::resources::append_log(&crate::model::config_dir().join("diagnostics"),"messenger-events",line.as_ref());}

// 点岛上的提醒唤起客户端：各客户端把走过的步骤记在当前线程，结束时与结果合成一行写入
// messenger-events.log。只记窗口句柄、类名、可见状态和进程号，不记窗口标题或消息内容。
thread_local!{static WAKE_STEPS:std::cell::RefCell<Vec<String>>=const{std::cell::RefCell::new(Vec::new())};}
pub(crate) fn wake_step(line:impl Into<String>){WAKE_STEPS.with(|steps|steps.borrow_mut().push(line.into()));}
/// 窗口当时的状态：是否还在、类名、隐藏 / 最小化、所属进程。
pub(crate) fn describe_window(window:HWND)->String{unsafe{
    if window.0.is_null() || !IsWindow(window).as_bool(){return format!("{:#x} 已不存在",window.0 as usize);}
    format!("{:#x} {}{}{} 进程 {}",window.0 as usize,class_name(window),
        if IsWindowVisible(window).as_bool(){""}else{" 隐藏"},if IsIconic(window).as_bool(){" 最小化"}else{""},window_pid(window))
}}
fn wake_line(head:&str,steps:&[String],error:Option<&OpenError>,elapsed:Duration)->String{
    let outcome=match error{None=>"已发出打开请求".to_string(),Some(error)=>format!("失败 {error:?}")};
    let steps=if steps.is_empty(){"-".to_string()}else{steps.join(" → ")};
    format!("{head} → {steps} → 结果:{outcome} 用时{}ms",elapsed.as_millis())
}
#[cfg(test)]
thread_local!{static LAST_WAKE:std::cell::RefCell<String>=const{std::cell::RefCell::new(String::new())};}
#[cfg(test)]
pub(crate) fn take_wake_steps()->Vec<String>{WAKE_STEPS.with(|steps|std::mem::take(&mut *steps.borrow_mut()))}

pub(crate) fn normalized(path: &str) -> String {
    path.trim_start_matches(r"\\?\").replace('/', "\\").to_lowercase()
}

pub(crate) fn registry_string(root:HKEY,key:PCWSTR,name:PCWSTR)->Option<String>{
    let mut data=[0u16;2048];let mut size=(data.len()*2) as u32;
    unsafe {RegGetValueW(root,key,name,RRF_RT_REG_SZ,None,Some(data.as_mut_ptr().cast()),Some(&mut size))}.ok().ok()?;
    let length=data.iter().position(|c|*c==0).unwrap_or(data.len());
    Some(String::from_utf16_lossy(&data[..length]))
}

pub(crate) fn company_name(path:&str)->String{
    use windows::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW,GetFileVersionInfoW,VerQueryValueW};
    static CACHE:std::sync::Mutex<Option<std::collections::HashMap<String,String>>>=std::sync::Mutex::new(None);
    if let Some(name)=CACHE.lock().ok().and_then(|c|c.as_ref().and_then(|c|c.get(path).cloned())){return name;}
    let name=unsafe{(||->Option<String>{
        let wide:Vec<u16>=path.encode_utf16().chain(Some(0)).collect();
        let size=GetFileVersionInfoSizeW(PCWSTR(wide.as_ptr()),None);
        if size==0 {return None;}
        let mut data=vec![0u8;size as usize];
        GetFileVersionInfoW(PCWSTR(wide.as_ptr()),0,size,data.as_mut_ptr().cast()).ok()?;
        let mut pointer=std::ptr::null_mut();let mut length=0u32;
        if !VerQueryValueW(data.as_ptr().cast(),w!("\\VarFileInfo\\Translation"),&mut pointer,&mut length).as_bool() || length<4 {return None;}
        let translation=*(pointer as *const [u16;2]);
        let key:Vec<u16>=format!("\\StringFileInfo\\{:04x}{:04x}\\CompanyName",translation[0],translation[1]).encode_utf16().chain(Some(0)).collect();
        if !VerQueryValueW(data.as_ptr().cast(),PCWSTR(key.as_ptr()),&mut pointer,&mut length).as_bool() || length==0 {return None;}
        let text=std::slice::from_raw_parts(pointer as *const u16,length as usize);
        Some(String::from_utf16_lossy(text).trim_end_matches('\0').to_string())
    })()}.unwrap_or_default();
    if let Ok(mut cache)=CACHE.lock(){cache.get_or_insert_with(Default::default).insert(path.to_string(),name.clone());}
    name
}

pub(crate) fn path_allowed(image:&str,paths:&[String])->bool{
    if paths.iter().any(|p|p==image){return true;}
    let file=image.rsplit('\\').next().unwrap_or(image);
    paths.iter().any(|p|p.strip_prefix('*').is_some_and(|name|name==file)) && publisher_allowed(file,&company_name(image))
}

fn publisher_allowed(file:&str,company:&str)->bool{
    let company=company.to_lowercase();
    Messenger::ALL.into_iter().any(|client|client.adapter().process_names.iter().any(|name|name.eq_ignore_ascii_case(file))
        && client.adapter().publishers.iter().any(|publisher|company.contains(publisher)))
}

pub(crate) unsafe fn matches(hwnd: HWND, paths: &[String]) -> bool {
    if hwnd.0.is_null(){return false;}
    let mut pid=0;GetWindowThreadProcessId(hwnd,Some(&mut pid));
    pid_matches(pid,paths)
}

pub(crate) unsafe fn pid_matches(pid:u32, paths: &[String]) -> bool {
    if pid==0 {return false;}
    let Ok(process)=OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION,false,pid) else{return false};
    let mut path=[0u16;32768];let mut length=path.len() as u32;
    let result=QueryFullProcessImageNameW(process,PROCESS_NAME_WIN32,PWSTR(path.as_mut_ptr()),&mut length);
    let _=CloseHandle(process);
    result.is_ok() && path_allowed(&normalized(&String::from_utf16_lossy(&path[..length as usize])),paths)
}

pub(crate) fn window_pid(hwnd:HWND)->u32{
    let mut pid=0;
    if !hwnd.0.is_null(){unsafe{GetWindowThreadProcessId(hwnd,Some(&mut pid));}}
    pid
}

pub(crate) unsafe fn foreground_main_pid(source:Messenger,paths:&[String])->Option<u32>{
    main_pid_at_window(GetForegroundWindow(),source,paths)
}

unsafe fn main_pid_at_window(hwnd:HWND,source:Messenger,paths:&[String])->Option<u32>{
    if IsIconic(hwnd).as_bool(){return None;}
    let pid=if visible_main_frame(hwnd,source){
        if !matches(hwnd,paths) || Messenger::OFFICE.contains(&source) && !super::desktop::main_window(hwnd,source){return None;}
        window_pid(hwnd)
    }else{
        if !IsWindowVisible(hwnd).as_bool(){return None;}
        hosted_chat_pid(hwnd,source,paths)?
    };
    Some(if source==Messenger::Wechat{crate::wechat::account_pid(pid,paths)}else{pid})
}

// 后台账号的容器可能仍有可见样式。用宿主坐标判断实际露出的容器。
unsafe fn active_pane(host:HWND,pane:HWND)->bool{
    use windows::Win32::{Foundation::{POINT,RECT},Graphics::Gdi::{ClientToScreen,ScreenToClient}};
    if class_name(pane)!="FocusWindow.Pane" || GetParent(pane).ok()!=Some(host)
        || GetWindowLongW(pane,GWL_STYLE) as u32 & WS_VISIBLE.0==0{return false;}
    let mut r=RECT::default();
    if GetClientRect(pane,&mut r).is_err() || r.right<=2 || r.bottom<=2{return false;}
    // 最小化时宿主客户区为零，只接受唯一显示的容器。还原后再按实际位置确认。
    if IsIconic(host).as_bool(){
        let mut after=HWND::default();
        while let Ok(other)=FindWindowExW(host,after,w!("FocusWindow.Pane"),PCWSTR::null()){
            if other!=pane && GetWindowLongW(other,GWL_STYLE) as u32 & WS_VISIBLE.0!=0{return false;}
            after=other;
        }
        return true;
    }
    let mut center=POINT{x:r.right/2,y:r.bottom/2};
    ClientToScreen(pane,&mut center).as_bool() && ScreenToClient(host,&mut center).as_bool()
        && ChildWindowFromPointEx(host,center,CWP_SKIPINVISIBLE)==pane
}

// 窗口管理器会去掉主窗边框。只认已验证客户端的唯一可见主窗，绝不按宿主进程清除未读。
unsafe fn hosted_chat_pid(host:HWND,source:Messenger,paths:&[String])->Option<u32>{
    use windows::Win32::Foundation::{BOOL,RECT};
    if !matches!(source,Messenger::Qq|Messenger::Wechat) || class_name(host)!="FocusWindow.Host"
        || GetWindowLongW(host,GWL_EXSTYLE) as u32 & (WS_EX_NOACTIVATE|WS_EX_TOOLWINDOW).0!=0
        || GetWindow(host,GW_OWNER).is_ok() || IsHungAppWindow(host).as_bool(){return None;}
    struct Find<'a>{host:HWND,host_pid:u32,source:Messenger,paths:&'a [String],pid:Option<u32>}
    unsafe extern "system" fn visit(child:HWND,data:LPARAM)->BOOL{
        let find=&mut *(data.0 as *mut Find);
        // 宿主缩到托盘时 IsWindowVisible 会连带返回假。只核对主窗和容器自己的显示标志。
        let required=(WS_CHILD|WS_VISIBLE).0;
        if GetWindowLongW(child,GWL_STYLE) as u32 & required!=required
            || GetWindowLongW(child,GWL_EXSTYLE) as u32 & (WS_EX_TOOLWINDOW|WS_EX_NOACTIVATE).0!=0{return true.into();}
        let class=class_name(child);
        let main=if find.source==Messenger::Qq{super::qq::main_class(&class)}else{crate::wechat::main_class(&class)};
        let mut r=RECT::default();
        if !main || IsHungAppWindow(child).as_bool(){return true.into();}
        let Ok(parent)=GetParent(child) else{return true.into()};
        if parent!=find.host && (window_pid(parent)!=find.host_pid || !active_pane(find.host,parent)){return true.into();}
        if GetWindowRect(child,&mut r).is_ok() && r.right-r.left>=300 && r.bottom-r.top>=300 && matches(child,find.paths){
            if find.pid.is_some(){find.pid=None;return false.into();}
            find.pid=Some(window_pid(child));
        }
        true.into()
    }
    let mut find=Find{host,host_pid:window_pid(host),source,paths,pid:None};
    let _=EnumChildWindows(host,Some(visit),LPARAM((&mut find as *mut Find) as isize));
    find.pid.filter(|pid|*pid!=0)
}

pub(crate) unsafe fn visible_main_frame(hwnd:HWND,source:Messenger)->bool{
    if !IsWindowVisible(hwnd).as_bool() || GetWindow(hwnd,GW_OWNER).is_ok(){return false;}
    let style=GetWindowLongW(hwnd,GWL_STYLE) as u32;
    if style & WS_CHILD.0!=0{return false;}
    let mut class=[0u16;128];
    let n=GetClassNameW(hwnd,&mut class).max(0) as usize;
    client_main_frame(source,&String::from_utf16_lossy(&class[..n]),style,GetWindowLongW(hwnd,GWL_EXSTYLE) as u32)
}

pub(crate) unsafe fn usable_main_frame(hwnd:HWND,source:Messenger)->bool{
    use windows::Win32::{Foundation::RECT,Graphics::{Dwm::{DwmGetWindowAttribute,DWMWA_CLOAKED},Gdi::{MonitorFromWindow,MONITOR_DEFAULTTONULL}}};
    if !visible_main_frame(hwnd,source){return false;}
    let mut cloaked=0u32;
    if DwmGetWindowAttribute(hwnd,DWMWA_CLOAKED,(&mut cloaked as *mut u32).cast(),4).is_ok() && cloaked!=0 {return false;}
    if IsIconic(hwnd).as_bool(){return true;}
    let mut r=RECT::default();
    GetWindowRect(hwnd,&mut r).is_ok() && r.right-r.left>=300 && r.bottom-r.top>=300 && !MonitorFromWindow(hwnd,MONITOR_DEFAULTTONULL).0.is_null()
}

pub(crate) fn parent_processes()->std::collections::HashMap<u32,u32>{
    use windows::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot,Process32FirstW,Process32NextW,PROCESSENTRY32W,TH32CS_SNAPPROCESS};
    let mut parents=std::collections::HashMap::new();
    unsafe{
        let Ok(snapshot)=CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS,0) else {return parents};
        let mut entry=PROCESSENTRY32W{dwSize:std::mem::size_of::<PROCESSENTRY32W>() as u32,..Default::default()};
        let mut ok=Process32FirstW(snapshot,&mut entry).is_ok();
        while ok {parents.insert(entry.th32ProcessID,entry.th32ParentProcessID);ok=Process32NextW(snapshot,&mut entry).is_ok();}
        let _=CloseHandle(snapshot);
    }
    parents
}

pub(crate) fn ancestors(pid:u32,parents:&std::collections::HashMap<u32,u32>)->Vec<u32>{
    let mut chain=Vec::new();let mut current=pid;
    for _ in 0..8 {
        match parents.get(&current){Some(&parent) if parent!=0 && parent!=current && parent!=pid && !chain.contains(&parent)=>{chain.push(parent);current=parent;},_=>break}
    }
    chain
}

pub(crate) fn class_name(hwnd:HWND)->String{
    let mut class=[0u16;128];
    let n=unsafe{GetClassNameW(hwnd,&mut class)}.max(0) as usize;
    String::from_utf16_lossy(&class[..n])
}

pub(crate) unsafe fn host_icons(hosts:&[(u32,HWND)],pid:u32)->Vec<(HWND,u32)>{
    hosts.iter().filter(|(p,_)|*p==pid).flat_map(|&(_,h)|
        (0..=256).filter(move |id|tray_rect(h,*id).is_some()).map(move |id|(h,id))).collect()
}

pub(crate) fn account_tray_pid(pid:u32,hosts:&[u32],parents:&std::collections::HashMap<u32,u32>)->Option<u32>{
    if pid==0 {return None;}
    if hosts.contains(&pid){return Some(pid);}
    if let Some(ancestor)=ancestors(pid,parents).into_iter().find(|a|hosts.contains(a)){return Some(ancestor);}
    let below:Vec<u32>=hosts.iter().copied().filter(|h|ancestors(*h,parents).contains(&pid)).collect();
    match below.as_slice(){[one]=>Some(*one),_=>None}
}

pub(crate) unsafe fn tray_rect(host:HWND,id:u32)->Option<windows::Win32::Foundation::RECT>{
    use windows::Win32::UI::Shell::{Shell_NotifyIconGetRect,NOTIFYICONIDENTIFIER};
    let icon=NOTIFYICONIDENTIFIER{cbSize:std::mem::size_of::<NOTIFYICONIDENTIFIER>() as u32,hWnd:host,uID:id,..Default::default()};
    Shell_NotifyIconGetRect(&icon).ok()
}

pub(crate) unsafe fn visible_main_window_of(pid:u32,source:Messenger,paths:&[String])->Option<HWND>{
    use windows::Win32::Foundation::{BOOL,RECT};
    struct Find<'a>{pid:u32,source:Messenger,paths:&'a [String],best:Option<(i64,HWND)>}
    unsafe extern "system" fn visit(hwnd:HWND,data:LPARAM)->BOOL{
        let find=&mut *(data.0 as *mut Find);
        if window_pid(hwnd)==find.pid && usable_main_frame(hwnd,find.source) && matches(hwnd,find.paths){
            let mut r=RECT::default();let _=GetWindowRect(hwnd,&mut r);
            let area=if IsIconic(hwnd).as_bool(){0}else{i64::from(r.right-r.left)*i64::from(r.bottom-r.top)};
            if find.best.is_none_or(|(old,_)|area>old){find.best=Some((area,hwnd));}
        }
        true.into()
    }
    let mut find=Find{pid,source,paths,best:None};
    let _=EnumWindows(Some(visit),LPARAM((&mut find as *mut Find) as isize));
    if let Some((_,window))=find.best{return Some(window);}
    embedded_main_host(pid,source,paths,false)
}

unsafe fn embedded_main_host(pid:u32,source:Messenger,paths:&[String],hidden:bool)->Option<HWND>{
    if pid==0 || !matches!(source,Messenger::Qq|Messenger::Wechat){return None;}
    let mut after=HWND::default();
    let mut target=None;
    while let Ok(host)=FindWindowExW(HWND::default(),after,w!("FocusWindow.Host"),PCWSTR::null()){
        after=host;
        if IsWindowVisible(host).as_bool()==hidden{continue;}
        let Some(owner)=hosted_chat_pid(host,source,paths) else{continue;};
        if owner==pid || source==Messenger::Wechat && crate::wechat::account_pid(owner,paths)==pid {
            if target.is_some(){return None;}
            target=Some(host);
        }
    }
    target
}

pub(crate) unsafe fn hidden_chat_host(unread:Unread,paths:&[String],allow_tray:bool)->Option<HWND>{
    if !allow_tray{return None;}
    embedded_main_host(unread.pid,unread.source,paths,true)
}

/// 只在唤起线程等待异步还原。系统接受切换请求后仍要确认当前账号，不能按宿主清除未读。
pub(crate) unsafe fn activate_embedded_host(host:HWND,unread:Unread,paths:&[String],allow_tray:bool)->bool{
    let hidden=!IsWindowVisible(host).as_bool();
    if hidden && !allow_tray{return false;}
    if (hidden || IsIconic(host).as_bool()) && !ShowWindowAsync(host,SW_RESTORE).as_bool(){return false;}
    let deadline=Instant::now()+Duration::from_millis(400);
    let mut requested=false;
    loop{
        if IsWindowVisible(host).as_bool() && !IsIconic(host).as_bool(){
            if !requested && GetForegroundWindow()!=host{
                let _=SetForegroundWindow(host);
                requested=true;
            }
            if GetForegroundWindow()==host{
                return main_pid_at_window(host,unread.source,paths)==Some(unread.pid) && GetForegroundWindow()==host;
            }
        }
        let remaining=deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() || !IsWindow(host).as_bool(){return false;}
        std::thread::sleep(remaining.min(Duration::from_millis(25)));
    }
}

pub(crate) fn process_started(process:windows::Win32::Foundation::HANDLE)->Option<u64>{
    use windows::Win32::{Foundation::FILETIME,System::Threading::GetProcessTimes};
    let (mut created,mut exited,mut kernel,mut user)=(FILETIME::default(),FILETIME::default(),FILETIME::default(),FILETIME::default());
    unsafe{GetProcessTimes(process,&mut created,&mut exited,&mut kernel,&mut user)}.ok()?;
    Some((u64::from(created.dwHighDateTime)<<32)|u64::from(created.dwLowDateTime))
}

pub(crate) fn client_processes(source:Messenger)->Option<Vec<u32>>{
    use windows::Win32::{Foundation::ERROR_NO_MORE_FILES,System::{
        Diagnostics::ToolHelp::{CreateToolhelp32Snapshot,Process32FirstW,Process32NextW,PROCESSENTRY32W,TH32CS_SNAPPROCESS},
        RemoteDesktop::ProcessIdToSessionId,
    }};
    unsafe{
        let mut session=0;ProcessIdToSessionId(std::process::id(),&mut session).ok()?;
        let snapshot=windows::core::Owned::new(CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS,0).ok()?);
        let mut entry=PROCESSENTRY32W{dwSize:std::mem::size_of::<PROCESSENTRY32W>() as u32,..Default::default()};
        Process32FirstW(*snapshot,&mut entry).ok()?;
        let mut pids=Vec::new();
        loop{
            let end=entry.szExeFile.iter().position(|c|*c==0).unwrap_or(entry.szExeFile.len());
            let name=String::from_utf16_lossy(&entry.szExeFile[..end]);
            let candidate=source.adapter().process_names.iter().any(|candidate|name.eq_ignore_ascii_case(candidate));
            if candidate{
                let mut client_session=0;ProcessIdToSessionId(entry.th32ProcessID,&mut client_session).ok()?;
                if client_session==session{pids.push(entry.th32ProcessID);}
            }
            match Process32NextW(*snapshot,&mut entry){
                Ok(())=>{},
                Err(error) if error.code()==windows::core::HRESULT::from_win32(ERROR_NO_MORE_FILES.0)=>return Some(pids),
                Err(_)=>return None,
            }
        }
    }
}

pub(crate) fn qq_flash(pid:u32){super::qq::flash(pid)}

pub enum TaskbarEvent {Status(Messenger,String),Message(Unread,Option<Target>)}
struct TaskbarEntry {client:Messenger,source:Option<Box<dyn TaskbarSource>>,retry:Option<Instant>,status:String}
struct ToastEntry {client:Messenger,paths:Vec<String>,history:AccountHistory}
pub struct ToastAccounts {entries:Vec<ToastEntry>}
impl Default for ToastAccounts {
    fn default()->Self{Self{entries:Messenger::ALL.into_iter().filter(|client|client.adapter().capture==Capture::SystemToast && client.adapter().native.accounts.is_some())
        .map(|client|ToastEntry{client,paths:client_paths(client),history:AccountHistory::new(client)}).collect()}}
}
impl ToastAccounts {
    pub fn sample(&mut self){
        for entry in &mut self.entries{
            let accounts=(entry.client.adapter().native.accounts.unwrap())(&entry.paths);
            let at=std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).ok()
                .and_then(|time|i64::try_from(time.as_nanos()/100+116444736000000000).ok());
            entry.history.observe(at.unwrap_or(0),if at.is_some(){accounts}else{None});
        }
    }
    pub fn target(&mut self,client:Messenger,id:u32,created:i64,app:&mut String,single_qq:bool)->(Option<Target>,Vec<Target>){
        let Some(entry)=self.entries.iter_mut().find(|entry|entry.client==client) else{return (None,vec![]);};
        let history=&mut entry.history;
        let choices=history.qq_choices(created);
        if !choices.is_empty(){
            let signals=if single_qq{super::qq::flashes(&choices)}else{vec![]};
            if let Some((target,index))=history.qq_flash_target(id,created,&signals){
                if (client.adapter().native.ready)(target){
                    *app=crate::tr!("QQ · 账号 {index}","QQ · Account {index}";);
                    return (Some(target),choices);
                }
            }
            *app=crate::tr!("QQ · 点击选择账号","QQ · Choose account").into();
        }
        (history.target(id,created,client.adapter().native.ready),choices)
    }
    pub fn retain(&mut self,exists:impl Fn(Messenger,u32,i64)->bool)->Vec<Unread>{
        self.entries.iter_mut().flat_map(|entry|{
            let client=entry.client;
            entry.history.retain(|id,created|exists(client,id,created))
        }).collect()
    }
}

pub struct Runtime {
    processes:HashMap<u32,Option<windows::core::Owned<windows::Win32::Foundation::HANDLE>>>,
    targets:HashMap<Unread,Target>,
    taskbar:Vec<TaskbarEntry>,
    pub qq_choices:Vec<Target>,
}
impl Default for Runtime {
    fn default()->Self{Self{processes:HashMap::new(),targets:HashMap::new(),qq_choices:Vec::new(),taskbar:Messenger::ALL.into_iter()
        .filter(|client|client.adapter().native.taskbar.is_some()).map(|client|TaskbarEntry{client,source:None,retry:None,status:String::new()}).collect()}}
}
impl Runtime {
    pub fn foreground(&self,sources:&[Messenger])->Option<(Messenger,u32)>{
        let window=unsafe{GetForegroundWindow()};
        let account=sources.iter().find_map(|&client|{
            self.foreground_at(window,client,&client_paths(client)).map(|pid|(client,pid))
        })?;
        (unsafe{GetForegroundWindow()}==window).then_some(account)
    }
    fn foreground_at(&self,window:HWND,client:Messenger,paths:&[String])->Option<u32>{
        let pid=unsafe{main_pid_at_window(window,client,paths)}?;
        if client==Messenger::Qq{
            // 在同一次前台判断中复用托盘和进程快照，下次判断仍重新取样。
            let (accounts,parents)=super::qq::accounts_with_parents(paths)?;
            return self.qq_account_pid(pid,&accounts,&parents);
        }
        let mut targets=self.targets.values().copied().filter(|target|target.unread.source==client && target.unread.pid==pid).peekable();
        if client.adapter().keep_unidentified && targets.peek().is_none(){return None;}
        let ready=targets.all(|target|if Messenger::OFFICE.contains(&client){
            super::desktop::matches_foreground(target,window,paths)
        }else{(client.adapter().native.ready)(target)});
        ready.then_some(pid)
    }
    fn qq_account_pid(&self,pid:u32,accounts:&[Target],parents:&HashMap<u32,u32>)->Option<u32>{
        let mut pids:Vec<_>=accounts.iter().filter(|target|target.unread.source==Messenger::Qq).map(|target|target.unread.pid).collect();
        pids.sort_unstable();pids.dedup();
        let pid=account_tray_pid(pid,&pids,parents)?;
        let mut tracked=self.targets.values().filter(|target|target.unread.source==Messenger::Qq && target.unread.pid==pid);
        let target=*tracked.next()?;
        (tracked.next().is_none() && super::qq::ready_in(target,accounts)).then_some(pid)
    }
    pub fn poll_taskbar(&mut self,ctx:&eframe::egui::Context,settings:&Settings)->Vec<TaskbarEvent>{
        let mut events=Vec::new();
        for entry in &mut self.taskbar{
            if entry.source.as_ref().is_some_and(|source|!source.registered()){entry.source=None;}
            let enabled=(entry.client.adapter().enabled)(settings);
            let status=if !enabled || !settings.notifications{
                entry.source=None;entry.retry=None;
                if enabled{"未在监听 · 提醒总开关已关闭".to_string()}else{String::new()}
            }else{
                if entry.source.is_none() && entry.retry.is_none_or(|at|at.elapsed()>=Duration::from_secs(10)){
                    match (entry.client.adapter().native.taskbar.unwrap())(ctx.clone()){
                        Ok(source)=>{entry.source=Some(source);entry.retry=None;}
                        Err(error)=>{entry.retry=Some(Instant::now());entry.status=format!("{error} · 10 秒后重试");if entry.client!=Messenger::Qq{events.push(TaskbarEvent::Status(entry.client,entry.status.clone()));}}
                    }
                }
                if entry.source.is_some(){format!("正在监听 · {}任务栏闪动时提醒",entry.client.name())}else{entry.status.clone()}
            };
            if entry.client==Messenger::Qq{continue;} // QQ 仍由系统通知提供状态和正文。
            if entry.status!=status{entry.status=status.clone();events.push(TaskbarEvent::Status(entry.client,status));}
            if let Some(source)=&entry.source{
                for notice in source.take().into_iter().filter(|notice|notice.pid!=0 || entry.client.adapter().keep_unidentified){
                    let unread=Unread{source:entry.client,pid:notice.pid,window:notice.window};
                    events.push(TaskbarEvent::Message(unread,notice.started.map(|started|Target{unread,started})));
                }
            }
        }
        events
    }
    /// 前台已确认查看该账号时同步重置监听端，避免遗漏激活事件后吞掉下一条消息。
    pub fn viewed_client(&self,client:Messenger,pid:u32){
        if pid==0{return;}
        for entry in &self.taskbar{if entry.client==client{if let Some(source)=&entry.source{source.forget(pid);}}}
    }
    pub fn track(&mut self,target:Target)->Result<(),OpenError>{
        let process=check_process(target)?;
        let unread=target.unread;
        // 办公客户端的闪动已提供原进程代际。原窗口随后关闭时仍可登记，点击时再核对是否有唯一的替换主窗。
        if unread.source.adapter().native.strict_window && (unread.window==0
            || !Messenger::OFFICE.contains(&unread.source) && !original_window_exists(unread)){return Err(OpenError::Unavailable);}
        self.processes.insert(target.unread.pid,Some(process));self.targets.insert(target.unread,target);Ok(())
    }
    pub fn register_taskbar(&mut self,unread:Unread,target:Option<Target>)->Option<Unread>{
        if unread.pid==0{return Some(unread);}
        if !Messenger::OFFICE.contains(&unread.source){
            return (self.track_unread(unread)!=Err(OpenError::Exited)).then_some(unread);
        }
        // 无法将登记失败的闪动显示成已确认账号，也不能事后按 PID 重新认领一个进程。
        match target.filter(|target|target.unread==unread).map_or(Err(OpenError::Unavailable),|target|self.track(target)){
            Ok(())=>Some(unread),
            Err(OpenError::Exited)=>None,
            Err(error)=>{
                if !cfg!(test){trace(format!("登记 {} 账号 {} · 窗口 {:#x}：{error:?}",unread.source.name(),unread.pid,unread.window));}
                Some(Unread::of(unread.source))
            }
        }
    }
    pub fn replace_opened(&mut self,old:Unread,opened:Target)->Result<(),OpenError>{
        let previous=self.targets.get(&old).ok_or(OpenError::Unavailable)?;
        if old.source!=opened.unread.source || old.pid!=opened.unread.pid || previous.started!=opened.started
            || original_window_exists(old) || !original_window_exists(opened.unread){return Err(OpenError::Unavailable);}
        self.track(opened)?;
        self.targets.remove(&old);
        Ok(())
    }
    fn track_unread(&mut self,unread:Unread)->Result<(),OpenError>{
        use windows::Win32::System::Threading::PROCESS_SYNCHRONIZE;
        if unread.pid==0{return Err(OpenError::Unidentified);}
        let process=unsafe{OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION|PROCESS_SYNCHRONIZE,false,unread.pid)}.map_err(process_error)?;
        let process=unsafe{windows::core::Owned::new(process)};
        let started=process_started(*process).ok_or(OpenError::Unavailable)?;
        self.track(Target{unread,started})
    }
    pub fn choose_qq(&mut self,owner:HWND)->Result<Option<Unread>,OpenError>{
        let Some(target)=super::qq::choose(owner,&self.qq_choices)? else{return Ok(None);};
        self.track(target)?;
        Ok(Some(target.unread))
    }
    pub fn request(&self,unread:Unread,settings:&Settings)->OpenRequest{
        let allow_tray = (unread.source.adapter().tray_enabled)(settings);
        let shortcut = if allow_tray && unread.source == Messenger::Wechat && settings.wechat_wake_method == WechatWakeMethod::Shortcut {
            KeyCombination::parse(&settings.wechat_wake_shortcut)
        } else {
            None
        };
        OpenRequest{unread,target:self.targets.get(&unread).copied(),allow_tray,shortcut}
    }
    pub fn exited(&mut self,unreads:&[Unread])->Vec<Unread>{
        let exited=self.exited_with(unreads,client_processes);
        for unread in &exited{for entry in &self.taskbar{if entry.client==unread.source{if let Some(source)=&entry.source{source.forget(unread.pid);}}}}
        exited
    }
    fn exited_with(&mut self,unreads:&[Unread],mut discover:impl FnMut(Messenger)->Option<Vec<u32>>)->Vec<Unread>{
        use windows::Win32::{Foundation::{ERROR_INVALID_PARAMETER,WAIT_OBJECT_0},System::Threading::{WaitForSingleObject,PROCESS_SYNCHRONIZE}};
        self.processes.retain(|pid,_|unreads.iter().any(|unread|unread.pid==*pid));self.targets.retain(|unread,_|unreads.contains(unread));
        let mut exited=Vec::new();
        for &unread in unreads{
            if unread.pid==0{if discover(unread.source).is_some_and(|pids|pids.is_empty()){exited.push(unread);}continue;}
            let process=self.processes.entry(unread.pid).or_default();
            if process.is_none(){
                match unsafe{OpenProcess(PROCESS_SYNCHRONIZE,false,unread.pid)}{
                    Ok(handle)=>*process=Some(unsafe{windows::core::Owned::new(handle)}),
                    Err(error)=>{if error.code()==windows::core::HRESULT::from_win32(ERROR_INVALID_PARAMETER.0){exited.push(unread);}continue;}
                }
            }
            if process.as_ref().is_some_and(|handle|unsafe{WaitForSingleObject(**handle,0)==WAIT_OBJECT_0}){exited.push(unread);}
        }
        exited
    }
}
fn process_error(error:windows::core::Error)->OpenError{
    if error.code()==windows::core::HRESULT::from_win32(windows::Win32::Foundation::ERROR_INVALID_PARAMETER.0){OpenError::Exited}else{OpenError::Unavailable}
}
fn check_process(target:Target)->Result<windows::core::Owned<windows::Win32::Foundation::HANDLE>,OpenError>{unsafe{
    use windows::Win32::{Foundation::{WAIT_OBJECT_0,WAIT_TIMEOUT},System::Threading::{WaitForSingleObject,PROCESS_SYNCHRONIZE}};
    let process=windows::core::Owned::new(OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION|PROCESS_SYNCHRONIZE,false,target.unread.pid).map_err(process_error)?);
    let started=process_started(*process).ok_or(OpenError::Unavailable)?;
    let state=WaitForSingleObject(*process,0);
    if started!=target.started || state==WAIT_OBJECT_0{return Err(OpenError::Exited);}
    if state!=WAIT_TIMEOUT{return Err(OpenError::Unavailable);}
    Ok(process)
}}
fn original_window_exists(unread:Unread)->bool{
    let window=HWND(unread.window as *mut _);
    unsafe{IsWindow(window).as_bool() && window_pid(window)==unread.pid}
}
fn resolve_open_target(target:Target,paths:&[String])->Result<Target,OpenError>{
    if !target.unread.source.adapter().native.strict_window || original_window_exists(target.unread){return Ok(target);}
    if Messenger::OFFICE.contains(&target.unread.source){
        if let Some(replacement)=super::desktop::rebuild_target(target,paths){
            wake_step(format!("原主窗口已重建 · {:#x} → {:#x}",target.unread.window,replacement.unread.window));
            return Ok(replacement);
        }
    }
    wake_step("原窗口已失效，无法确认唯一的替换主窗");
    Err(OpenError::Unavailable)
}

#[derive(Clone,Copy)]
pub struct OpenRequest {unread:Unread,target:Option<Target>,allow_tray:bool,shortcut:Option<KeyCombination>}
static OPEN:crate::resources::Lane=crate::resources::Lane::new("daozai-messenger-open",1);
impl OpenRequest {
    pub fn start(self,ctx:eframe::egui::Context)->Result<mpsc::Receiver<Result<Target,OpenError>>,OpenError>{
        let lease=OPEN.acquire().ok_or(OpenError::Busy)?;
        if self.unread.unidentified(){return Err(OpenError::Unidentified);}
        let (tx,rx)=mpsc::channel();
        lease.spawn(move||{let _=tx.send(self.run());ctx.request_repaint();}).ok_or(OpenError::Unavailable)?;
        Ok(rx)
    }
    fn run(self)->Result<Target,OpenError>{self.run_with_paths(&client_paths(self.unread.source))}
    pub(crate) fn run_with_paths(self,paths:&[String])->Result<Target,OpenError>{
        WAKE_STEPS.with(|steps|steps.borrow_mut().clear());
        let started=Instant::now();
        let head=format!("唤起 {} 账号 {} · 提醒窗口 {} · 允许托盘={}",
            self.unread.source.name(),self.unread.pid,describe_window(HWND(self.unread.window as *mut _)),self.allow_tray);
        let result=self.attempt(paths);
        let steps=WAKE_STEPS.with(|steps|std::mem::take(&mut *steps.borrow_mut()));
        let line=wake_line(&head,&steps,result.as_ref().err(),started.elapsed());
        #[cfg(test)] LAST_WAKE.with(|last|*last.borrow_mut()=line.clone());
        // 测试时不写，免得把模拟数据混进用户的真实诊断日志。
        if !cfg!(test){trace(line);}
        result
    }
    fn attempt(self,paths:&[String])->Result<Target,OpenError>{
        use windows::Win32::{Foundation::WAIT_OBJECT_0,System::Threading::WaitForSingleObject};
        let Some(target)=self.target else{
            wake_step("提醒未登记到账号进程");
            validate_unread_with(self.unread,client_processes)?;
            return Err(if self.unread.pid==0{OpenError::Unidentified}else{OpenError::Unavailable});
        };
        if target.unread!=self.unread{wake_step("登记的账号与提醒不一致");return Err(OpenError::Unavailable);}
        // 句柄保留到整个唤起结束，不能因提醒被关闭而提前允许进程号复用。
        let process=check_process(target).inspect_err(|error|wake_step(format!("账号进程检查未通过 {error:?}")))?;
        let target=resolve_open_target(target,paths)?;
        let adapter=self.unread.source.adapter().native;
        if !(adapter.ready)(target){wake_step("客户端尚未就绪");return Err(OpenError::Unavailable);}
        let result=if let Some(shortcut)=self.shortcut {
            crate::wechat::open_wechat(target.unread,paths,self.allow_tray,Some(shortcut)).map(|_|target)
        } else {
            (adapter.open)(target,paths,self.allow_tray)
        };
        if unsafe{WaitForSingleObject(*process,0)==WAIT_OBJECT_0}{wake_step("唤起过程中账号进程已退出");Err(OpenError::Exited)}else{result}
    }
}
fn validate_unread_with(unread:Unread,discover:impl FnMut(Messenger)->Option<Vec<u32>>)->Result<(),OpenError>{
    if Runtime::default().exited_with(&[unread],discover).contains(&unread){return Err(OpenError::Exited);}
    if unread.pid==0{return Err(OpenError::Unidentified);}Ok(())
}

#[cfg(test)]
pub(crate) fn open_unread_with_paths(unread:Unread,paths:&[String])->Result<(),OpenError>{
    let mut runtime=Runtime::default();
    if unread.pid!=0{runtime.track_unread(unread)?;}
    runtime.request(unread,&Settings::default()).run_with_paths(paths).map(|_|())
}

#[cfg(test)]
pub(crate) fn client_in_foreground(source:Messenger)->bool{unsafe{foreground_main_pid(source,&client_paths(source)).is_some()}}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn client_publishers_are_checked_against_the_actual_executable_name(){
        assert!(publisher_allowed("WXWork.exe","Tencent"));
        assert!(publisher_allowed("Feishu.exe","Beijing Feishu Technology Co., Ltd."));
        assert!(publisher_allowed("DingTalk.exe","Alibaba Group."));
        assert!(!publisher_allowed("Feishu.exe","Tencent"));
        assert!(!publisher_allowed("DingTalk.exe","Unknown Publisher"));
        assert!(!publisher_allowed("WXWorkHelper.exe","Tencent"));
    }
    use windows::{core::w,Win32::Foundation::{LRESULT,WPARAM}};
    #[test]
    fn taskbar_sources_follow_settings_and_cannot_supply_another_client_identity(){
        use std::{cell::Cell,rc::Rc};
        struct Source{dropped:Rc<Cell<bool>>,taken:Rc<Cell<usize>>}
        impl Drop for Source{fn drop(&mut self){self.dropped.set(true);}}
        impl TaskbarSource for Source{
            fn registered(&self)->bool{true}
            fn take(&self)->Vec<TaskbarNotice>{self.taken.set(self.taken.get()+1);vec![TaskbarNotice{pid:100,window:11,started:None},TaskbarNotice{pid:0,window:12,started:None}]}
            fn forget(&self,_:u32){}
        }
        let dropped=Rc::new(Cell::new(false));let taken=Rc::new(Cell::new(0));
        let mut runtime=Runtime{processes:HashMap::new(),targets:HashMap::new(),qq_choices:Vec::new(),taskbar:vec![TaskbarEntry{
            client:Messenger::Wechat,source:Some(Box::new(Source{dropped:dropped.clone(),taken:taken.clone()})),retry:None,status:String::new(),
        }]};
        let mut settings=Settings::default();settings.notifications=true;settings.wechat_notifications=true;
        let ctx=eframe::egui::Context::default();let events=runtime.poll_taskbar(&ctx,&settings);
        let messages=events.into_iter().filter_map(|event|if let TaskbarEvent::Message(unread,_)=event{Some(unread)}else{None}).collect::<Vec<_>>();
        assert_eq!(messages,[Unread{source:Messenger::Wechat,pid:100,window:11}]);
        settings.notifications=false;let events=runtime.poll_taskbar(&ctx,&settings);
        assert!(dropped.get());assert_eq!(taken.get(),1,"关闭总开关后不能继续取消息");
        assert!(events.iter().any(|event|matches!(event,TaskbarEvent::Status(Messenger::Wechat,status) if status.contains("总开关已关闭"))));
        settings.wechat_notifications=false;
        assert!(runtime.poll_taskbar(&ctx,&settings).iter().any(|event|matches!(event,TaskbarEvent::Status(Messenger::Wechat,status) if status.is_empty())));
    }
    #[test]
    fn qq_foreground_children_resolve_to_the_bound_account_without_using_the_remaining_account(){
        let mut runtime=Runtime::default();
        for pid in [100,200,300]{let unread=Unread{source:Messenger::Qq,pid,window:pid as isize};runtime.targets.insert(unread,Target{unread,started:1});}
        let accounts=runtime.targets.values().copied().collect::<Vec<_>>();
        let parents=HashMap::from([(101,100),(201,200),(301,300),(100,10),(200,10),(300,10)]);
        for (child,account) in [(101,100),(201,200),(301,300)]{assert_eq!(runtime.qq_account_pid(child,&accounts,&parents),Some(account));}
        assert_eq!(runtime.qq_account_pid(10,&accounts,&parents),None,"共同的管理进程不能猜成某个账号");
        let saved=runtime.targets.clone();runtime.targets.retain(|unread,_|unread.pid==100);
        assert_eq!(runtime.qq_account_pid(10,&accounts,&parents),None,"只有一个账号有岛上提醒时，也必须考虑其他正在运行的账号");runtime.targets=saved;
        runtime.targets.retain(|unread,_|unread.pid!=100);
        assert_eq!(runtime.qq_account_pid(101,&accounts,&parents),None,"原账号退出后不能转绑剩余账号");
    }
    #[test]
    fn qq_foreground_snapshot_requires_one_unchanged_registered_target(){
        let mut runtime=Runtime::default();
        let unread=Unread{source:Messenger::Qq,pid:100,window:51};
        let original=Target{unread,started:7};
        let replaced=Target{unread:Unread{window:52,..unread},..original};
        let recycled=Target{started:8,..original};
        runtime.targets.insert(unread,original);
        let parents=HashMap::from([(101,100)]);
        assert_eq!(runtime.qq_account_pid(101,&[original],&parents),Some(100));
        assert_eq!(runtime.qq_account_pid(101,&[replaced],&parents),None);
        assert_eq!(runtime.qq_account_pid(101,&[recycled],&parents),None);
        assert_eq!(runtime.qq_account_pid(101,&[original,replaced],&parents),None);
        runtime.targets.insert(replaced.unread,replaced);
        assert_eq!(runtime.qq_account_pid(101,&[original],&parents),None);
    }
    #[test]
    fn confirming_a_view_only_rearms_that_clients_account(){
        use std::{cell::RefCell,rc::Rc};
        struct Source{client:Messenger,seen:Rc<RefCell<Vec<(Messenger,u32)>>>}
        impl TaskbarSource for Source{
            fn registered(&self)->bool{true}
            fn take(&self)->Vec<TaskbarNotice>{vec![]}
            fn forget(&self,pid:u32){self.seen.borrow_mut().push((self.client,pid));}
        }
        let seen=Rc::new(RefCell::new(vec![]));let mut runtime=Runtime::default();
        for entry in &mut runtime.taskbar{entry.source=Some(Box::new(Source{client:entry.client,seen:seen.clone()}));}
        runtime.viewed_client(Messenger::Wechat,100);runtime.viewed_client(Messenger::DingTalk,0);runtime.viewed_client(Messenger::DingTalk,200);
        assert_eq!(*seen.borrow(),[(Messenger::Wechat,100),(Messenger::DingTalk,200)]);
    }
    #[test]
    fn wechat_wake_method_only_sends_a_configured_wechat_shortcut() {
        let runtime = Runtime::default();
        let mut settings = Settings::default();
        let wechat = Unread::of(Messenger::Wechat);
        assert!(!runtime.request(wechat,&settings).allow_tray);
        settings.wechat_tray_open = true;
        settings.wechat_wake_shortcut = "Ctrl+Alt+W".into();
        assert!(runtime.request(wechat,&settings).allow_tray);
        assert!(runtime.request(wechat,&settings).shortcut.is_none());
        settings.wechat_wake_method = WechatWakeMethod::Shortcut;
        assert!(runtime.request(wechat,&settings).shortcut.is_some());
        assert!(runtime.request(Unread::of(Messenger::Qq),&settings).shortcut.is_none());
        settings.wechat_tray_open = false;
        assert!(runtime.request(wechat,&settings).shortcut.is_none());
        settings.wechat_tray_open = true;
        settings.wechat_wake_shortcut = "unknown".into();
        let request = runtime.request(wechat,&settings);
        assert!(request.shortcut.is_none());
        assert!(request.allow_tray);
    }

    #[test]
    fn opening_clients_share_one_worker_slot_until_the_worker_finishes(){
        let (release,wait)=mpsc::channel();let (started,ready)=mpsc::channel();
        let lease=OPEN.acquire().unwrap();let worker=lease.spawn(move||{started.send(()).unwrap();let _=wait.recv();}).unwrap();
        ready.recv_timeout(Duration::from_secs(2)).unwrap();
        for source in Messenger::ALL{
            let result=OpenRequest{unread:Unread::of(source),target:None,allow_tray:true,shortcut:None}.start(eframe::egui::Context::default());
            assert!(matches!(result,Err(OpenError::Busy)),"各客户端必须共用上限");
        }
        release.send(()).unwrap();worker.join().unwrap();assert_eq!(OPEN.active(),0);
    }
    #[test]
    fn cached_targets_keep_client_namespaces_and_reject_mismatched_open_requests(){unsafe{
        use windows::Win32::System::Threading::GetCurrentProcess;
        let window=CreateWindowExW(WS_EX_TOOLWINDOW,w!("STATIC"),w!(""),WS_POPUP,-10000,-10000,10,10,None,None,None,None).unwrap();
        let target=|source|Target{unread:Unread{source,pid:std::process::id(),window:window.0 as isize},started:process_started(GetCurrentProcess()).unwrap()};
        let (wx,qq)=(target(Messenger::Wechat),target(Messenger::Qq));let mut runtime=Runtime::default();
        runtime.track(wx).unwrap();runtime.track(qq).unwrap();
        assert_eq!(runtime.request(wx.unread,&Settings::default()).target,Some(wx));
        assert_eq!(runtime.request(qq.unread,&Settings::default()).target,Some(qq));
        let wrong=OpenRequest{unread:wx.unread,target:Some(qq),allow_tray:true,shortcut:None}.run_with_paths(&[]);
        runtime.exited_with(&[wx.unread],|_|None);DestroyWindow(window).unwrap();
        assert_eq!(wrong,Err(OpenError::Unavailable));assert_eq!(runtime.targets.len(),1);assert!(runtime.targets.contains_key(&wx.unread));
    }}
    #[test]
    fn office_registration_keeps_the_verified_process_when_the_original_window_is_destroyed(){unsafe{
        use windows::Win32::System::{LibraryLoader::GetModuleHandleW,Threading::GetCurrentProcess};
        unsafe extern "system" fn proc(h:HWND,m:u32,w:WPARAM,l:LPARAM)->LRESULT{DefWindowProcW(h,m,w,l)}
        let class=w!("QtDaozaiRebuildQWindowIcon");
        let instance=GetModuleHandleW(None).unwrap().into();
        RegisterClassW(&WNDCLASSW{lpfnWndProc:Some(proc),hInstance:instance,lpszClassName:class,..Default::default()});
        let create=||CreateWindowExW(WINDOW_EX_STYLE(0x100),class,w!(""),WINDOW_STYLE(0x860f0000),-10000,-10000,800,600,None,None,instance,None).unwrap();
        let window=create();
        let target=Target{unread:Unread{source:Messenger::DingTalk,pid:std::process::id(),window:window.0 as isize},started:process_started(GetCurrentProcess()).unwrap()};
        DestroyWindow(window).unwrap();
        let window=create();
        let replacement=Target{unread:Unread{window:window.0 as isize,..target.unread},..target};
        let paths=[normalized(&std::env::current_exe().unwrap().to_string_lossy())];
        let mut runtime=Runtime::default();
        assert_eq!(runtime.register_taskbar(target.unread,None),Some(Unread::of(Messenger::DingTalk)),"缺少原闪动的代际证据时，不能把提醒显示为已确认账号");
        assert_eq!(runtime.register_taskbar(target.unread,Some(Target{started:target.started+1,..target})),None,"不能把旧进程的提醒交给复用 PID 的进程");
        assert_eq!(runtime.register_taskbar(target.unread,Some(target)),Some(target.unread),"窗口重建后仍可登记原进程代际");
        assert_eq!(runtime.request(target.unread,&Settings::default()).target,Some(target));
        assert_eq!(resolve_open_target(target,&paths),Ok(replacement));
        let ambiguous=create();
        assert_eq!(resolve_open_target(target,&paths),Err(OpenError::Unavailable),"同进程多个候选不能猜替换窗口");
        DestroyWindow(ambiguous).unwrap();
        assert_eq!(runtime.replace_opened(target.unread,Target{started:target.started+1,..replacement}),Err(OpenError::Unavailable));
        runtime.replace_opened(target.unread,replacement).unwrap();
        assert_eq!(runtime.targets.get(&target.unread),None);
        assert_eq!(runtime.targets.get(&replacement.unread),Some(&replacement));
        DestroyWindow(window).unwrap();
    }}
    #[test]
    fn hosted_chat_only_confirms_one_visible_verified_account(){unsafe{
        use windows::Win32::System::LibraryLoader::GetModuleHandleW;
        unsafe extern "system" fn proc(h:HWND,m:u32,w:WPARAM,l:LPARAM)->LRESULT{DefWindowProcW(h,m,w,l)}
        let instance=GetModuleHandleW(None).unwrap().into();
        let pid=std::process::id();
        let paths=[normalized(&std::env::current_exe().unwrap().to_string_lossy())];
        let class=w!("FocusWindow.Host");
        RegisterClassW(&WNDCLASSW{lpfnWndProc:Some(proc),hInstance:instance,lpszClassName:class,..Default::default()});
        let pane=w!("FocusWindow.Pane");
        RegisterClassW(&WNDCLASSW{lpfnWndProc:Some(proc),hInstance:instance,lpszClassName:pane,..Default::default()});
        for (source,client) in [(Messenger::Qq,w!("Chrome_WidgetWin_1")),(Messenger::Wechat,w!("WeChatMainWndForPC"))] {
            RegisterClassW(&WNDCLASSW{lpfnWndProc:Some(proc),hInstance:instance,lpszClassName:client,..Default::default()});
            let host=CreateWindowExW(WINDOW_EX_STYLE(0),class,w!(""),WS_OVERLAPPEDWINDOW,-10000,-10000,800,600,None,None,instance,None).unwrap();
            let _=ShowWindow(host,SW_SHOWNOACTIVATE);
            let child=||CreateWindowExW(WINDOW_EX_STYLE(0),client,w!(""),WS_CHILD|WS_VISIBLE,0,0,600,500,host,None,instance,None).unwrap();
            let first=child();
            let foreground=main_pid_at_window(host,source,&paths);
            let target=visible_main_window_of(pid,source,&paths);
            let untrusted=main_pid_at_window(host,source,&[]);
            let wrong=visible_main_window_of(pid+1,source,&paths);
            let second=child();
            let ambiguous=main_pid_at_window(host,source,&paths);
            let _=ShowWindow(second,SW_HIDE);
            let _=ShowWindow(first,SW_HIDE);
            let hidden=main_pid_at_window(host,source,&paths);
            let panel=|class|CreateWindowExW(WINDOW_EX_STYLE(0),class,w!(""),WS_CHILD|WS_VISIBLE,0,0,600,500,host,None,instance,None).unwrap();
            let embed=|parent|CreateWindowExW(WINDOW_EX_STYLE(0),client,w!(""),WS_CHILD|WS_VISIBLE,0,0,600,500,parent,None,instance,None).unwrap();
            let active=panel(pane);
            embed(active);
            let showing=main_pid_at_window(host,source,&paths);
            let other=panel(pane);
            SetWindowPos(other,HWND_TOP,0,0,0,0,SWP_NOACTIVATE|SWP_NOMOVE|SWP_NOSIZE).unwrap();
            let covered=main_pid_at_window(host,source,&paths);
            let blocked=visible_main_window_of(pid,source,&paths);
            embed(other);
            let top=main_pid_at_window(host,source,&paths);
            let _=ShowWindow(other,SW_HIDE);
            let _=ShowWindow(active,SW_HIDE);
            embed(panel(w!("STATIC")));
            let unrelated=main_pid_at_window(host,source,&paths);
            DestroyWindow(host).unwrap();
            assert_eq!(foreground,Some(pid));
            assert_eq!(target,Some(host));
            assert_eq!((untrusted,wrong,ambiguous,hidden),(None,None,None,None));
            assert_eq!((showing,covered,blocked,top,unrelated),(Some(pid),None,None,Some(pid),None));
        }
    }}

    #[test]
    fn embedded_main_host_lookup_preserves_hidden_and_covered_accounts(){unsafe{
        use windows::Win32::System::LibraryLoader::GetModuleHandleW;
        unsafe extern "system" fn proc(h:HWND,m:u32,w:WPARAM,l:LPARAM)->LRESULT{DefWindowProcW(h,m,w,l)}
        let instance=GetModuleHandleW(None).unwrap().into();
        let paths=[normalized(&std::env::current_exe().unwrap().to_string_lossy())];
        let pid=std::process::id();
        for class in [w!("FocusWindow.Host"),w!("FocusWindow.Pane"),w!("Qt51514QWindowIcon"),w!("TXGuiFoundation")]{
            RegisterClassW(&WNDCLASSW{lpfnWndProc:Some(proc),hInstance:instance,lpszClassName:class,..Default::default()});
        }
        for (source,client) in [(Messenger::Qq,w!("TXGuiFoundation")),(Messenger::Wechat,w!("Qt51514QWindowIcon"))]{
            let host=CreateWindowExW(WINDOW_EX_STYLE(0),w!("FocusWindow.Host"),w!(""),WS_OVERLAPPEDWINDOW,-10000,-10000,900,700,None,None,instance,None).unwrap();
            let panel=||CreateWindowExW(WINDOW_EX_STYLE(0),w!("FocusWindow.Pane"),w!(""),WS_CHILD|WS_VISIBLE,0,0,800,600,host,None,instance,None).unwrap();
            let pane=panel();
            let child=CreateWindowExW(WINDOW_EX_STYLE(0),client,w!(""),WS_CHILD|WS_VISIBLE,0,0,600,500,pane,None,instance,None).unwrap();
            let unread=Unread{source,pid,window:0};
            let wake=||hidden_chat_host(unread,&paths,true);
            let disabled=hidden_chat_host(unread,&paths,false);
            let hidden=wake();
            let stale=embedded_main_host(pid+1,source,&paths,true);
            let untrusted=embedded_main_host(pid,source,&[],true);
            let seen=main_pid_at_window(host,source,&paths);
            let visible=visible_main_window_of(pid,source,&paths);
            let _=ShowWindow(child,SW_HIDE);
            let inactive=wake();
            let _=ShowWindow(child,SW_SHOWNOACTIVATE);
            let cover=panel();
            SetWindowPos(cover,HWND_TOP,0,0,0,0,SWP_NOACTIVATE|SWP_NOMOVE|SWP_NOSIZE).unwrap();
            let blocked=wake();
            let _=ShowWindow(cover,SW_HIDE);
            let _=ShowWindow(host,SW_SHOWNOACTIVATE);
            let shown=visible_main_window_of(pid,source,&paths);
            let no_restore=wake();
            let _=ShowWindow(host,SW_SHOWMINNOACTIVE);
            let minimized=visible_main_window_of(pid,source,&paths);
            let minimized_seen=main_pid_at_window(host,source,&paths);
            let _=ShowWindow(cover,SW_SHOWNOACTIVATE);
            let uncertain=visible_main_window_of(pid,source,&paths);
            DestroyWindow(host).unwrap();
            assert_eq!(hidden,Some(host),"允许从托盘唤起时，应认出隐藏宿主里的唯一活动账号");
            assert_eq!(disabled,None,"关闭托盘唤起时不尝试显示隐藏的宿主");
            assert_eq!((stale,untrusted,seen,visible,inactive,blocked),(None,None,None,None,None,None));
            assert_eq!((shown,no_restore,minimized,minimized_seen),(Some(host),None,Some(host),None));
            assert_eq!(uncertain,None,"最小化时多个显示中的容器不能猜测账号");
        }
    }}

    #[test]
    fn embedded_child_with_old_title_bar_is_not_a_top_level_frame(){
        let style=(WS_CHILD|WS_SYSMENU|WS_MINIMIZEBOX).0;
        assert!(!frame_style("Chrome_WidgetWin_1",style,0));
        assert!(!frame_style("Qt51514QWindowIcon",style,0));
    }

    #[test]
    fn manual_foreground_accepts_only_the_original_office_accounts_rebuilt_main_window(){unsafe{
        use windows::Win32::System::{LibraryLoader::GetModuleHandleW,Threading::GetCurrentProcess};
        unsafe extern "system" fn proc(h:HWND,m:u32,w:WPARAM,l:LPARAM)->LRESULT{DefWindowProcW(h,m,w,l)}
        let instance=GetModuleHandleW(None).unwrap().into();
        let pid=std::process::id();
        let started=process_started(GetCurrentProcess()).unwrap();
        let paths=[normalized(&std::env::current_exe().unwrap().to_string_lossy())];
        for (client,class,title) in [
            (Messenger::Feishu,w!("Chrome_WidgetWin_1"),w!("飞书")),
            (Messenger::DingTalk,w!("StandardFrame_DingTalk"),w!("钉钉")),
            (Messenger::WeCom,w!("WeWorkWindow"),w!("企业微信")),
        ]{
            RegisterClassW(&WNDCLASSW{lpfnWndProc:Some(proc),hInstance:instance,lpszClassName:class,..Default::default()});
            let create=||{
                let window=CreateWindowExW(WINDOW_EX_STYLE(0),class,title,WS_OVERLAPPEDWINDOW,-10000,-10000,800,600,None,None,instance,None).unwrap();
                let _=ShowWindow(window,SW_SHOWNOACTIVATE);
                window
            };
            let old=create();
            let original=Target{unread:Unread{source:client,pid,window:old.0 as isize},started};
            let mut runtime=Runtime::default();
            assert_eq!(runtime.foreground_at(old,client,&paths),None,"没有原账号登记时不得认领前台窗口");
            assert_eq!(runtime.register_taskbar(original.unread,Some(original)),Some(original.unread));
            assert_eq!(runtime.foreground_at(old,client,&paths),Some(pid));
            let rebuilt=create();
            assert_eq!(runtime.foreground_at(rebuilt,client,&paths),None,"原窗口仍在时不得把另一个主窗当成重建");
            DestroyWindow(old).unwrap();
            let extra=create();
            assert_eq!(runtime.foreground_at(rebuilt,client,&paths),None,"同进程多个合格候选时保留提醒");
            DestroyWindow(extra).unwrap();
            let popup=CreateWindowExW(WS_EX_TOOLWINDOW,class,title,WS_VISIBLE|WS_POPUP,-10000,-10000,800,600,None,None,instance,None).unwrap();
            assert_eq!(runtime.foreground_at(popup,client,&paths),None,"同进程的辅助窗不能触发清理");
            DestroyWindow(popup).unwrap();
            let _=ShowWindow(rebuilt,SW_SHOWMINNOACTIVE);
            assert_eq!(runtime.foreground_at(rebuilt,client,&paths),None,"新窗口仍最小化时保留提醒");
            let _=ShowWindow(rebuilt,SW_SHOWNOACTIVATE);
            assert_eq!(runtime.foreground_at(rebuilt,client,&paths),Some(pid),"原账号唯一的新主窗可确认查看");
            assert_eq!(runtime.request(original.unread,&Settings::default()).target,Some(original),"确认查看不应改写已登记的原提醒");
            let other=Target{unread:Unread{pid:pid+1,..original.unread},..original};
            runtime.targets.remove(&original.unread);
            runtime.targets.insert(other.unread,other);
            assert_eq!(runtime.foreground_at(rebuilt,client,&paths),None,"前台的新窗口不能清另一个账号");
            runtime.targets.insert(original.unread,Target{started:started+1,..original});
            assert_eq!(runtime.foreground_at(rebuilt,client,&paths),None,"相同 PID 的新进程不能清旧提醒");
            DestroyWindow(rebuilt).unwrap();
        }
    }}
    fn open_qq_target(target:Target)->Result<(),String>{
        OpenRequest{unread:target.unread,target:Some(target),allow_tray:true,shortcut:None}.run().map(|_|()).map_err(|error|error.message(target.unread.source))
    }
    struct ClientProcess(std::process::Child);
    impl ClientProcess {
        fn new()->Self{
            use std::os::windows::process::CommandExt;
            let child=std::process::Command::new("powershell.exe")
                .args(["-NoProfile","-NonInteractive","-WindowStyle","Hidden","-Command","[System.Threading.Thread]::Sleep(60000)"])
                .stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null())
                .creation_flags(0x08000000).spawn().unwrap();
            Self(child)
        }
        fn exit(&mut self){self.0.kill().unwrap();self.0.wait().unwrap();}
    }
    impl Drop for ClientProcess {
        fn drop(&mut self){let _=self.0.kill();let _=self.0.wait();}
    }
    fn qq_target(pid:u32)->Target{Target{unread:crate::app::Unread{source:crate::app::Messenger::Qq,pid,window:pid as isize},started:u64::from(pid)}}
    #[test]
    fn qq_open_regression_unknown_click_after_an_account_exits(){
        let (a,b)=(qq_target(100),qq_target(200));
        let mut history=AccountHistory::new(Messenger::Qq);
        history.observe(10,Some(vec![a,b]));
        history.observe(20,Some(vec![a,b]));
        assert_eq!(history.target(1,15,|_|true),None);
        let unknown=Unread::of(Messenger::Qq);
        let mut runtime=Runtime::default();
        history.observe(30,Some(vec![b]));
        assert!(runtime.exited_with(&[unknown],|_|Some(vec![b.unread.pid])).is_empty());
        let click=runtime.request(unknown,&Settings::default()).start(Default::default());
        assert!(matches!(click,Err(OpenError::Unidentified)),"旧提醒不能启动唤起剩余账号的后台任务");
    }
    #[test]
    fn qq_notifications_bind_only_to_the_stable_account_at_creation(){
        let a=qq_target(100);let mut accounts=AccountHistory::new(Messenger::Qq);
        accounts.observe(10_000_000,Some(vec![a]));accounts.observe(20_000_000,Some(vec![a]));
        assert_eq!(accounts.target(1,15_000_000,|_|true),Some(a));
        assert_eq!(accounts.target(2,9_000_000,|_|true),None,"启动前历史通知不能绑定当前账号");
        assert_eq!(accounts.target(3,21_000_000,|_|true),None,"超出观察时间的通知不能猜账号");
        accounts.observe(60_000_000,Some(vec![a]));
        assert_eq!(accounts.target(4,30_000_000,|_|true),None,"长时间暂停后不能绑定遗漏期间的通知");
    }
    #[test]
    fn qq_notifications_never_rebind_after_other_accounts_exit(){
        let (a,b,c)=(qq_target(100),qq_target(200),qq_target(300));let mut accounts=AccountHistory::new(Messenger::Qq);
        accounts.observe(10_000_000,Some(vec![a,b,c]));accounts.observe(20_000_000,Some(vec![b,c]));
        assert_eq!(accounts.target(1,15_000_000,|_|true),None);
        accounts.observe(30_000_000,Some(vec![c]));accounts.observe(40_000_000,Some(vec![c]));
        assert_eq!(accounts.target(1,15_000_000,|_|panic!("旧通知不能重新识别")),None);
        assert_eq!(accounts.target(2,15_000_000,|_|true),None,"延迟送达的旧通知不能绑定剩余账号");
        assert_eq!(accounts.target(3,35_000_000,|_|true),Some(c),"剩余账号的新通知可以正常绑定");
    }
    #[test]
    fn qq_notification_updates_never_rebind_after_account_changes(){
        let (a,b)=(qq_target(100),qq_target(200));let mut accounts=AccountHistory::new(Messenger::Qq);
        accounts.observe(10_000_000,Some(vec![a]));accounts.observe(20_000_000,Some(vec![a]));
        assert_eq!(accounts.target(1,15_000_000,|_|true),Some(a));
        accounts.observe(30_000_000,Some(vec![b]));accounts.observe(40_000_000,Some(vec![b]));
        assert_eq!(accounts.target(1,15_000_000,|_|panic!("正文更新不能改绑")),None,"账号变化后保留未识别消息，不能错开或丢弃新账号的更新");
        assert_eq!(accounts.target(1,35_000_000,|_|true),Some(b),"通知编号复用时必须重新匹配创建时间");
        accounts.retain(|_,_|false);assert!(accounts.targets.is_empty());
        accounts.observe(50_000_000,Some(vec![Target{started:b.started+1,..b}]));
        assert_eq!(accounts.target(2,45_000_000,|_|true),None,"进程号和窗口号相同也不能忽略进程重启");
    }
    #[test]
    fn qq_failed_observations_and_ambiguous_tray_hosts_remain_unidentified(){
        let a=qq_target(100);let mut accounts=AccountHistory::new(Messenger::Qq);
        accounts.observe(10_000_000,Some(vec![a]));accounts.observe(20_000_000,None);
        assert_eq!(accounts.target(1,15_000_000,|_|true),None);
        accounts.observe(30_000_000,Some(vec![a]));accounts.observe(40_000_000,Some(vec![a]));
        assert_eq!(accounts.target(2,35_000_000,|_|false),None,"同宿主有多个图标时不能绑定");
        assert_eq!(accounts.target(2,35_000_000,|_|panic!("图标减少后也不能改绑旧通知")),None);
    }
    #[test]
    fn qq_account_observation_tracks_the_original_native_window(){unsafe{
        use windows::Win32::System::LibraryLoader::GetModuleHandleW;
        unsafe extern "system" fn proc(h:HWND,m:u32,w:WPARAM,l:LPARAM)->LRESULT{DefWindowProcW(h,m,w,l)}
        let instance=GetModuleHandleW(None).unwrap().into();
        RegisterClassW(&WNDCLASSW{lpfnWndProc:Some(proc),hInstance:instance,lpszClassName:w!("Chrome_WidgetWin_1"),..Default::default()});
        let window=CreateWindowExW(WINDOW_EX_STYLE(0),w!("Chrome_WidgetWin_1"),w!(""),WS_OVERLAPPEDWINDOW,0,0,400,500,None,None,instance,None).unwrap();
        let paths=[normalized(&std::env::current_exe().unwrap().to_string_lossy())];
        let found=crate::messenger::qq::accounts(&paths).unwrap();let mut monitor=Runtime::default();
        let target=found[0];let tracked=monitor.track(target).is_ok();
        let reused=monitor.track(Target{started:target.started+1,..target}).is_ok();
        let restarted=open_qq_target(Target{started:target.started+1,..target});
        let scan_at=Instant::now();let icons=host_icons(&[(target.unread.pid,window)],target.unread.pid);
        println!("未注册图标的完整托盘扫描耗时：{:?}",scan_at.elapsed());
        DestroyWindow(window).unwrap();
        assert_eq!(found.len(),1);assert_eq!(target.unread.window,window.0 as isize);assert!(tracked);
        assert!(!reused,"不同代进程不能沿用旧通知");assert!(!monitor.track(target).is_ok(),"原窗口销毁后不能改选其他窗口");
        assert_eq!(restarted,Err("QQ 账号已退出".into()));assert!(icons.is_empty());
        monitor.exited(&[]);assert!(monitor.targets.is_empty());
    }}
    #[test]
    fn unidentified_qq_reminders_never_choose_remaining_accounts(){
        let unread=crate::app::Unread::of(crate::app::Messenger::Qq);
        for pids in [Some(vec![100,200,300]),Some(vec![200,300]),Some(vec![300]),None]{
            assert_eq!(validate_unread_with(unread,|_|pids.clone()).map_err(|error|error.message(unread.source)),Err("暂时无法确认此 QQ 消息的账号".into()));
        }
        assert_eq!(validate_unread_with(unread,|_|Some(Vec::new())).map_err(|error|error.message(unread.source)),Err("QQ 账号已退出".into()));
    }
    #[test]
    fn exited_accounts_report_their_status_even_when_other_accounts_remain(){
        use crate::app::{Messenger,Unread};
        for source in Messenger::ALL{
            let mut clients=[ClientProcess::new(),ClientProcess::new(),ClientProcess::new()];
            let unread=Unread{source,pid:clients[0].0.id(),window:0};
            assert!(validate_unread_with(unread,|_|panic!("不能改选其他账号")).is_ok());
            clients[0].exit();
            assert_eq!(validate_unread_with(unread,|_|panic!("不能改选其他账号")),Err(OpenError::Exited));
            for client in &mut clients[1..]{assert!(client.0.try_wait().unwrap().is_none());}
        }
    }
    #[test]
    fn qq_unreads_never_show_hidden_helpers(){unsafe{
        use crate::app::{Messenger,Unread};
        let window=CreateWindowExW(WS_EX_TOOLWINDOW,w!("STATIC"),w!(""),WS_POPUP,0,0,10,10,None,None,None,None).unwrap();
        let paths=[normalized(&std::env::current_exe().unwrap().to_string_lossy())];
        let results=[0,std::process::id()].map(|pid|open_unread_with_paths(Unread{source:Messenger::Qq,pid,window:window.0 as isize},&paths));
        let visible=IsWindowVisible(window).as_bool();DestroyWindow(window).unwrap();
        assert!(!visible && results.iter().all(Result::is_err),"不能显示辅助窗口或改为唤起其他 QQ");
    }}
    #[test]
    fn wake_attempts_record_the_target_route_and_result_without_titles(){unsafe{
        use crate::app::{Messenger,Unread};
        let window=CreateWindowExW(WS_EX_TOOLWINDOW,w!("STATIC"),w!("聊天对象的名字"),WS_POPUP,0,0,10,10,None,None,None,None).unwrap();
        let paths=[normalized(&std::env::current_exe().unwrap().to_string_lossy())];
        let pid=std::process::id();
        assert!(open_unread_with_paths(Unread{source:Messenger::Qq,pid,window:window.0 as isize},&paths).is_err());
        let line=LAST_WAKE.with(|last|last.borrow().clone());
        DestroyWindow(window).unwrap();
        assert!(line.starts_with(&format!("唤起 QQ 账号 {pid} · 提醒窗口 {:#x} Static 隐藏",window.0 as usize)),"记录目标账号与提醒窗口当时的状态：{line}");
        assert!(line.contains("→ 客户端尚未就绪 →"),"记录停在哪一步：{line}");
        assert!(line.contains("结果:失败 Unavailable") && line.contains("用时"),"记录结果与耗时：{line}");
        assert!(!line.contains("聊天对象的名字"),"不能记录窗口标题");
        assert_eq!(WAKE_STEPS.with(|steps|steps.borrow().len()),0,"每次唤起结束后清空步骤，不串到下一次");
    }}
    #[test]
    fn wake_line_reports_success_and_steps_in_order(){
        let ok=wake_line("唤起 钉钉 账号 7",&["切前台 0x1 StandardFrame_DingTalk 进程 7".into(),"系统已接受".into()],None,Duration::from_millis(12));
        assert_eq!(ok,"唤起 钉钉 账号 7 → 切前台 0x1 StandardFrame_DingTalk 进程 7 → 系统已接受 → 结果:已发出打开请求 用时12ms");
        let failed=wake_line("唤起 微信 账号 9",&[],Some(&OpenError::Failed("未能唤起微信（T3）".into())),Duration::ZERO);
        assert!(failed.contains("→ - →") && failed.contains("失败 Failed(\"未能唤起微信（T3）\")"));
    }
    #[test]
    fn exited_messenger_accounts_are_removed_individually(){
        use crate::app::{Messenger,Unread};
        for source in Messenger::ALL{
            let mut clients=[ClientProcess::new(),ClientProcess::new(),ClientProcess::new()];
            let mut unreads=clients.iter().map(|client|Unread{source,pid:client.0.id(),window:0}).collect::<Vec<_>>();
            let mut monitor=Runtime::default();
            assert!(monitor.exited_with(&unreads,|_|panic!("已知账号只检查对应进程")).is_empty());
            for index in [1,0,2]{
                let closed=Unread{source,pid:clients[index].0.id(),window:0};clients[index].exit();
                assert_eq!(monitor.exited_with(&unreads,|_|panic!("不能依靠其他账号是否存在来清理")),[closed]);
                unreads.retain(|unread|*unread!=closed);
                assert!(monitor.exited_with(&unreads,|_|None).is_empty());
            }
            assert!(monitor.processes.is_empty(),"未读清空后应释放进程句柄");
        }
    }
    #[test]
    fn reminders_clear_when_the_client_exits_before_the_first_check(){
        use crate::app::{Messenger,Unread};
        for source in Messenger::ALL{
            let mut client=ClientProcess::new();
            let unread=Unread{source,pid:client.0.id(),window:0};
            client.exit();drop(client);
            let mut monitor=Runtime::default();
            assert_eq!(monitor.exited(&[unread]),[unread]);
        }
    }
    #[test]
    fn unknown_messenger_accounts_clear_only_after_the_whole_client_exits(){
        use crate::app::{Messenger,Unread};
        for source in Messenger::ALL{
            let unread=Unread::of(source);let mut monitor=Runtime::default();
            assert!(monitor.exited_with(&[unread],|_|Some(vec![100,200])).is_empty());
            assert!(monitor.exited_with(&[unread],|_|Some(vec![200])).is_empty());
            assert!(monitor.exited_with(&[unread],|_|None).is_empty(),"无法确认客户端状态时保留提醒");
            assert_eq!(monitor.exited_with(&[unread],|_|Some(Vec::new())),[unread]);
        }
    }
    #[test]
    fn messenger_reminders_survive_hidden_or_destroyed_windows(){unsafe{
        use crate::app::{Messenger,Unread};
        let mut monitor=Runtime::default();
        for source in Messenger::ALL{
            let window=CreateWindowExW(WS_EX_TOOLWINDOW,w!("STATIC"),w!(""),WS_POPUP,-10000,-10000,10,10,None,None,None,None).unwrap();
            let unread=Unread{source,pid:std::process::id(),window:window.0 as isize};
            let hidden=monitor.exited(&[unread]);DestroyWindow(window).unwrap();
            assert!(hidden.is_empty(),"缩到托盘时应保留未读");
            assert!(monitor.exited(&[unread]).is_empty(),"窗口关闭、进程仍在时应保留未读");
        }
    }}

}
