#![allow(clippy::unwrap_used, clippy::expect_used)]

use ms_proto::*;
use proptest::prelude::*;

fn encode(msg: &Msg) -> Vec<u8> {
    let mut out = Vec::new();
    msg.encode_into(&mut out).unwrap();
    out
}

/// 线上编号。没有通配分支：加了新消息却没在这里登记，测试就编译不过。
fn number(msg: &Msg) -> u8 {
    match msg {
        Msg::ScreenInfo(_) => 0,
        Msg::DeviceInfo(_) => 1,
        Msg::DeviceName(_) => 2,
        Msg::PlatformInfo(_) => 3,
        Msg::DisplayPhysical(_) => 4,
        Msg::PeripheralBattery(_) => 5,
        Msg::Ping(_) => 6,
        Msg::Pong(_) => 7,
        Msg::EnterScreen(_) => 8,
        Msg::LeaveScreen(_) => 9,
        Msg::ReleaseAll(_) => 10,
        Msg::Suspend(_) => 11,
        Msg::AlignGuide(_) => 12,
        Msg::KeyEvent(_) => 13,
        Msg::MouseButton(_) => 14,
        Msg::Scroll(_) => 15,
        Msg::MouseMove(_) => 16,
        Msg::ClipboardData(_) => 17,
        Msg::FileOffer(_) => 18,
        Msg::FileChunk(_) => 19,
        Msg::FileDone(_) => 20,
        Msg::DragDrop(_) => 21,
        Msg::DragHold(_) => 22,
        Msg::DragPull(_) => 23,
        Msg::DragCarry(_) => 24,
        Msg::PairCommit(_) => 25,
        Msg::PairReveal(_) => 26,
    }
}

fn samples() -> Vec<Msg> {
    let id = Uuid::from_bytes([7; 16]);
    let rect = Rect {
        x: -10.0,
        y: 0.5,
        w: 1920.0,
        h: 1080.0,
    };
    let shadow = (3.5, 4.5);
    vec![
        ScreenInfo {
            virtual_rect: rect,
            scale: 2.0,
        }
        .into(),
        DeviceInfo {
            form: 1,
            model: "MacBook Air".into(),
        }
        .into(),
        DeviceName {
            name: "书房的电脑".into(),
            yours: true,
        }
        .into(),
        PlatformInfo { os: OS_MACOS }.into(),
        DisplayPhysical {
            monitors: vec![MonitorPhysical {
                rect,
                width_mm: 300.0,
                height_mm: 0.0,
            }],
        }
        .into(),
        PeripheralBattery {
            own: Some(BatteryLevel {
                percent: 80,
                charging: true,
            }),
            items: vec![PeripheralLevel {
                name: "鼠标".into(),
                percent: Some(50),
                estimated: true,
                wired: false,
            }],
        }
        .into(),
        Ping { seq: 1, t0: 2 }.into(),
        Pong { seq: 1, t0: 2 }.into(),
        EnterScreen {
            entry_edge: Edge::Right,
            ratio: 0.25,
        }
        .into(),
        LeaveScreen.into(),
        ReleaseAll.into(),
        Suspend.into(),
        AlignGuide {
            edge: Edge::Bottom,
            ratio: 1.0,
            on: true,
        }
        .into(),
        KeyEvent {
            hid: 4,
            down: true,
            shadow,
        }
        .into(),
        MouseButton {
            btn: 1,
            down: false,
            shadow,
        }
        .into(),
        Scroll {
            dx: 0.0,
            dy: -3.0,
            precise: true,
        }
        .into(),
        MouseMove {
            seq: 300,
            x: 1.0,
            y: 2.0,
            sent_us: u32::MAX,
        }
        .into(),
        ClipboardData {
            mime: "text/plain".into(),
            total: 3,
            chunk: vec![1, 2, 3],
        }
        .into(),
        FileOffer {
            id,
            name: "照片.jpg".into(),
            size: u64::MAX,
        }
        .into(),
        FileChunk {
            id,
            offset: 1 << 40,
            data: vec![9; 40],
        }
        .into(),
        FileDone { id }.into(),
        DragDrop {
            files: vec![id, id],
        }
        .into(),
        DragHold { files: vec![] }.into(),
        DragPull { files: vec![id] }.into(),
        DragCarry { files: 2 }.into(),
        PairCommit { hash: [1; 32] }.into(),
        PairReveal { nonce: [2; 32] }.into(),
    ]
}

