//! 只读映射整个文件（F-1072）：系统字体这类大文件按需分页载入，
//! 干净页可随时回收，不计入进程的私有提交内存；映射在进程生命周期内保留。

#[cfg(target_os = "windows")]
pub fn map_readonly(path: &std::path::Path) -> Option<&'static [u8]> {
    use std::os::windows::io::AsRawHandle as _;
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::System::Memory::{
        CreateFileMappingW, FILE_MAP_READ, MapViewOfFile, PAGE_READONLY,
    };

    let file = std::fs::File::open(path).ok()?;
    let len = usize::try_from(file.metadata().ok()?.len()).ok()?;
    if len == 0 {
        return None;
    }
    // SAFETY: 文件句柄在调用期间有效；只读映射整个文件。视图建立后映射对象句柄可关闭，
    // 视图保持有效；视图永不解除，所以切片在进程生命周期内有效。系统字体文件运行中不会被截断。
    unsafe {
        let mapping = CreateFileMappingW(
            HANDLE(file.as_raw_handle()),
            None,
            PAGE_READONLY,
            0,
            0,
            None,
        )
        .ok()?;
        let view = MapViewOfFile(mapping, FILE_MAP_READ, 0, 0, 0);
        let _ = CloseHandle(mapping);
        if view.Value.is_null() {
            return None;
        }
        Some(std::slice::from_raw_parts(view.Value.cast::<u8>(), len))
    }
}
