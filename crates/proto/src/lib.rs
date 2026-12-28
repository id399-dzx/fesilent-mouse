//! 两台电脑之间的消息，以及它们和字节之间的转换。

mod messages;

use bincode::config::standard;

pub use messages::*;
pub use uuid::Uuid;

/// 协议版本，有不兼容变化时加一；会随局域网广播发出去。
pub const PROTO_VER: u16 = 2;
/// 一条消息编码后的字节上限。
pub const MAX_MESSAGE: usize = 2 * 1024 * 1024;
/// 一次最多报告几个外设。
pub const MAX_PERIPHERALS: usize = 12;
/// 一次最多报告几块显示器。
pub const MAX_PHYSICAL_MONITORS: usize = 16;
/// `PlatformInfo.os`：Windows。
pub const OS_WINDOWS: u8 = 1;
/// `PlatformInfo.os`：macOS。
pub const OS_MACOS: u8 = 2;
/// `PlatformInfo.os`：Linux。
pub const OS_LINUX: u8 = 3;

/// 消息编解码失败的原因。
#[derive(Debug, thiserror::Error)]
pub enum ProtoError {
    /// 编码结果或收到的内容超过 [`MAX_MESSAGE`]。
    #[error("消息有 {0} 字节，超过了 {MAX_MESSAGE} 字节的上限")]
    TooLarge(usize),
    /// 一条完整的消息后面还有内容。
    #[error("消息末尾多出 {0} 字节")]
    Trailing(usize),
    /// 写不成字节。
    #[error("消息编码失败：{0}")]
    Encode(#[from] bincode::error::EncodeError),
    /// 内容残缺、类型未知，或声称的长度不合理。
    #[error("消息内容无法识别：{0}")]
    Decode(#[from] bincode::error::DecodeError),
}

impl Msg {
    /// 把消息编码后追加到 `out` 末尾；失败时 `out` 恢复原样。
    pub fn encode_into(&self, out: &mut Vec<u8>) -> Result<(), ProtoError> {
        let start = out.len();
        let written = bincode::encode_into_std_write(self, out, standard());
        if let Ok(len) = written
            && len <= MAX_MESSAGE
        {
            return Ok(());
        }
        out.truncate(start);
        Err(written.map_or_else(ProtoError::Encode, ProtoError::TooLarge))
    }

    /// 解码恰好一条消息。
    pub fn decode(bytes: &[u8]) -> Result<Msg, ProtoError> {
        if bytes.len() > MAX_MESSAGE {
            return Err(ProtoError::TooLarge(bytes.len()));
        }
        // 这个限制按解码后的内存大小算，变长整数也按满长算，比线上字节多；
        // 只留一倍的话，接近上限的合法消息会解不开。
        let config = standard().with_limit::<{ 2 * MAX_MESSAGE }>();
        let (msg, used) = bincode::decode_from_slice(bytes, config)?;
        match bytes.len() - used {
            0 => Ok(msg),
            extra => Err(ProtoError::Trailing(extra)),
        }
    }
}