#[test]
fn 每种消息的线上编号固定() {
    let numbers: Vec<u8> = samples().iter().map(number).collect();
    assert_eq!(numbers, (0..27).collect::<Vec<u8>>(), "样例要覆盖全部消息");
    for msg in samples() {
        assert_eq!(encode(&msg)[0], number(&msg), "{msg:?}");
    }
}

#[test]
fn 线上格式固定() {
    let msg = Msg::from(KeyEvent {
        hid: 4,
        down: true,
        shadow: (1.0, 0.0),
    });
    assert_eq!(encode(&msg), [13, 4, 1, 0, 0, 128, 63, 0, 0, 0, 0]);
    let id = Uuid::from_bytes([7; 16]);
    let mut expected = vec![19, 16];
    expected.extend([7; 16]);
    expected.extend([5, 2, 8, 9]);
    assert_eq!(
        encode(
            &FileChunk {
                id,
                offset: 5,
                data: vec![8, 9]
            }
            .into()
        ),
        expected
    );
}

#[test]
fn 编码追加在末尾() {
    let mut out = vec![1, 2, 3];
    Msg::from(Suspend).encode_into(&mut out).unwrap();
    assert_eq!(out, [1, 2, 3, 11]);
}

#[test]
fn 截断和多余尾巴都报错() {
    for msg in samples() {
        let mut bytes = encode(&msg);
        for len in 0..bytes.len() {
            assert!(
                Msg::decode(&bytes[..len]).is_err(),
                "{msg:?} 截到 {len} 字节"
            );
        }
        bytes.push(0);
        assert!(
            matches!(Msg::decode(&bytes), Err(ProtoError::Trailing(1))),
            "{msg:?}"
        );
    }
}

#[test]
fn 未知分支报错() {
    for number in [27, 28, 250] {
        assert!(Msg::decode(&[number, 0, 0, 0, 0, 0, 0, 0, 0]).is_err());
    }
}

#[test]
fn 伪造的长度只报错() {
    // 253 后面跟 8 字节小端数，是变长整数里最长的写法。
    for claimed in [3, 1 << 20, MAX_MESSAGE as u64, 1 << 32, 1 << 40, u64::MAX] {
        let mut length = vec![253];
        length.extend(claimed.to_le_bytes());
        let id = [[16].as_slice(), &[7; 16]].concat();
        for prefix in [
            [&[19], id.as_slice(), &[0]].concat(), // FileChunk 的数据
            vec![17, 0, 0],                        // ClipboardData 的数据
            vec![1, 0],                            // DeviceInfo 的文字
            vec![4],                               // DisplayPhysical 的显示器
            vec![5, 0],                            // PeripheralBattery 的外设
            vec![21],                              // DragDrop 的文件
        ] {
            let bytes = [prefix, length.clone(), vec![0, 0]].concat();
            assert!(Msg::decode(&bytes).is_err(), "声称 {claimed} 项");
        }
    }
}

#[test]
fn 超过上限的消息编不出也解不开() {
    let mut out = vec![1, 2, 3];
    let big = Msg::from(ClipboardData {
        mime: String::new(),
        total: 0,
        chunk: vec![0; MAX_MESSAGE],
    });
    assert!(matches!(
        big.encode_into(&mut out),
        Err(ProtoError::TooLarge(_))
    ));
    assert_eq!(out, [1, 2, 3], "失败时恢复原样");
    assert!(matches!(
        Msg::decode(&vec![0; MAX_MESSAGE + 1]),
        Err(ProtoError::TooLarge(_))
    ));
}

