//! 名字的清理和编号、临时文件。

use std::fs::{self, File};
use std::io::Write;
use std::time::SystemTime;

use super::super::disk::{
    TempFile, clean_name, default_receive_dir, remove_leftovers, unique_path,
};
use super::*;

#[test]
fn 名字里不可信的部分都清理掉() {
    let cases = [
        ("报告.pdf", "报告.pdf"),
        ("../../x", ".._.._x"),
        (r#"a/b\c:d*e?f"g<h>i|j"#, "a_b_c_d_e_f_g_h_i_j"),
        ("换\n行\0\u{7f}\u{85}", "换_行___"),
        ("末尾. . ", "末尾"),
        ("", "file"),
        ("..", "file"),
        (" . ", "file"),
        (".gitignore", ".gitignore"),
        ("CON", "_CON"),
        ("nul.txt", "_nul.txt"),
        ("Aux.tar.gz", "_Aux.tar.gz"),
        ("con .txt", "_con .txt"),
        ("PRN. ", "_PRN"),
        ("com1", "_com1"),
        ("LPT9.log", "_LPT9.log"),
        ("COM0", "COM0"),
        ("COM10", "COM10"),
        ("console.txt", "console.txt"),
        ("康.txt", "康.txt"),
        (
            ".fesilent-transfer-x.ms-part",
            "_.fesilent-transfer-x.ms-part",
        ),
    ];
    for (raw, cleaned) in cases {
        assert_eq!(clean_name(raw), cleaned, "{raw:?}");
    }
    assert_eq!(clean_name(&"长".repeat(1_000_000)).chars().count(), 255);
}

#[test]
fn 编号加在扩展名前面() {
    let dir = TestDir::new("编号");
    let next = |name: &str| {
        let path = unique_path(dir.path(), name);
        assert_eq!(path.parent(), Some(dir.path()));
        File::create_new(&path).unwrap();
        path.file_name().unwrap().to_str().unwrap().to_owned()
    };
    assert_eq!(
        ["报告.pdf"; 3].map(next),
        ["报告.pdf", "报告 (1).pdf", "报告 (2).pdf"]
    );
    assert_eq!(["无"; 2].map(next), ["无", "无 (1)"]);
    assert_eq!([".env"; 2].map(next), [".env", ".env (1)"]);
    fs::create_dir(dir.path().join("夹")).unwrap();
    assert_eq!(next("夹"), "夹 (1)");
}

#[test]
fn 临时文件写完改名绝不覆盖() {
    let dir = TestDir::new("改名");
    let inbox = dir.path().join("还没有/这个目录");
    let paths = ["甲", "乙"].map(|text| {
        let (temp, mut file) = TempFile::create(&inbox).unwrap();
        file.write_all(text.as_bytes()).unwrap();
        temp.place("名.txt").unwrap()
    });
    assert_eq!(paths, ["名.txt", "名 (1).txt"].map(|name| inbox.join(name)));
    assert_eq!(fs::read(&paths[0]).unwrap(), "甲".as_bytes());
    assert_eq!(fs::read(&paths[1]).unwrap(), "乙".as_bytes());
    assert_eq!(names_in(&inbox).len(), 2);
}

#[test]
fn 许多同名文件抢着改名一个都不丢() {
    let dir = TestDir::new("抢着改名");
    let start = std::sync::Barrier::new(8);
    std::thread::scope(|scope| {
        for _ in 0..8 {
            scope.spawn(|| {
                let temps = [(); 20].map(|()| TempFile::create(dir.path()).unwrap().0);
                start.wait();
                for temp in temps {
                    temp.place("同名.txt").unwrap();
                }
            });
        }
    });
    assert_eq!(names_in(dir.path()).len(), 160);
}

#[test]
fn 丢掉临时文件就从磁盘上删掉() {
    let dir = TestDir::new("丢掉临时文件");
    let (temp, _file) = TempFile::create(dir.path()).unwrap();
    let names = names_in(dir.path());
    assert!(names[0].starts_with(".fesilent-transfer-") && names[0].ends_with(".ms-part"));
    drop(temp);
    assert!(names_in(dir.path()).is_empty());
}

#[test]
fn 改名失败时占位的空文件也删掉() {
    let dir = TestDir::new("占位");
    let (temp, _file) = TempFile::create(dir.path()).unwrap();
    let name = names_in(dir.path()).remove(0);
    fs::remove_file(dir.path().join(name)).unwrap();
    temp.place("名.txt").unwrap_err();
    assert!(names_in(dir.path()).is_empty());
}

#[test]
fn 只清理很久没动过的临时文件() {
    let dir = TestDir::new("残留");
    let hours = |n: u64| SystemTime::now() - Duration::from_secs(n * 3600);
    let id = Uuid::new_v4();
    let aged = |name: String, age: SystemTime| {
        let path = dir.file(&name, b"x");
        let file = File::options().write(true).open(path).unwrap();
        file.set_modified(age).unwrap();
        name
    };
    aged(format!(".fesilent-transfer-{id}.ms-part"), hours(9));
    let mut kept = vec![
        aged(
            format!(".fesilent-transfer-{}.ms-part", Uuid::new_v4()),
            hours(7),
        ),
        aged(format!(".fesilent-transfer-{id}.ms-part.bak"), hours(9)),
        aged(
            format!(".fesilent-transfer-{}.ms-part", id.simple()),
            hours(9),
        ),
        aged(".fesilent-transfer-.ms-part".into(), hours(9)),
        aged("报告.pdf".into(), hours(9)),
        format!(".fesilent-transfer-{}.ms-part", Uuid::new_v4()),
    ];
    fs::create_dir(dir.path().join(&kept[5])).unwrap();
    remove_leftovers(dir.path());
    kept.sort();
    assert_eq!(names_in(dir.path()), kept);
    remove_leftovers(&dir.path().join("没有这个目录"));
}

#[tokio::test]
async fn 会话开始时清理残留() {
    let mut p = connected("开始时清理").await;
    fs::create_dir_all(&p.b.inbox).unwrap();
    let name = format!(".fesilent-transfer-{}.ms-part", Uuid::new_v4());
    let file = File::create(p.b.inbox.join(name)).unwrap();
    file.set_modified(SystemTime::UNIX_EPOCH).unwrap();
    p.b.start();
    until("清理掉", || p.b.received().is_empty()).await;
}

#[test]
fn 默认接收目录在用户目录下() {
    let dir = default_receive_dir().unwrap();
    assert!(dir.is_absolute() && dir.ends_with("Downloads/FesilentMouse"));
}
