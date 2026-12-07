//! An ordinary `std` program. It knows nothing about `wasihost`: it reads `/share/hello.txt`, prints its arguments and
//! the time, and then tries what a read-only, confined directory must not allow, reporting what `std::io` said.

use std::fs;
use std::io;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

fn report<T>(what: &str, result: io::Result<T>) {
    match result {
        Ok(_) => println!("  ALLOWED  {what}"),
        Err(e) => println!("  refused  {what}: {:?} ({e})", e.kind()),
    }
}

fn main() -> io::Result<()> {
    let started = Instant::now();
    let args: Vec<String> = std::env::args().collect();
    println!("args: {args:?}");
    match SystemTime::now().duration_since(UNIX_EPOCH) {
        Ok(d) => println!("unix time: {} s", d.as_secs()),
        Err(e) => println!("the clock is before 1970: {e}"),
    }

    let size = fs::metadata("/share/hello.txt")?.len();
    println!("/share/hello.txt ({size} octets):");
    print!("{}", fs::read_to_string("/share/hello.txt")?);

    println!("reads that must fail:");
    for path in [
        "/share/missing.txt",
        "/share/../outside/secret.txt",
        "/share/out/secret.txt",
        "/outside/secret.txt",
    ] {
        report(path, fs::read_to_string(path));
    }
    report("stat /share/out", fs::metadata("/share/out"));

    println!("writes that must fail:");
    report("overwrite", fs::write("/share/hello.txt", "changed"));
    report("create", fs::write("/share/new.txt", "new"));
    report(
        "open to write",
        fs::OpenOptions::new().write(true).open("/share/hello.txt"),
    );
    report(
        "open to append",
        fs::OpenOptions::new().append(true).open("/share/hello.txt"),
    );
    report("mkdir", fs::create_dir("/share/dir"));
    report("remove", fs::remove_file("/share/hello.txt"));
    report("rename", fs::rename("/share/hello.txt", "/share/moved"));

    println!("done in {} ms", started.elapsed().as_millis());
    Ok(())
}
