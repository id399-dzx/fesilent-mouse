//! T-201 验证：回环两 endpoint 建立 mTLS QUIC 连接，全类型消息 round-trip，
//! 指纹互认。

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::net::{Ipv4Addr, SocketAddr};

use ms_net::{Endpoint, Identity};
use ms_proto::{Edge, PROTO_VER};
use ms_proto::{EnterScreen, Hello, MouseMove, Msg, Ping, ReleaseAll};
use uuid::Uuid;

fn loopback() -> SocketAddr {
    (Ipv4Addr::LOCALHOST, 0).into()
}

/// 建立一对已连接的 (client_conn, server_conn)。
async fn connect_pair() -> (ms_net::Conn, ms_net::Conn, [u8; 32], [u8; 32]) {
    let server_id = Identity::generate().unwrap();
    let client_id = Identity::generate().unwrap();
    let server_fp = server_id.fingerprint();
    let client_fp = client_id.fingerprint();

    let server = Endpoint::new(loopback(), &server_id).unwrap();
    let server_addr = server.local_addr().unwrap();
    let client = Endpoint::new(loopback(), &client_id).unwrap();

    let accept = tokio::spawn(async move { server.accept().await.unwrap().unwrap() });
    let client_conn = client.connect(server_addr).await.unwrap();
    let server_conn = accept.await.unwrap();

    // 两端 endpoint 需在连接存活期间保留；这里把 client endpoint 泄漏给连接生命周期
    std::mem::forget(client);
    (client_conn, server_conn, server_fp, client_fp)
}

#[tokio::test]
async fn sas_双端算出同一配对码() {
    let (client_conn, server_conn, server_fp, client_fp) = connect_pair().await;
    // 客户端 own=client_fp，服务端 own=server_fp，各自计算应得同码（DEVELOPMENT §4.5）
    let sas_client = client_conn.compute_sas(&client_fp).expect("客户端 SAS");
    let sas_server = server_conn.compute_sas(&server_fp).expect("服务端 SAS");
    assert_eq!(sas_client, sas_server, "双端 SAS 必须一致才能人工核对配对");
    assert_eq!(sas_client.len(), 6);
}

#[tokio::test]
async fn pinning_未配对指纹被拒() {
    use ms_net::TrustStore;
    let (client_conn, _server_conn, server_fp, _) = connect_pair().await;
    let mut trust = TrustStore::new();
    // 未配对：对端指纹不在信任列表 → 拒绝
    let peer = client_conn.peer_fingerprint().unwrap();
    assert!(!trust.is_trusted(&peer), "未配对应拒连");
    // 配对后放行
    trust.trust(&server_fp);
    assert!(trust.is_trusted(&peer), "配对后应放行（peer 即 server_fp）");
}

#[tokio::test]
async fn 握手成功且指纹互认() {
    let (client_conn, server_conn, server_fp, client_fp) = connect_pair().await;
    assert_eq!(
        client_conn.peer_fingerprint(),
        Some(server_fp),
        "客户端看到的对端指纹应为服务端证书指纹"
    );
    assert_eq!(
        server_conn.peer_fingerprint(),
        Some(client_fp),
        "服务端看到的对端指纹应为客户端证书指纹（mTLS）"
    );
}

#[tokio::test]
async fn 单向流消息双向round_trip() {
    let (client_conn, server_conn, _, _) = connect_pair().await;

    let samples = vec![
        Msg::from(Hello {
            proto_ver: PROTO_VER,
            device_id: Uuid::new_v4(),
            name: "Tester".into(),
            app_ver: "0.1.0".into(),
            kb_layout: "com.apple.keylayout.ABC".into(),
        }),
        Msg::from(EnterScreen {
            entry_edge: Edge::Left,
            ratio: 0.42,
        }),
        Msg::from(Ping { seq: 7, t0: 123 }),
        Msg::from(ReleaseAll {}),
    ];

    // client → server
    for msg in &samples {
        client_conn.send_uni(msg).await.unwrap();
        let got = server_conn.recv_uni().await.unwrap();
        assert_eq!(&got, msg, "client→server round-trip 失配");
    }
    // server → client
    for msg in &samples {
        server_conn.send_uni(msg).await.unwrap();
        let got = client_conn.recv_uni().await.unwrap();
        assert_eq!(&got, msg, "server→client round-trip 失配");
    }
}

