//! `fs.read`.

mod common;

use std::path::Path;

use common::{Client, Dir, host};
use wasihost::proto::{Code, MAX_CHANNELS, MAX_DATA, Message};
use wasihost::{FsRead, LIST, READ, STAT};

fn list(path: &str) -> Vec<u8> {
    let mut p = 0u32.to_le_bytes().to_vec();
    p.extend_from_slice(path.as_bytes());
    p
}

fn read(offset: u64, length: u32, path: &str) -> Vec<u8> {
    let mut p = offset.to_le_bytes().to_vec();
    p.extend_from_slice(&length.to_le_bytes());
    p.extend_from_slice(path.as_bytes());
    p
}

/// A link to a directory: a junction on Windows (no privilege needed), a symbolic link elsewhere.
fn link_dir(target: &Path, link: &Path) {
    #[cfg(windows)]
    {
        let ok = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(link)
            .arg(target)
            .stdout(std::process::Stdio::null())
            .status()
            .unwrap()
            .success();
        assert!(ok, "mklink /J failed");
    }
    #[cfg(not(windows))]
    std::os::unix::fs::symlink(target, link).unwrap();
}

#[test]
fn fs_confine() {
    let dir = Dir::new("share");
    let share = dir.0.join("share");
    let outside = dir.0.join("outside");
    std::fs::create_dir_all(share.join("sub")).unwrap();
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(outside.join("secret.txt"), "not yours").unwrap();
    std::fs::write(share.join("sub").join("a.txt"), "0123456789").unwrap();
    std::fs::write(share.join("big"), vec![1u8; MAX_DATA + 5]).unwrap();
    link_dir(&outside, &share.join("out"));
    let running = host()
        .capability(FsRead::new("docs", &share).unwrap())
        .start(0)
        .unwrap();
    let mut c = Client::greeted(&running);
    assert!(matches!(c.open(1, "fs.read", b""), Message::Opened { .. }));

    assert_eq!(c.request(READ, &read(2, 4, "sub/a.txt")).unwrap(), b"2345");
    assert_eq!(
        c.request(READ, &read(0, u32::MAX, "big")).unwrap().len(),
        MAX_DATA
    );
    let listing = c.request(LIST, &list("")).unwrap();
    let text = String::from_utf8_lossy(&listing);
    assert!(text.contains("big") && text.contains("sub"));
    assert!(!text.contains("out"), "a link is not listed");

    for path in [
        "../outside/secret.txt",
        "sub/../../outside/secret.txt",
        "..\\outside",
        "C:/x",
        "big:stream",
        "NUL",
    ] {
        assert_eq!(
            c.request(READ, &read(0, 100, path)),
            Err(Code::BadRequest),
            "{path}"
        );
    }
    for path in ["out/secret.txt", "out"] {
        assert_eq!(
            c.request(READ, &read(0, 100, path)),
            Err(Code::NotGranted),
            "{path}"
        );
    }
    assert_eq!(c.request(LIST, &list("out")), Err(Code::NotGranted));
    assert_eq!(c.request(READ, &read(0, 1, "nope")), Err(Code::NotFound));
    assert_eq!(c.request(READ, &[1, 2]), Err(Code::BadRequest));
    assert_eq!(c.request(9, b""), Err(Code::Unsupported));
    // Read-only: a stream message to a request capability ends the channel and changes nothing.
    c.send(&Message::Data {
        channel: 1,
        data: b"x".to_vec(),
    });
    assert!(matches!(
        c.message(),
        Message::Error {
            code: Code::Unsupported,
            ..
        }
    ));
    assert_eq!(c.message(), Message::Close { channel: 1 });
    assert_eq!(
        std::fs::read(share.join("big")).unwrap().len(),
        MAX_DATA + 5
    );
}

#[test]
fn fs_stat() {
    let dir = Dir::new("stat");
    let share = dir.0.join("share");
    let outside = dir.0.join("outside");
    std::fs::create_dir_all(share.join("sub")).unwrap();
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(outside.join("secret.txt"), "not yours").unwrap();
    std::fs::write(share.join("sub").join("a.txt"), "0123456789").unwrap();
    link_dir(&outside, &share.join("out"));
    let running = host()
        .capability(FsRead::new("docs", &share).unwrap())
        .start(0)
        .unwrap();
    let mut c = Client::greeted(&running);
    assert!(matches!(c.open(1, "fs.read", b""), Message::Opened { .. }));

    let answer = |kind: u8, size: u64| {
        let mut a = vec![kind];
        a.extend_from_slice(&size.to_le_bytes());
        a
    };
    assert_eq!(c.request(STAT, b"sub/a.txt").unwrap(), answer(0, 10));
    for directory in ["", "sub"] {
        let got = c.request(STAT, directory.as_bytes()).unwrap();
        assert_eq!((got.len(), got[0]), (9, 1), "{directory:?}");
    }

    // The refusals of reading, spelled the same.
    for path in [
        "..",
        "../outside/secret.txt",
        "sub/../../outside/secret.txt",
        "..\\outside",
        "/etc",
        "C:/x",
        "sub/a.txt:stream",
        "NUL",
        "sub/",
    ] {
        assert_eq!(
            c.request(STAT, path.as_bytes()),
            Err(Code::BadRequest),
            "{path}"
        );
    }
    for path in ["out", "out/secret.txt"] {
        assert_eq!(
            c.request(STAT, path.as_bytes()),
            Err(Code::NotGranted),
            "{path}"
        );
    }
    assert_eq!(c.request(STAT, b"nope"), Err(Code::NotFound));
    assert_eq!(c.request(STAT, &[0xFF]), Err(Code::BadRequest));
}

#[test]
fn channels_are_bounded() {
    let dir = Dir::new("bound");
    let running = host()
        .capability(FsRead::new("s", &dir.0).unwrap())
        .start(0)
        .unwrap();
    let mut c = Client::greeted(&running);
    for n in 1..=u32::try_from(MAX_CHANNELS).unwrap() {
        assert!(matches!(c.open(n, "fs.read", b""), Message::Opened { .. }));
    }
    assert_eq!(c.refused(100, "fs.read", b""), Code::Limit);
}
