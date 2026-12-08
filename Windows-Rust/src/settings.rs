use crate::win::wide;
use std::{cell::{Cell, RefCell}, fs, io::Write, mem::{size_of, zeroed}, path::PathBuf, ptr::null};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::{GetStockObject, ScreenToClient, DEFAULT_GUI_FONT},
    System::LibraryLoader::GetModuleHandleW,
    UI::{Controls::*, Controls::Dialogs::*, Input::KeyboardAndMouse::EnableWindow, WindowsAndMessaging::*},
};

const LIST: usize = 100;
const SAVE: usize = 101;
const CANCEL: usize = 102;
const BROWSE: usize = 110;
const EDIT: usize = 120;
const STATIC_BLACK_RECT: u32 = 0x0004;
const KEYS: [&str; 4] = ["path1", "args1", "path2", "args2"];
thread_local! { static WINDOW: Cell<HWND> = const { Cell::new(0) }; }

struct App {
    label: String,
    text: String,
}

fn split_ini(text: &str) -> (String, Vec<App>) {
    let mut prefix = String::new();
    let mut apps: Vec<App> = Vec::new();
    let mut in_app = false;
    for line in text.trim_start_matches('\u{feff}').split_inclusive('\n') {
        let trimmed = line.trim();
        if let Some(name) = trimmed.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            in_app = !name.trim().eq_ignore_ascii_case("launcher");
            if in_app {
                apps.push(App { label: name.trim().into(), text: String::new() });
            }
        }
        if in_app {
            let app = apps.last_mut().unwrap();
            if let Some((key, value)) = trimmed.split_once('=') {
                if key.trim().eq_ignore_ascii_case("label") && !value.trim().is_empty() {
                    app.label = value.trim().into();
                }
            }
            app.text.push_str(line);
        } else {
            prefix.push_str(line);
        }
    }
    (prefix, apps)
}

fn field(line: &str, key: &str) -> bool {
    line.split_once('=').is_some_and(|(k, _)| k.trim().eq_ignore_ascii_case(key))
}

fn set_field(text: &mut String, key: &str, value: &str, eol: &str) {
    let mut found = false;
    let mut output = String::new();
    for line in text.split_inclusive('\n') {
        if field(line, key) {
            output.push_str(&format!("{key} = {value}{eol}"));
            found = true;
        } else {
            output.push_str(line);
        }
    }
    if !found && !value.is_empty() {
        if !output.ends_with('\n') { output.push_str(eol); }
        output.push_str(&format!("{key} = {value}{eol}"));
    }
    *text = output;
}

struct Editor {
    owner: HWND,
    path: PathBuf,
    original: String,
    prefix: String,
    apps: Vec<App>,
    list: HWND,
    marker: HWND,
    edits: [HWND; 4],
    selected: Option<usize>,
    drag: Option<usize>,
    drag_msg: u32,
}

impl Editor {
    fn drop_slot(&self, mut cursor: POINT, scroll: bool) -> Option<(usize, i32, i32)> {
        unsafe {
            let screen = cursor;
            ScreenToClient(self.list, &mut cursor);
            let mut client: RECT = zeroed();
            GetClientRect(self.list, &mut client);
            if cursor.x < 0 || cursor.x >= client.right { return None; }
            if scroll && (cursor.y < 0 || cursor.y >= client.bottom) {
                // The native drag-list helper scrolls when the pointer leaves vertically.
                LBItemFromPt(self.list, screen, 1);
            }
            if cursor.y < 0 || cursor.y >= client.bottom { return None; }
            let first = SendMessageW(self.list, LB_GETTOPINDEX, 0, 0);
            if first < 0 { return None; }
            let mut last_bottom = None;
            for index in first as usize..self.apps.len() {
                let mut row: RECT = zeroed();
                if SendMessageW(self.list, LB_GETITEMRECT, index, &mut row as *mut RECT as isize) < 0 {
                    return None;
                }
                if row.top >= client.bottom { return None; }
                if cursor.y < row.bottom {
                    let after = cursor.y >= row.top + (row.bottom - row.top) / 2;
                    let y = if after { row.bottom } else { row.top };
                    return Some((index + after as usize, y, client.right));
                }
                last_bottom = Some(row.bottom);
            }
            last_bottom.map(|y| (self.apps.len(), y, client.right))
        }
    }

