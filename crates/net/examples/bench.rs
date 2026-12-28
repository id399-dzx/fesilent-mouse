//! 编解码与回环传输的速度。用法：`cargo run --release --offline --example bench`
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::hint::black_box;
use std::time::{Duration, Instant};

use ms_net::{Endpoint, FilesEndpoint, Identity};
use ms_proto::{FileChunk, MouseMove, Msg, Uuid};

const MIB: usize = 1024 * 1024;
const CHUNKS: usize = 512;

/// 多次测量取中位数。
fn median(mut measure: impl FnMut() -> Duration) -> Duration {
    let mut times: Vec<Duration> = (0..201).map(|_| measure()).collect();
    times.sort();
    times[times.len() / 2]
}

fn main() {
    let mut out = Vec::new();

    let mouse = Msg::from(MouseMove {
        seq: 123_456,
        x: 0.25,
        y: 0.75,
        sent_us: 3_000_000_000,
    });
    const ROUNDS: u32 = 10_000;
    let time = median(|| {
        let start = Instant::now();
        for _ in 0..ROUNDS {
            out.clear();
            black_box(&mouse).encode_into(&mut out).unwrap();
            black_box(Msg::decode(black_box(&out)).unwrap());
        }
        start.elapsed()
    });
    println!(
        "MouseMove 编码+解码：{:.1} ns",
        time.as_secs_f64() * 1e9 / f64::from(ROUNDS)
    );

    let chunk = Msg::from(FileChunk {
        id: Uuid::nil(),
        offset: 0,
        data: vec![0x5a; MIB],
    });
    let time = median(|| {
        out.clear();
        let start = Instant::now();
        chunk.encode_into(&mut out).unwrap();
        start.elapsed()
    });
    println!(
        "1 MiB FileChunk 编码（复用缓冲）：{:.1} µs",
        time.as_secs_f64() * 1e6
    );
    let time = median(|| {
        let start = Instant::now();
        let msg = black_box(Msg::decode(&out).unwrap());
        let elapsed = start.elapsed();
        drop(msg);
        elapsed
    });
    println!("1 MiB FileChunk 解码：{:.1} µs", time.as_secs_f64() * 1e6);

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap();
    for round in 1..=3 {
        let speed = runtime.block_on(transfer(&chunk));
        println!("回环传文件第 {round} 次：{speed:.0} MB/s");
    }
}

/// 在回环上发 512 条 1 MiB 的文件块，返回每秒多少 MB（10^6 字节）。
async fn transfer(chunk: &Msg) -> f64 {
    let loopback = ([127, 0, 0, 1], 0).into();
    let listener = Endpoint::new(loopback, &Identity::generate().unwrap()).unwrap();
    let dialer = FilesEndpoint::new(loopback, &Identity::generate().unwrap()).unwrap();
    let addr = listener.local_addr().unwrap();
    let (accepted, dialed) = tokio::join!(listener.accept(), dialer.connect(addr));
    let (accepted, dialed) = (accepted.unwrap().unwrap(), dialed.unwrap());

    let start = Instant::now();
    let receiving = tokio::spawn(async move {
        let mut stream = accepted.accept_msg_stream().await.unwrap();
        let mut bytes = 0;
        while let Some(msg) = stream.recv().await.unwrap() {
            match msg {
                Msg::FileChunk(chunk) => bytes += chunk.data.len(),
                other => panic!("{other:?}"),
            }
        }
        bytes
    });
    let mut stream = dialed.open_msg_stream().await.unwrap();
    for _ in 0..CHUNKS {
        stream.send(chunk).await.unwrap();
    }
    stream.finish().await.unwrap();
    assert_eq!(receiving.await.unwrap(), CHUNKS * MIB);
    let speed = (CHUNKS * MIB) as f64 / 1e6 / start.elapsed().as_secs_f64();
    let (sent, lost) = dialed.path_counters();
    println!("  发出 {sent} 个包，丢 {lost} 个，往返 {:?}", dialed.rtt());
    speed
}
