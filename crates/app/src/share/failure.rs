//! 一次收发为什么没有做完。

use std::io::{self, ErrorKind};

use ms_net::NetError;

/// 收发一样东西的结果。
pub type Result<T> = std::result::Result<T, Failure>;

/// 没有做完的原因；`Display` 是写进日志的细节，[`Failure::reason`] 是给用户看的话。
#[derive(Debug, thiserror::Error)]
pub enum Failure {
    #[error("已取消")]
    Cancelled,
    #[error("是文件夹")]
    Folder,
    #[error("读到的字节数和开头报的不一样")]
    Changed,
    #[error("对端发来的内容不合规：{0}")]
    Malformed(&'static str),
    #[error(transparent)]
    Net(#[from] NetError),
    #[error(transparent)]
    Io(#[from] io::Error),
}

impl Failure {
    /// 给用户看的原因；算作取消的没有。
    pub fn reason(&self) -> Option<&'static str> {
        Some(match self {
            Self::Cancelled => return None,
            Self::Net(error) if error.stopped_by_peer() => return None,
            Self::Folder => "暂不支持直接复制文件夹。请先将文件夹压缩为 ZIP，再复制发送。",
            Self::Changed => "源文件在发送期间被修改。请等待保存完成，再重新复制发送。",
            Self::Malformed(_)
            | Self::Net(NetError::Truncated | NetError::TooLong(_) | NetError::Proto(_)) => {
                "两端未能完成文件传输。请确认软件版本兼容后，重新复制文件发送。"
            }
            Self::Net(_) => "与对端的连接已中断。检查网络后，请重新复制文件发送。",
            Self::Io(error) => match error.kind() {
                ErrorKind::PermissionDenied => "无法访问文件。请检查文件和接收目录的读写权限。",
                ErrorKind::NotFound => "文件或目录已被移动。请重新选择文件后复制发送。",
                _ => "无法读写文件。请检查磁盘空间和接收目录后重试。",
            },
        })
    }
}