    fn show_marker(&self, slot: Option<(usize, i32, i32)>) {
        unsafe {
            if let Some((_, y, width)) = slot {
                let mut client: RECT = zeroed();
                GetClientRect(self.list, &mut client);
                let y = (y - 1).clamp(0, (client.bottom - 3).max(0));
                SetWindowPos(self.marker, HWND_TOP, 1, y, (width - 2).max(1), 3,
                    SWP_NOACTIVATE | SWP_SHOWWINDOW);
            } else {
                ShowWindow(self.marker, SW_HIDE);
            }
        }
    }

    fn capture(&mut self) {
        let Some(index) = self.selected else { return; };
        let eol = if self.original.contains("\r\n") { "\r\n" } else { "\n" };
        for (key, edit) in KEYS.into_iter().zip(self.edits) {
            let value = read_text(edit);
            let app = &mut self.apps[index];
            let old = app.text.lines().rev().find(|line| field(line,key))
                .and_then(|line| line.split_once('=')).map_or("", |(_, value)| value.trim());
            if value.trim() != old { set_field(&mut app.text, key, value.trim(), eol); }
        }
    }

    fn select(&mut self, index: usize) {
        self.selected = (index < self.apps.len()).then_some(index);
        for (key, edit) in KEYS.into_iter().zip(self.edits) {
            let value = self.apps.get(index).and_then(|app| app.text.lines().rev()
                .find(|line| field(line, key))).and_then(|line| line.split_once('='))
                .map_or("", |(_, value)| value.trim());
            unsafe { SetWindowTextW(edit, wide(value).as_ptr()); EnableWindow(edit, i32::from(self.selected.is_some())); }
        }
    }

    fn fill_list(&mut self, index: usize) {
        unsafe {
            SendMessageW(self.list, LB_RESETCONTENT, 0, 0);
            for app in &self.apps {
                SendMessageW(self.list, LB_ADDSTRING, 0, wide(&app.label).as_ptr() as isize);
            }
            SendMessageW(self.list, LB_SETCURSEL, index, 0);
        }
        self.select(index);
    }

    fn save(&mut self) -> Result<(), String> {
        self.capture();
        if fs::read_to_string(&self.path).map_err(|e| e.to_string())? != self.original {
            return Err("The INI changed on disk. Close Settings and open it again before saving.".into());
        }
        let eol = if self.original.contains("\r\n") { "\r\n" } else { "\n" };
        let mut output = String::new();
        if self.original.starts_with('\u{feff}') { output.push('\u{feff}'); }
        output.push_str(&self.prefix);
        for app in &self.apps {
            if !output.is_empty() && !output.ends_with('\n') { output.push_str(eol); }
            output.push_str(&app.text);
        }
        let temp = self.path.with_extension(format!("ini.{}.tmp", std::process::id()));
        let mut file = fs::OpenOptions::new().write(true).create_new(true).open(&temp)
            .map_err(|e| e.to_string())?;
        let written = file.write_all(output.as_bytes());
        drop(file);
        written.and_then(|_| fs::rename(&temp, &self.path)).map_err(|e| {
            let _ = fs::remove_file(&temp);
            e.to_string()
        })
    }
}

fn read_text(hwnd: HWND) -> String {
    unsafe {
        let mut buffer = vec![0u16; GetWindowTextLengthW(hwnd) as usize + 1];
        let len = GetWindowTextW(hwnd, buffer.as_mut_ptr(), buffer.len() as i32);
        String::from_utf16_lossy(&buffer[..len as usize])
    }
}

fn browse(owner: HWND, edit: HWND) {
    let mut file = [0u16; 32768];
    let filter = wide("Applications and shortcuts\0*.exe;*.lnk\0All files\0*.*\0");
    unsafe {
        let mut dialog: OPENFILENAMEW = zeroed();
        dialog.lStructSize = size_of::<OPENFILENAMEW>() as u32;
        dialog.hwndOwner = owner;
        dialog.lpstrFilter = filter.as_ptr();
        dialog.lpstrFile = file.as_mut_ptr();
        dialog.nMaxFile = file.len() as u32;
        dialog.Flags = OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR;
        if GetOpenFileNameW(&mut dialog) != 0 { SetWindowTextW(edit, file.as_ptr()); }
    }
}

