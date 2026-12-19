//! The preview written to a PNG, as `--png` does.

use std::process::Command;

#[test]
fn writes_the_whole_page_to_a_png() {
    let sample = concat!(env!("CARGO_MANIFEST_DIR"), "/sample/notes.md");
    let out = std::env::temp_dir().join(format!("markdown-preview-{}.png", std::process::id()));
    let o = Command::new(env!("CARGO_BIN_EXE_markdown-preview"))
        .args([sample, "--png", out.to_str().unwrap(), "--width", "600", "--scale", "1"])
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let decoder = png::Decoder::new(std::io::BufReader::new(std::fs::File::open(&out).unwrap()));
    let info = decoder.read_info().unwrap();
    assert_eq!(info.info().width, 600);
    assert!(info.info().height > 800, "as tall as the page: {}", info.info().height);
    std::fs::remove_file(&out).ok();
}

#[test]
fn a_missing_file_or_none_fails() {
    let run =
        |args: &[&str]| Command::new(env!("CARGO_BIN_EXE_markdown-preview")).args(args).output().unwrap();
    assert_eq!(run(&["/nonexistent.md"]).status.code(), Some(1));
    assert_eq!(run(&[]).status.code(), Some(2));
}