#[tokio::test]
async fn datagram_鼠标移动round_trip() {
    let (client_conn, server_conn, _, _) = connect_pair().await;
    let msg = Msg::from(MouseMove {
        seq: 99,
        x: 100.5,
        y: 200.25,
    });
    // datagram 可能因 MTU/时序丢失，这里在本地回环重试几次确保至少一次成功
    let mut received = None;
    for _ in 0..5 {
        client_conn.send_datagram(&msg).unwrap();
        if let Ok(got) = tokio::time::timeout(
            std::time::Duration::from_millis(500),
            server_conn.recv_datagram(),
        )
        .await
        {
            received = Some(got.unwrap());
            break;
        }
    }
    assert_eq!(received, Some(msg), "datagram 鼠标移动 round-trip 失配");
}

#[tokio::test]
async fn 输入流可设发送优先级且消息照常送达() {
    let (client_conn, server_conn, _, _) = connect_pair().await;
    let mut send = client_conn.open_msg_stream().await.unwrap();
    send.set_priority(1_000).unwrap();
    let message = Msg::MouseMove(MouseMove {
        seq: 1,
        x: 10.0,
        y: 20.0,
    });
    send.send(&message).await.unwrap();
    let mut recv = server_conn.accept_msg_stream().await.unwrap();
    assert_eq!(recv.recv().await.unwrap(), Some(message));
}

async fn pair_with(server: Endpoint, client: Endpoint) -> (ms_net::Conn, ms_net::Conn) {
    let server_addr = server.local_addr().unwrap();
    let accept = tokio::spawn(async move {
        let conn = server.accept().await.unwrap().unwrap();
        std::mem::forget(server);
        conn
    });
    let client_conn = client.connect(server_addr).await.unwrap();
    std::mem::forget(client);
    (client_conn, accept.await.unwrap())
}