pub fn show(owner: HWND, path: PathBuf) -> Result<(), String> {
    let existing = WINDOW.get();
    if existing != 0 {
        unsafe { SetForegroundWindow(existing); }
        return Ok(());
    }
    let original = fs::read_to_string(&path).map_err(|e| e.to_string())?;
    let (prefix, apps) = split_ini(&original);
    let class_name = wide("JamieJets.PSXLauncher.Settings");
    unsafe {
        let instance = GetModuleHandleW(null());
        let class = WNDCLASSW {
            lpfnWndProc: Some(window_proc), hInstance: instance,
            lpszClassName: class_name.as_ptr(), hCursor: LoadCursorW(0, IDC_ARROW),
            hbrBackground: 6, ..zeroed()
        };
        RegisterClassW(&class);
        let hwnd = CreateWindowExW(WS_EX_CONTROLPARENT, class_name.as_ptr(), wide("PSX Launcher Settings").as_ptr(),
            WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU, CW_USEDEFAULT, CW_USEDEFAULT, 730, 330, owner, 0, instance, null());
        if hwnd == 0 { return Err("Could not open Settings.".into()); }
        let control = |kind: &str, title: &str, style: u32, x, y, w, h, id: usize| {
            let child = CreateWindowExW(0, wide(kind).as_ptr(), wide(title).as_ptr(), WS_CHILD | WS_VISIBLE | style,
                x,y,w,h,hwnd,id as isize,instance,null());
            SendMessageW(child, WM_SETFONT, GetStockObject(DEFAULT_GUI_FONT) as usize, 1);
            child
        };
        control("STATIC", "Apps — drag to reorder", 0, 15, 13, 190, 22, 0);
        let list = control("LISTBOX", "", WS_BORDER | WS_VSCROLL | WS_TABSTOP | LBS_NOTIFY as u32, 15, 40, 190, 209, LIST);
        let marker = CreateWindowExW(0, wide("STATIC").as_ptr(), null(),
            WS_CHILD | STATIC_BLACK_RECT, 0, 0, 0, 0, list, 0, instance, null());
        let mut edits = [0; 4];
        for (index, label) in ["App 1 path", "Arguments 1", "App 2 path", "Arguments 2"].into_iter().enumerate() {
            let y = 16 + index as i32 * 51;
            control("STATIC", label, 0, 220, y, 150, 18, 0);
            edits[index] = control("EDIT", "", WS_BORDER | WS_TABSTOP | ES_AUTOHSCROLL as u32, 220, y+20, 395, 24, EDIT+index);
            if index % 2 == 0 {
                control("BUTTON", "Browse...", WS_TABSTOP, 620, y+20, 82, 24, BROWSE+index);
            }
        }
        control("BUTTON", "Save", WS_TABSTOP | BS_DEFPUSHBUTTON as u32, 535, 229, 80, 26, SAVE);
        control("BUTTON", "Cancel", WS_TABSTOP, 620, 229, 82, 26, CANCEL);
        let mut editor = Box::new(RefCell::new(Editor {
            owner, path, original, prefix, apps, list, marker, edits, selected: None, drag: None,
            drag_msg: RegisterWindowMessageW(DRAGLISTMSGSTRING),
        }));
        MakeDragList(list);
        editor.get_mut().fill_list(0);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, Box::into_raw(editor) as isize);
        WINDOW.set(hwnd);
        ShowWindow(hwnd, SW_SHOW);
        SetForegroundWindow(hwnd);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splitting_keeps_launcher_settings_and_whole_app_blocks() {
        let (prefix, apps) = split_ini("\u{feff}[Launcher]\r\nx = 42\r\n\r\n[Simlink]\r\nlabel = SimLink\r\nhidden1 = true\r\n[PSX]\r\n; comment");
        assert_eq!(prefix, "[Launcher]\r\nx = 42\r\n\r\n");
        assert_eq!(apps[0].label, "SimLink");
        assert_eq!(apps[0].text, "[Simlink]\r\nlabel = SimLink\r\nhidden1 = true\r\n");
        assert_eq!(apps[1].text, "[PSX]\r\n; comment");
    }

    #[test]
    fn editing_args_preserves_unrelated_values_and_comments() {
        let mut text = String::from("[PSX]\r\n# args1 = comment\r\nhidden1 = true\r\nargs1 = old\r\n");
        set_field(&mut text, "args1", "--headless", "\r\n");
        set_field(&mut text, "args2", "--test", "\r\n");
        assert_eq!(text, "[PSX]\r\n# args1 = comment\r\nhidden1 = true\r\nargs1 = --headless\r\nargs2 = --test\r\n");
    }
}

