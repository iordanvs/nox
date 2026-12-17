// nox: turns a book file into a .nox file.
//
// Step 2 of the build order: plain text input only.
// A text-only .nox is a zip holding:
//   words.txt   the source text, byte for byte, never altered
//   source.txt  where the words came from, plus a hash to check the original
//   pages/      empty (text has no page pictures)
//   marks/      empty (nothing has been highlighted yet)
// Places are not stored; they are addresses into words.txt.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use sha2::{Digest, Sha256};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

const USAGE: &str = "usage: nox convert <file>";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();

    // Exactly two arguments: the word "convert" and one file.
    let source = match args.as_slice() {
        [cmd, file] if cmd == "convert" => PathBuf::from(file),
        _ => {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };

    match convert(&source) {
        Ok(out) => {
            println!("wrote {}", out.display());
            ExitCode::SUCCESS
        }
        Err(msg) => {
            eprintln!("nox: {msg}");
            ExitCode::FAILURE
        }
    }
}

fn convert(source: &Path) -> Result<PathBuf, String> {
    let bytes = fs::read(source)
        .map_err(|e| format!("cannot read {}: {e}", source.display()))?;

    // Only text for now. A PDF or EPUB fed in here would be binary and fail
    // this check, rather than being stored as garbage "words".
    if std::str::from_utf8(&bytes).is_err() {
        return Err(format!(
            "{} is not UTF-8 text; only text files are supported so far",
            source.display()
        ));
    }

    // The full path goes into source.txt, so resolve it now.
    let source_abs = fs::canonicalize(source)
        .map_err(|e| format!("cannot resolve {}: {e}", source.display()))?;

    // book.txt -> book.nox, in the same folder as the source.
    let out = source.with_extension("nox");

    // create_new fails if the file already exists. This is the overwrite
    // guard, and it is atomic: no gap between "check" and "create" in which
    // another program could slip a file in.
    let file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&out)
        .map_err(|e| match e.kind() {
            io::ErrorKind::AlreadyExists => {
                format!("{} already exists; refusing to overwrite", out.display())
            }
            _ => format!("cannot create {}: {e}", out.display()),
        })?;

    // If writing fails partway, delete the half-written file. We created it
    // a moment ago, so it holds nothing of the user's.
    if let Err(e) = write_nox(file, &bytes, &source_abs) {
        let _ = fs::remove_file(&out);
        return Err(format!("cannot write {}: {e}", out.display()));
    }

    Ok(out)
}

fn write_nox(file: File, words: &[u8], source_abs: &Path) -> zip::result::ZipResult<()> {
    // Stored = no compression. Same as the hand-packed sample.
    let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    let mut zip = ZipWriter::new(file);

    zip.start_file("words.txt", opts)?;
    zip.write_all(words)?;

    zip.start_file("source.txt", opts)?;
    zip.write_all(source_record(words, source_abs).as_bytes())?;

    zip.add_directory("pages/", opts)?;
    zip.add_directory("marks/", opts)?;

    // finish() writes the zip's table of contents. Without it the file
    // is not a readable zip.
    zip.finish()?;
    Ok(())
}

// The hash is of the original bytes, which are also the words. Anyone can
// run `sha256sum` on the original and compare.
fn source_record(original: &[u8], source_abs: &Path) -> String {
    let hash: String = Sha256::digest(original)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    format!(
        "path: {}\nbytes: {}\nsha256: {hash}\n",
        source_abs.display(),
        original.len()
    )
}