#[test]
fn 恰好到上限的消息能往返() {
    let chunk = |len| {
        Msg::from(FileChunk {
            id: Uuid::nil(),
            offset: 0,
            data: vec![5; len],
        })
    };
    let overhead = encode(&chunk(1 << 20)).len() - (1 << 20);
    let msg = chunk(MAX_MESSAGE - overhead);
    let bytes = encode(&msg);
    assert_eq!(bytes.len(), MAX_MESSAGE);
    assert!(Msg::decode(&bytes).unwrap() == msg);

    let many = Msg::from(DragDrop {
        files: vec![Uuid::from_bytes([255; 16]); 120_000],
    });
    assert!(Msg::decode(&encode(&many)).unwrap() == many);
}

#[test]
fn 数据块整段复制() {
    let data: Vec<u8> = (0..1 << 20).map(|i: u32| (i % 251) as u8).collect();
    let file = encode(
        &FileChunk {
            id: Uuid::nil(),
            offset: 0,
            data: data.clone(),
        }
        .into(),
    );
    assert!(file.ends_with(&data));
    let clipboard = ClipboardData {
        mime: "image/png".into(),
        total: 1 << 20,
        chunk: data.clone(),
    };
    assert!(encode(&clipboard.into()).ends_with(&data));
}

#[test]
#[ignore = "计时测试：用 release 手动跑"]
fn 一兆数据块的编解码在十分之一毫秒左右() {
    let msg = Msg::from(FileChunk {
        id: Uuid::nil(),
        offset: 0,
        data: vec![1; 1 << 20],
    });
    let mut out = Vec::new();
    let (mut encode, mut decode) = (Vec::new(), Vec::new());
    for _ in 0..200 {
        out.clear();
        let start = std::time::Instant::now();
        msg.encode_into(&mut out).unwrap();
        encode.push(start.elapsed());
        let start = std::time::Instant::now();
        let back = std::hint::black_box(Msg::decode(&out).unwrap());
        decode.push(start.elapsed());
        drop(back);
    }
    encode.sort();
    decode.sort();
    println!(
        "1 MiB：编码 {:?}，解码 {:?}（中位数）",
        encode[100], decode[100]
    );
    // 逐字节处理要一毫秒以上，整段复制远低于这条线。
    assert!(encode[100].as_micros() < 400 && decode[100].as_micros() < 400);
}

fn text() -> impl Strategy<Value = String> {
    "\\PC{0,30}"
}

fn number_f32() -> impl Strategy<Value = f32> {
    any::<f32>().prop_filter("NaN 不等于自己，没法比较", |x| !x.is_nan())
}

fn number_f64() -> impl Strategy<Value = f64> {
    any::<f64>().prop_filter("NaN 不等于自己，没法比较", |x| !x.is_nan())
}

fn rect() -> impl Strategy<Value = Rect> {
    (number_f64(), number_f64(), number_f64(), number_f64()).prop_map(|(x, y, w, h)| Rect {
        x,
        y,
        w,
        h,
    })
}

fn edge() -> impl Strategy<Value = Edge> {
    prop::sample::select(vec![Edge::Left, Edge::Right, Edge::Top, Edge::Bottom])
}

fn id() -> impl Strategy<Value = Uuid> {
    any::<[u8; 16]>().prop_map(Uuid::from_bytes)
}

fn ids() -> impl Strategy<Value = Vec<Uuid>> {
    prop::collection::vec(id(), 0..20)
}

fn data() -> impl Strategy<Value = Vec<u8>> {
    prop::collection::vec(any::<u8>(), 0..3000)
}

fn point() -> impl Strategy<Value = (f32, f32)> {
    (number_f32(), number_f32())
}

fn monitor() -> impl Strategy<Value = MonitorPhysical> {
    (rect(), number_f32(), number_f32()).prop_map(|(rect, width_mm, height_mm)| MonitorPhysical {
        rect,
        width_mm,
        height_mm,
    })
}

fn battery() -> impl Strategy<Value = BatteryLevel> {
    any::<(u8, bool)>().prop_map(|(percent, charging)| BatteryLevel { percent, charging })
}