pub fn handle_dialog_message(msg: &MSG) -> bool {
    let hwnd = WINDOW.get();
    if hwnd == 0 { return false; }
    unsafe { (msg.hwnd == hwnd || IsChild(hwnd, msg.hwnd) != 0) && IsDialogMessageW(hwnd, msg) != 0 }
}

unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut RefCell<Editor>;
        if ptr.is_null() { return DefWindowProcW(hwnd, msg, w, l); }
        if msg == WM_NCDESTROY {
            WINDOW.set(0);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            drop(Box::from_raw(ptr));
            return DefWindowProcW(hwnd, msg, w, l);
        }
        let Ok(mut editor) = (*ptr).try_borrow_mut() else { return DefWindowProcW(hwnd, msg, w, l); };
        if msg == editor.drag_msg && msg != 0 {
            let info = &*(l as *const DRAGLISTINFO);
            return match info.uNotification {
                DL_BEGINDRAG => {
                    let index = LBItemFromPt(editor.list, info.ptCursor, 0);
                    if index < 0 { return 0; }
                    editor.drag = Some(index as usize);
                    editor.show_marker(editor.drop_slot(info.ptCursor, false));
                    1
                }
                DL_DRAGGING => {
                    let slot = editor.drop_slot(info.ptCursor, true);
                    editor.show_marker(slot);
                    if slot.is_some() { DL_MOVECURSOR as isize } else { 0 }
                }
                DL_DROPPED => {
                    let slot = editor.drop_slot(info.ptCursor, false);
                    editor.show_marker(None);
                    if let (Some(from), Some((slot, _, _))) = (editor.drag.take(), slot) {
                        let index = slot - (from < slot) as usize;
                        if from != index {
                            editor.capture();
                            let app = editor.apps.remove(from);
                            editor.apps.insert(index, app);
                            editor.fill_list(index);
                        }
                    }
                    0
                }
                DL_CANCELDRAG => { editor.drag = None; editor.show_marker(None); 0 }
                _ => 0,
            };
        }
        if msg == WM_COMMAND {
            match w & 0xffff {
                LIST if (w >> 16) & 0xffff == LBN_SELCHANGE as usize => {
                    let index = SendMessageW(editor.list, LB_GETCURSEL, 0, 0);
                    if index >= 0 { editor.capture(); editor.select(index as usize); }
                }
                SAVE | 1 => match editor.save() {
                    Ok(()) => {
                        PostMessageW(editor.owner, crate::WM_RELOAD_SETTINGS, 0, 0);
                        PostMessageW(hwnd, WM_CLOSE, 0, 0);
                    }
                    Err(error) => {
                        drop(editor);
                        MessageBoxW(hwnd, wide(&error).as_ptr(), wide("Cannot save settings").as_ptr(), MB_OK | MB_ICONERROR);
                    }
                },
                CANCEL | 2 => { PostMessageW(hwnd, WM_CLOSE, 0, 0); }
                id if id == BROWSE || id == BROWSE + 2 => {
                    let edit = editor.edits[id - BROWSE];
                    if editor.selected.is_some() {
                        drop(editor);
                        browse(hwnd, edit);
                    }
                }
                _ => {}
            }
            return 0;
        }
        drop(editor);
        DefWindowProcW(hwnd, msg, w, l)
    }
}
