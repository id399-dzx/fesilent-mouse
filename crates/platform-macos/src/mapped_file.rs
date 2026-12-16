//! 只读映射整个文件（F-1072）：系统字体这类大文件按需由系统分页载入，
//! 干净页可随时回收，不计入进程的脏内存；映射在进程生命周期内保留。

use std::path::Path;

/// 只读映射 `path`，返回进程生命周期内有效的字节切片；失败（不存在、空文件、映射出错）返回 None。
#[cfg(unix)]
pub fn map_readonly(path: &Path) -> Option<&'static [u8]> {
    use std::os::raw::{c_int, c_void};
    use std::os::unix::io::AsRawFd as _;

    unsafe extern "C" {
        fn mmap(
            addr: *mut c_void,
            len: usize,
            prot: c_int,
            flags: c_int,
            fd: c_int,
            off: i64,
        ) -> *mut c_void;
    }
    const PROT_READ: c_int = 1;
    const MAP_PRIVATE: c_int = 2;

    let file = std::fs::File::open(path).ok()?;
    let len = usize::try_from(file.metadata().ok()?.len()).ok()?;
    if len == 0 {
        return None;
    }
    // SAFETY: fd 有效且在调用期间打开；只读私有映射，长度为文件当前大小。映射建立后
    // 关闭 fd 不影响映射。映射永不解除，所以返回的切片在进程生命周期内有效；系统字体文件
    // 不会在运行中被截断（若被替换，映射仍指向旧 inode 的内容）。
    unsafe {
        let ptr = mmap(
            std::ptr::null_mut(),
            len,
            PROT_READ,
            MAP_PRIVATE,
            file.as_raw_fd(),
            0,
        );
        if ptr as isize == -1 || ptr.is_null() {
            return None;
        }
        Some(std::slice::from_raw_parts(ptr.cast::<u8>(), len))
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn 映射内容与文件一致_空文件与缺失返回空() {
        let dir = std::env::temp_dir().join(format!("fm-map-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("a.bin");
        std::fs::write(&path, b"fesilent").unwrap();
        assert_eq!(map_readonly(&path).unwrap(), b"fesilent");
        let empty = dir.join("empty.bin");
        std::fs::write(&empty, b"").unwrap();
        assert!(map_readonly(&empty).is_none());
        assert!(map_readonly(&dir.join("missing")).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
