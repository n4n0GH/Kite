//! Unpacking `.xpi` packages (zip files) safely.

use std::io::{Cursor, Read};
use std::path::Path;

/// Upper bounds to protect against zip bombs: on what is unpacked, counted as it is
/// written, not as the package's headers say (they can say anything).
const MAX_FILES: usize = 20_000;
const MAX_TOTAL: u64 = 512 * 1024 * 1024;
/// A manifest is a few kilobytes; read no more than this of one.
const MAX_MANIFEST: u64 = 4 * 1024 * 1024;

/// Read `manifest.json` from XPI bytes without extracting.
pub fn read_manifest(bytes: &[u8]) -> anyhow::Result<String> {
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|e| anyhow::anyhow!("not a valid .xpi/zip file: {e}"))?;
    let f = zip.by_name("manifest.json").map_err(|_| anyhow::anyhow!("the package has no manifest.json"))?;
    let mut s = String::new();
    f.take(MAX_MANIFEST + 1).read_to_string(&mut s)?;
    if s.len() as u64 > MAX_MANIFEST {
        anyhow::bail!("the package's manifest.json is too large");
    }
    Ok(s)
}

/// Extract XPI bytes into `dest` (which must not exist yet). On a failure, what was
/// unpacked is removed again, `dest` with it.
pub fn extract(bytes: &[u8], dest: &Path) -> anyhow::Result<()> {
    extract_within(bytes, dest, MAX_TOTAL)
}

fn extract_within(bytes: &[u8], dest: &Path, max_total: u64) -> anyhow::Result<()> {
    let result = unpack(bytes, dest, max_total);
    if result.is_err() {
        let _ = std::fs::remove_dir_all(dest);
    }
    result
}

fn unpack(bytes: &[u8], dest: &Path, max_total: u64) -> anyhow::Result<()> {
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes))?;
    if zip.len() > MAX_FILES {
        anyhow::bail!("package contains too many files");
    }
    std::fs::create_dir_all(dest)?;
    let mut total = 0u64;
    for i in 0..zip.len() {
        let mut f = zip.by_index(i)?;
        // enclosed_name rejects absolute paths and `..` traversal.
        let Some(rel) = f.enclosed_name() else {
            anyhow::bail!("package contains an unsafe path: {:?}", f.name().unwrap_or_default());
        };
        let out = dest.join(rel);
        if f.is_dir() {
            std::fs::create_dir_all(&out)?;
            continue;
        }
        if let Some(p) = out.parent() {
            std::fs::create_dir_all(p)?;
        }
        // (What the entry says first: a package that admits being too large ends here.)
        let declared = f.size();
        if total.saturating_add(declared) > max_total {
            anyhow::bail!("package is too large when unpacked");
        }
        // Then what it is: no more than it said, nor than the budget leaves, is copied;
        // one byte more shows that it lied.
        let mut w = std::fs::File::create(&out)?;
        let allowed = declared.min(max_total - total);
        let written = std::io::copy(&mut (&mut f).take(allowed + 1), &mut w)?;
        if written > allowed {
            anyhow::bail!("package entry {:?} is larger than it says", f.name().unwrap_or_default());
        }
        total += written;
    }
    Ok(())
}

#[cfg(test)]
pub(crate) fn make_xpi(files: &[(&str, &str)]) -> Vec<u8> {
    use std::io::Write;
    let mut buf = Cursor::new(Vec::new());
    {
        let mut z = zip::ZipWriter::new(&mut buf);
        for (name, body) in files {
            z.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
            z.write_all(body.as_bytes()).unwrap();
        }
        z.finish().unwrap();
    }
    buf.into_inner()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn extract_and_reject_traversal() {
        let x = make_xpi(&[("manifest.json", "{}"), ("a/b.js", "1")]);
        assert_eq!(read_manifest(&x).unwrap(), "{}");
        let d = tempfile::tempdir().unwrap();
        extract(&x, &d.path().join("e")).unwrap();
        assert_eq!(std::fs::read_to_string(d.path().join("e/a/b.js")).unwrap(), "1");
        let bad = make_xpi(&[("../evil.js", "x")]);
        assert!(extract(&bad, &d.path().join("f")).is_err());
        assert!(read_manifest(b"not a zip").is_err());
    }

    /// A package of one file of `size` zeroes whose headers say it holds `says` bytes.
    fn lying_xpi(size: usize, says: u32) -> Vec<u8> {
        use std::io::Write;
        let mut buf = Cursor::new(Vec::new());
        {
            let mut z = zip::ZipWriter::new(&mut buf);
            z.start_file("bomb.bin", zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated)).unwrap();
            z.write_all(&vec![0u8; size]).unwrap();
            z.finish().unwrap();
        }
        let mut bytes = buf.into_inner();
        // The uncompressed size: in the local header (signature PK\3\4, at 22) and the
        // central directory's (PK\1\2, at 24).
        for (signature, at) in [(b"PK\x03\x04", 22), (b"PK\x01\x02", 24)] {
            let start = bytes.windows(4).position(|w| w == signature).unwrap();
            bytes[start + at..start + at + 4].copy_from_slice(&says.to_le_bytes());
        }
        bytes
    }

    #[test]
    fn a_package_that_lies_about_its_size_is_refused() {
        let d = tempfile::tempdir().unwrap();
        // Says 10 bytes, holds 2 MiB: refused, and nothing is left of it.
        let bomb = lying_xpi(2 << 20, 10);
        let dest = d.path().join("bomb");
        let error = extract_within(&bomb, &dest, 1 << 20).unwrap_err().to_string();
        // (The zip crate stops reading past the declared size itself, in its words;
        // `unpack` would in its own.)
        assert!(error.to_lowercase().contains("larger than"), "{error}");
        assert!(!dest.exists());
        // Says the truth, but more than the budget: refused before writing.
        let big = lying_xpi(2 << 20, 2 << 20);
        let error = extract_within(&big, &d.path().join("big"), 1 << 20).unwrap_err().to_string();
        assert!(error.contains("too large"), "{error}");
        assert!(!d.path().join("big").exists());
        // Within it: unpacked whole.
        extract_within(&big, &d.path().join("ok"), 4 << 20).unwrap();
        assert_eq!(std::fs::metadata(d.path().join("ok/bomb.bin")).unwrap().len(), 2 << 20);
    }

    #[test]
    fn a_huge_manifest_is_refused() {
        let x = make_xpi(&[("manifest.json", &" ".repeat((MAX_MANIFEST + 1) as usize))]);
        assert!(read_manifest(&x).unwrap_err().to_string().contains("too large"));
    }
}