fn peripheral() -> impl Strategy<Value = PeripheralLevel> {
    (text(), any::<(Option<u8>, bool, bool)>()).prop_map(|(name, (percent, estimated, wired))| {
        PeripheralLevel {
            name,
            percent,
            estimated,
            wired,
        }
    })
}

fn any_msg() -> impl Strategy<Value = Msg> {
    use prop::collection::vec;
    prop_oneof![
        (rect(), number_f32()).prop_map(|(virtual_rect, scale)| ScreenInfo {
            virtual_rect,
            scale
        }
        .into()),
        (any::<u8>(), text()).prop_map(|(form, model)| DeviceInfo { form, model }.into()),
        (text(), any::<bool>()).prop_map(|(name, yours)| DeviceName { name, yours }.into()),
        any::<u8>().prop_map(|os| PlatformInfo { os }.into()),
        vec(monitor(), 0..MAX_PHYSICAL_MONITORS)
            .prop_map(|monitors| DisplayPhysical { monitors }.into()),
        (
            prop::option::of(battery()),
            vec(peripheral(), 0..MAX_PERIPHERALS)
        )
            .prop_map(|(own, items)| PeripheralBattery { own, items }.into()),
        any::<(u32, u64)>().prop_map(|(seq, t0)| Ping { seq, t0 }.into()),
        any::<(u32, u64)>().prop_map(|(seq, t0)| Pong { seq, t0 }.into()),
        (edge(), number_f32())
            .prop_map(|(entry_edge, ratio)| EnterScreen { entry_edge, ratio }.into()),
        Just(LeaveScreen.into()),
        Just(ReleaseAll.into()),
        Just(Suspend.into()),
        (edge(), number_f32(), any::<bool>()).prop_map(|(edge, ratio, on)| AlignGuide {
            edge,
            ratio,
            on
        }
        .into()),
        (any::<(u16, bool)>(), point()).prop_map(|((hid, down), shadow)| KeyEvent {
            hid,
            down,
            shadow
        }
        .into()),
        (any::<(u8, bool)>(), point()).prop_map(|((btn, down), shadow)| MouseButton {
            btn,
            down,
            shadow
        }
        .into()),
        (point(), any::<bool>()).prop_map(|((dx, dy), precise)| Scroll { dx, dy, precise }.into()),
        (any::<(u32, u32)>(), point()).prop_map(|((seq, sent_us), (x, y))| MouseMove {
            seq,
            x,
            y,
            sent_us
        }
        .into()),
        (text(), any::<u32>(), data()).prop_map(|(mime, total, chunk)| ClipboardData {
            mime,
            total,
            chunk
        }
        .into()),
        (id(), text(), any::<u64>())
            .prop_map(|(id, name, size)| FileOffer { id, name, size }.into()),
        (id(), any::<u64>(), data())
            .prop_map(|(id, offset, data)| FileChunk { id, offset, data }.into()),
        id().prop_map(|id| FileDone { id }.into()),
        ids().prop_map(|files| DragDrop { files }.into()),
        ids().prop_map(|files| DragHold { files }.into()),
        ids().prop_map(|files| DragPull { files }.into()),
        any::<u32>().prop_map(|files| DragCarry { files }.into()),
        any::<[u8; 32]>().prop_map(|hash| PairCommit { hash }.into()),
        any::<[u8; 32]>().prop_map(|nonce| PairReveal { nonce }.into()),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 2000, failure_persistence: None, ..ProptestConfig::default() })]

    #[test]
    fn 任何消息编码再解码不变(msg in any_msg()) {
        prop_assert_eq!(Msg::decode(&encode(&msg)).unwrap(), msg);
    }

    #[test]
    fn 随机字节不会让解码崩溃(bytes in prop::collection::vec(any::<u8>(), 0..300)) {
        let _ = Msg::decode(&bytes);
    }

    #[test]
    fn 改坏一个字节不会让解码崩溃(msg in any_msg(), at in any::<prop::sample::Index>(), value in any::<u8>()) {
        let mut bytes = encode(&msg);
        let at = at.index(bytes.len());
        bytes[at] = value;
        let _ = Msg::decode(&bytes);
    }
}
