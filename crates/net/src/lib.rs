//! 两台电脑之间的加密连接、配对、局域网发现和断线重试的计时。

mod conn;
mod discovery;
mod endpoint;
mod error;
mod identity;
mod pairing;
mod socket;
mod timing;
mod tls;
pub mod transfer;

pub use conn::{Conn, MsgRecvStream, MsgSendStream};
pub use discovery::{Advertisement, Browser, Discovery, DiscoveryEvent, PeerInfo};
pub use endpoint::{Endpoint, FilesEndpoint};
pub use error::{NetError, Result};
pub use identity::{Identity, discovery_id};
pub use pairing::TrustStore;
pub use timing::{Backoff, DisconnectReason, Heartbeat};
