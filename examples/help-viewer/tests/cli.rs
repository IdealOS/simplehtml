//! The help viewer drawn to a PNG, as `--png` does, without a window.

use std::process::Command;

fn run(args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_help-viewer")).args(args).output().unwrap()
}

fn size(png: &std::path::Path) -> (u32, u32) {
    let decoder = png::Decoder::new(std::io::BufReader::new(std::fs::File::open(png).unwrap()));
    let info = decoder.read_info().unwrap();
    (info.info().width, info.info().height)
}

#[test]
fn draws_a_page_to_a_png() {
    let out = std::env::temp_dir().join(format!("help-viewer-{}.png", std::process::id()));
    let o = run(&[
        "--page",
        "details.html",
        "--find",
        "page",
        "--size",
        "800x500",
        "--scale",
        "1",
        "--png",
        out.to_str().unwrap(),
    ]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert_eq!(size(&out), (800, 500));
    let o = run(&["--search", "flex", "--dark", "--size", "800x500", "--png", out.to_str().unwrap()]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert_eq!(size(&out), (1600, 1000), "--scale is 2 by default");
    std::fs::remove_file(&out).ok();
}

#[test]
fn a_missing_page_or_folder_or_a_bad_option_fails() {
    let o = run(&["--page", "nope.html", "--png", "/nonexistent/x.png"]);
    assert_eq!(o.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&o.stderr).contains("no page nope.html"));
    let o = run(&["/nonexistent/folder"]);
    assert_eq!(o.status.code(), Some(1));
    let o = run(&["--size", "huge"]);
    assert_eq!(o.status.code(), Some(2));
}
