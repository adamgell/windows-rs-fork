windows_link::link!("gdi32.dll" "system" fn BitBlt(hdc : HDC, x : i32, y : i32, cx : i32, cy : i32, hdcsrc : HDC, x1 : i32, y1 : i32, rop : DWORD) -> BOOL);
windows_link::link!("gdi32.dll" "system" fn CreateCompatibleBitmap(hdc : HDC, cx : i32, cy : i32) -> HBITMAP);
windows_link::link!("gdi32.dll" "system" fn CreateCompatibleDC(hdc : HDC) -> HDC);
windows_link::link!("gdi32.dll" "system" fn DeleteDC(hdc : HDC) -> BOOL);
windows_link::link!("gdi32.dll" "system" fn DeleteObject(ho : HGDIOBJ) -> BOOL);
windows_link::link!("user32.dll" "system" fn GetMessageA(lpmsg : LPMSG, hwnd : HWND, wmsgfiltermin : UINT, wmsgfiltermax : UINT) -> BOOL);
windows_link::link!("user32.dll" "system" fn MessageBoxA(hwnd : HWND, lptext : LPCSTR, lpcaption : LPCSTR, utype : UINT) -> i32);
windows_link::link!("gdi32.dll" "system" fn Polyline(hdc : HDC, apt : *const POINT, cpt : i32) -> BOOL);
windows_link::link!("gdi32.dll" "system" fn SelectObject(hdc : HDC, h : HGDIOBJ) -> HGDIOBJ);
pub type BOOL = i32;
pub type DWORD = u32;
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct GUID {
    pub data1: u32,
    pub data2: u16,
    pub data3: u16,
    pub data4: [u8; 8],
}
pub const GUID_DEVINTERFACE_CDROM: GUID = GUID {
    data1: 0x53f56308,
    data2: 0xb6bf,
    data3: 0x11d0,
    data4: [148, 242, 0, 160, 201, 30, 251, 139],
};
pub type HANDLE = *mut core::ffi::c_void;
pub type HBITMAP = *mut core::ffi::c_void;
pub type HBRUSH = *mut core::ffi::c_void;
pub type HCURSOR = HICON;
pub type HDC = *mut core::ffi::c_void;
pub type HGDIOBJ = *mut core::ffi::c_void;
pub type HICON = *mut core::ffi::c_void;
pub type HINSTANCE = *mut core::ffi::c_void;
pub type HKEY = *mut core::ffi::c_void;
pub const HKEY_LOCAL_MACHINE: HKEY = -2147483646 as _;
pub type HWND = *mut core::ffi::c_void;
pub const INVALID_HANDLE_VALUE: HANDLE = -1 as _;
pub type LONG = i32;
pub type LONGLONG = i64;
pub type LONG_PTR = isize;
pub type LPARAM = LONG_PTR;
pub type LPCSTR = *const i8;
pub type LPMSG = *mut MSG;
pub type LPWSTR = *mut WCHAR;
pub type LRESULT = LONG_PTR;
#[repr(C, align(16))]
#[derive(Clone, Copy, Default)]
pub struct M128A {
    pub Low: ULONGLONG,
    pub High: LONGLONG,
}
pub type MENUTEMPLATEA = core::ffi::c_void;
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct MONITORINFO {
    pub cbSize: DWORD,
    pub rcMonitor: RECT,
    pub rcWork: RECT,
    pub dwFlags: DWORD,
}
#[repr(C)]
#[derive(Clone, Copy)]
pub struct MONITORINFOEXA {
    pub Base: MONITORINFO,
    pub szDevice: [i8; 32],
}
impl Default for MONITORINFOEXA {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}
#[repr(C)]
#[derive(Clone, Copy)]
pub struct MSG {
    pub hwnd: HWND,
    pub message: UINT,
    pub wParam: WPARAM,
    pub lParam: LPARAM,
    pub time: DWORD,
    pub pt: POINT,
}
impl Default for MSG {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct POINT {
    pub x: LONG,
    pub y: LONG,
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct RECT {
    pub left: LONG,
    pub top: LONG,
    pub right: LONG,
    pub bottom: LONG,
}
#[repr(C, packed(1))]
#[derive(Clone, Copy)]
pub struct SHELLDETAILS {
    pub fmt: i32,
    pub cxChar: i32,
    pub str: STRRET,
}
impl Default for SHELLDETAILS {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}
#[repr(C)]
#[derive(Clone, Copy)]
pub struct STRRET {
    pub uType: UINT,
    pub Anonymous: STRRET_0,
}
impl Default for STRRET {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}
#[repr(C)]
#[derive(Clone, Copy)]
pub union STRRET_0 {
    pub pOleStr: LPWSTR,
    pub uOffset: UINT,
    pub cStr: [i8; 260],
}
impl Default for STRRET_0 {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}
pub type UINT = u32;
pub type UINT_PTR = usize;
pub type ULONGLONG = u64;
pub type WCHAR = u16;
#[repr(C)]
#[derive(Clone, Copy)]
pub struct WNDCLASSEXA {
    pub cbSize: UINT,
    pub style: UINT,
    pub lpfnWndProc: WNDPROC,
    pub cbClsExtra: i32,
    pub cbWndExtra: i32,
    pub hInstance: HINSTANCE,
    pub hIcon: HICON,
    pub hCursor: HCURSOR,
    pub hbrBackground: HBRUSH,
    pub lpszMenuName: LPCSTR,
    pub lpszClassName: LPCSTR,
    pub hIconSm: HICON,
}
impl Default for WNDCLASSEXA {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}
pub type WNDPROC = Option<
    unsafe extern "system" fn(
        param_0: HWND,
        param_1: UINT,
        param_2: WPARAM,
        param_3: LPARAM,
    ) -> LRESULT,
>;
pub type WPARAM = UINT_PTR;
