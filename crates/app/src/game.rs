//! The game's window: where it is, whether the player is in it, and what it shows.

use windows::core::PWSTR;
use windows::Win32::Foundation::{CloseHandle, HWND, POINT, RECT};
use windows::Win32::Graphics::Gdi::{
    BitBlt, ClientToScreen, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, GetDC, GetDIBits,
    ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, SRCCOPY,
};
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetClientRect, GetCursorPos, GetForegroundWindow, GetWindowThreadProcessId, IsIconic,
};

const GAME_EXECUTABLE: &str = "dofus.exe";

/// Whether a program's file name (`Dofus.exe`, without its folder) is the game's.
pub fn is_game_file(file: &str) -> bool {
    file.eq_ignore_ascii_case(GAME_EXECUTABLE)
}

/// The game's client area, in screen pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Area {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

/// The game's client area, when the game is the window the player is using, with the
/// program that window belongs to: several games can be open at once.
pub fn active_game() -> Option<(u32, Area)> {
    unsafe {
        let window: HWND = GetForegroundWindow();
        if window.0.is_null() || IsIconic(window).as_bool() {
            return None;
        }
        let mut process_id = 0u32;
        GetWindowThreadProcessId(window, Some(&mut process_id));
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, process_id).ok()?;
        let mut buffer = [0u16; 520];
        let mut length = buffer.len() as u32;
        let named = QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, PWSTR(buffer.as_mut_ptr()), &mut length);
        let _ = CloseHandle(process);
        named.ok()?;
        let path = String::from_utf16_lossy(&buffer[..length as usize]).to_lowercase();
        if !path.ends_with(GAME_EXECUTABLE) {
            return None;
        }
        let mut client = RECT::default();
        GetClientRect(window, &mut client).ok()?;
        let mut origin = POINT::default();
        if !ClientToScreen(window, &mut origin).as_bool() || client.right < 200 || client.bottom < 200 {
            return None;
        }
        Some((process_id, Area { x: origin.x, y: origin.y, width: client.right as u32, height: client.bottom as u32 }))
    }
}

/// Where the mouse is, in pixels of `area`.
pub fn mouse_in(area: Area) -> Option<(i32, i32)> {
    let mut at = POINT::default();
    unsafe { GetCursorPos(&mut at) }.ok()?;
    Some((at.x - area.x, at.y - area.y))
}

/// Copies what the screen shows in `area`, as BGRA pixels, top row first.
pub fn picture(area: Area) -> Option<Vec<u8>> {
    let (width, height) = (area.width as i32, area.height as i32);
    unsafe {
        let screen = GetDC(HWND::default());
        let memory = CreateCompatibleDC(screen);
        let bitmap = CreateCompatibleBitmap(screen, width, height);
        let previous = SelectObject(memory, bitmap);
        let copied = BitBlt(memory, 0, 0, width, height, screen, area.x, area.y, SRCCOPY).is_ok();
        let mut info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height, // top row first
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut pixels = vec![0u8; area.width as usize * area.height as usize * 4];
        let rows = GetDIBits(memory, bitmap, 0, area.height, Some(pixels.as_mut_ptr().cast()), &mut info, DIB_RGB_COLORS);
        SelectObject(memory, previous);
        let _ = DeleteObject(bitmap);
        let _ = DeleteDC(memory);
        ReleaseDC(HWND::default(), screen);
        (copied && rows == height).then_some(pixels)
    }
}