#[tokio::test]
async fn 新版两端协商移动数据报_数据报可达() {
    let server = Endpoint::new(loopback(), &Identity::generate().unwrap()).unwrap();
    let client = Endpoint::new(loopback(), &Identity::generate().unwrap()).unwrap();
    let (client_conn, server_conn) = pair_with(server, client).await;
    assert!(client_conn.motion_datagrams() && server_conn.motion_datagrams());
    let message = Msg::MouseMove(MouseMove {
        seq: 7,
        x: 1.0,
        y: 2.0,
    });
    client_conn.send_datagram(&message).unwrap();
    let received = tokio::time::timeout(
        std::time::Duration::from_secs(2),
        server_conn.recv_datagram(),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(received, message);
}

#[tokio::test]
async fn 任一端为旧版时回落可靠流且仍能连接() {
    // 旧版服务端 + 新版客户端
    let server = Endpoint::new_legacy_v1(loopback(), &Identity::generate().unwrap()).unwrap();
    let client = Endpoint::new(loopback(), &Identity::generate().unwrap()).unwrap();
    let (client_conn, server_conn) = pair_with(server, client).await;
    assert!(!client_conn.motion_datagrams() && !server_conn.motion_datagrams());
    // 新版服务端 + 旧版客户端
    let server = Endpoint::new(loopback(), &Identity::generate().unwrap()).unwrap();
    let client = Endpoint::new_legacy_v1(loopback(), &Identity::generate().unwrap()).unwrap();
    let (client_conn, server_conn) = pair_with(server, client).await;
    assert!(!client_conn.motion_datagrams() && !server_conn.motion_datagrams());
}

#[tokio::test]
async fn 协商到两端共同最高版本() {
    // 新版 ↔ 新版：v3，可发机型与移动数据报
    let server = Endpoint::new(loopback(), &Identity::generate().unwrap()).unwrap();
    let client = Endpoint::new(loopback(), &Identity::generate().unwrap()).unwrap();
    let (client_conn, server_conn) = pair_with(server, client).await;
    assert_eq!(client_conn.protocol_version(), 13);
    assert_eq!(server_conn.protocol_version(), 13);
    assert!(client_conn.peripheral_battery() && server_conn.peripheral_battery());
    assert!(client_conn.align_guide() && server_conn.align_guide());
    assert!(client_conn.display_physical() && server_conn.display_physical());
    assert!(client_conn.move_stamps() && server_conn.move_stamps());
    assert!(client_conn.platform_info() && server_conn.platform_info());
    assert!(client_conn.drag_feedback() && server_conn.drag_feedback());
    assert!(client_conn.drag_drop() && server_conn.drag_drop());
    assert!(client_conn.drag_hold() && server_conn.drag_hold());
    assert!(client_conn.device_info() && client_conn.motion_datagrams() && client_conn.name_sync());
    assert!(client_conn.file_link() && server_conn.file_link());
    assert!(!client_conn.is_file_link() && !server_conn.is_file_link());
    // v12 版本 ↔ 新版：v12，不经连接同步电量、其余能力（含参考线）不变（两种角色都验）
    for old_is_server in [true, false] {
        let old = Endpoint::new_legacy_v12(loopback(), &Identity::generate().unwrap()).unwrap();
        let new = Endpoint::new(loopback(), &Identity::generate().unwrap()).unwrap();
        let (client_conn, server_conn) = if old_is_server {
            pair_with(old, new).await
        } else {
            pair_with(new, old).await
        };
        for conn in [&client_conn, &server_conn] {
            assert_eq!(conn.protocol_version(), 12);
            assert!(!conn.peripheral_battery());
            assert!(conn.align_guide() && conn.display_physical() && conn.file_link());
        }
    }
    // v11 版本 ↔ 新版：v11，不发参考线、仍交换物理尺寸（两种角色都验）
    for old_is_server in [true, false] {
        let old = Endpoint::new_legacy_v11(loopback(), &Identity::generate().unwrap()).unwrap();
        let new = Endpoint::new(loopback(), &Identity::generate().unwrap()).unwrap();
        let (client_conn, server_conn) = if old_is_server {
            pair_with(old, new).await
        } else {
            pair_with(new, old).await
        };
        for conn in [&client_conn, &server_conn] {
            assert_eq!(conn.protocol_version(), 11);
            assert!(!conn.align_guide());
            assert!(conn.display_physical() && conn.move_stamps() && conn.file_link());
        }
    }
    // v10 版本 ↔ 新版：v10，不交换物理尺寸、其余能力（含移动时间戳）不变（两种角色都验）
    for old_is_server in [true, false] {
        let old = Endpoint::new_legacy_v10(loopback(), &Identity::generate().unwrap()).unwrap();
        let new = Endpoint::new(loopback(), &Identity::generate().unwrap()).unwrap();
        let (client_conn, server_conn) = if old_is_server {
            pair_with(old, new).await
        } else {
            pair_with(new, old).await
        };
        for conn in [&client_conn, &server_conn] {
            assert_eq!(conn.protocol_version(), 10);
            assert!(!conn.display_physical());
            assert!(conn.move_stamps() && conn.platform_info() && conn.file_link());
            assert!(conn.motion_datagrams());
        }
    }
    // v9 版本 ↔ 新版：v9，其余能力不变、移动不带时间戳（两种角色都验）
    for old_is_server in [true, false] {
        let old = Endpoint::new_legacy_v9(loopback(), &Identity::generate().unwrap()).unwrap();
        let new = Endpoint::new(loopback(), &Identity::generate().unwrap()).unwrap();
        let (client_conn, server_conn) = if old_is_server {
            pair_with(old, new).await
        } else {
            pair_with(new, old).await
        };
        for conn in [&client_conn, &server_conn] {
            assert_eq!(conn.protocol_version(), 9);
            assert!(!conn.move_stamps());
            assert!(conn.platform_info() && conn.drag_feedback() && conn.file_link());
            assert!(conn.motion_datagrams());
        }
    }
    // v4 版本 ↔ 新版：v4，名称同步可用、文件不走专用连接
    let v4 = Endpoint::new_legacy_v4(loopback(), &Identity::generate().unwrap()).unwrap();
    let v5 = Endpoint::new(loopback(), &Identity::generate().unwrap()).unwrap();
    let (client_conn, server_conn) = pair_with(v4, v5).await;
    for conn in [&client_conn, &server_conn] {
        assert_eq!(conn.protocol_version(), 4);
        assert!(conn.name_sync() && !conn.file_link() && !conn.drag_drop());
    }
    // v3 版本 ↔ 新版：v3，有机型、无名称同步
    let v3 = Endpoint::new_legacy_v3(loopback(), &Identity::generate().unwrap()).unwrap();
    let v4 = Endpoint::new(loopback(), &Identity::generate().unwrap()).unwrap();
    let (client_conn, server_conn) = pair_with(v3, v4).await;
    for conn in [&client_conn, &server_conn] {
        assert_eq!(conn.protocol_version(), 3);
        assert!(conn.device_info() && !conn.name_sync());
    }
    // v2 版本 ↔ 新版：v2，保留数据报、不发机型
    for v2_is_server in [true, false] {
        let v2 = Endpoint::new_legacy_v2(loopback(), &Identity::generate().unwrap()).unwrap();
        let v3 = Endpoint::new(loopback(), &Identity::generate().unwrap()).unwrap();
        let (client_conn, server_conn) = if v2_is_server {
            pair_with(v2, v3).await
        } else {
            pair_with(v3, v2).await
        };
        for conn in [&client_conn, &server_conn] {
            assert_eq!(conn.protocol_version(), 2);
            assert!(!conn.device_info() && conn.motion_datagrams());
        }
    }
}

#[tokio::test]
async fn 文件专用连接只连到v5端点且对端身份一致() {
    use ms_net::FilesEndpoint;
    let server_id = Identity::generate().unwrap();
    let client_id = Identity::generate().unwrap();
    let server = Endpoint::new(loopback(), &server_id).unwrap();
    let addr = server.local_addr().unwrap();
    let files = FilesEndpoint::new(loopback(), &client_id).unwrap();
    let accept = tokio::spawn(async move { server.accept().await.unwrap().unwrap() });
    let link = files.connect(addr).await.unwrap();
    let accepted = accept.await.unwrap();
    assert!(link.is_file_link() && accepted.is_file_link());
    assert_eq!(link.peer_fingerprint(), Some(server_id.fingerprint()));
    assert_eq!(accepted.peer_fingerprint(), Some(client_id.fingerprint()));
    // 文件连接上照常收发帧消息
    let mut tx = link.open_msg_stream().await.unwrap();
    tx.send(&Msg::from(Ping { seq: 7, t0: 1 })).await.unwrap();
    let mut rx = accepted.accept_msg_stream().await.unwrap();
    assert!(matches!(rx.recv().await.unwrap(), Some(Msg::Ping(p)) if p.seq == 7));

    // v4 端点不接受文件连接（ALPN 无交集，握手失败），调用方回退主连接。
    let old = Endpoint::new_legacy_v4(loopback(), &Identity::generate().unwrap()).unwrap();
    let old_addr = old.local_addr().unwrap();
    let _old_accept = tokio::spawn(async move { old.accept().await });
    let files = FilesEndpoint::new(loopback(), &client_id).unwrap();
    let refused = tokio::time::timeout(std::time::Duration::from_secs(5), files.connect(old_addr))
        .await
        .expect("握手应及时失败");
    assert!(refused.is_err());
}
