//! A .zip of course material, unpacked into project files. Nothing is written by the names the
//! archive gives: each entry goes to a fresh temporary path, and its folder becomes a tag.

use std::io::Read as _;
use std::path::Path;
use std::path::PathBuf;

/// More entries than any course needs; past this the archive is refused unread.
const MAX_ENTRIES: usize = 5_000;
/// Text and office files compress tenfold, rarely a hundredfold. A thousandfold is a bomb.
const MAX_RATIO: u64 = 1_000;

pub struct Limits {
    /// Files the project still has room for.
    pub files: usize,
    /// Unpacked bytes of one entry.
    pub entry: u64,
    /// Unpacked bytes of the whole archive.
    pub total: u64,
}

pub struct Entry {
    pub temp: PathBuf,
    pub name: String,
    pub tag: String,
    pub bytes: u64,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Skipped {
    pub name: String,
    pub code: &'static str,
}

/// Unpacks what can be added, each entry to a path from `temp`, and says why the rest was not.
/// Folders, symlinks and the hidden files archivers add are passed over silently.
#[allow(clippy::too_many_lines)]
pub fn unpack(
    zip: &Path,
    limits: &Limits,
    temp: impl Fn() -> PathBuf,
) -> anyhow::Result<(Vec<Entry>, Vec<Skipped>)> {
    let mut archive = zip::ZipArchive::new(std::fs::File::open(zip)?)?;
    if archive.len() > MAX_ENTRIES {
        anyhow::bail!("the archive holds more than {MAX_ENTRIES} entries");
    }
    let mut entries = Vec::new();
    let mut skipped = Vec::new();
    let mut total = 0u64;
    for index in 0..archive.len() {
        let listed = archive
            .name_for_index(index)
            .and_then(Result::ok)
            .map(String::from)
            .unwrap_or_default();
        let mut file = match archive.by_index(index) {
            Ok(file) => file,
            Err(error) => {
                skipped.push(Skipped {
                    name: listed,
                    code: if error.to_string().contains("assword") {
                        "encrypted"
                    } else {
                        "unreadable"
                    },
                });
                continue;
            }
        };
        if file.is_dir() {
            continue;
        }
        let shown = listed;
        let skip = |code| Skipped {
            name: shown.clone(),
            code,
        };
        let Some(path) = file.enclosed_name().filter(|_| !file.is_symlink()) else {
            skipped.push(skip("unsafe_path"));
            continue;
        };
        let parts: Vec<String> = path
            .components()
            .map(|c| c.as_os_str().to_string_lossy().into_owned())
            .collect();
        if parts.iter().any(|p| {
            p.starts_with('.') || p == "__MACOSX" || p == "Thumbs.db" || p == "desktop.ini"
        }) {
            continue;
        }
        let Some((name, folders)) = parts.split_last() else {
            continue;
        };
        if Path::new(name)
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("zip"))
        {
            skipped.push(skip("not_supported"));
            continue;
        }
        if entries.len() >= limits.files {
            skipped.push(skip("too_many"));
            continue;
        }
        let declared = file.size();
        if declared > limits.entry {
            skipped.push(skip("too_large"));
            continue;
        }
        if declared > 1 << 20 && declared / file.compressed_size().max(1) > MAX_RATIO {
            skipped.push(skip("zip_bomb"));
            continue;
        }
        // The sizes in the archive are its own claim; what comes out is counted.
        let room = limits.entry.min(limits.total.saturating_sub(total));
        let out = temp();
        let written = std::io::copy(
            &mut (&mut file).take(room + 1),
            &mut std::fs::File::create(&out)?,
        );
        let written = match written {
            Ok(n) if n <= room => n,
            Ok(_) => {
                let _ = std::fs::remove_file(&out);
                let code = if room < limits.entry {
                    "quota"
                } else {
                    "too_large"
                };
                skipped.push(skip(code));
                continue;
            }
            Err(_) => {
                let _ = std::fs::remove_file(&out);
                skipped.push(skip("unreadable"));
                continue;
            }
        };
        total += written;
        entries.push(Entry {
            temp: out,
            name: name.clone(),
            tag: crate::projects::clean_tag(&folders.join("/")),
            bytes: written,
        });
    }
    Ok((entries, skipped))
}

#[cfg(test)]
mod tests {
    use std::io::Write as _;

    use super::*;

    fn archive(entries: &[(&str, &[u8])]) -> PathBuf {
        let path = std::env::temp_dir().join(format!("dancho-zip-{}.zip", crate::db::new_id()));
        let mut zip = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        for (name, bytes) in entries {
            if name.ends_with('/') {
                zip.add_directory(*name, options).unwrap();
            } else {
                zip.start_file(*name, options).unwrap();
                zip.write_all(bytes).unwrap();
            }
        }
        zip.finish().unwrap();
        path
    }

    fn temps() -> impl Fn() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("dancho-unzip-{}", crate::db::new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        move || dir.join(crate::db::new_id())
    }

    const ROOMY: Limits = Limits {
        files: 100,
        entry: 1 << 20,
        total: 1 << 30,
    };

    #[test]
    fn folders_become_tags_and_junk_is_passed_over() {
        let zip = archive(&[
            ("Linear Algebra/", b""),
            ("Linear Algebra/Week 3/lecture.pdf", b"%PDF-1.7 week three"),
            ("Linear Algebra/syllabus.docx", b"PK docx"),
            ("__MACOSX/Linear Algebra/._syllabus.docx", b"junk"),
            ("Linear Algebra/.DS_Store", b"junk"),
        ]);
        let (entries, skipped) = unpack(&zip, &ROOMY, temps()).unwrap();
        assert!(skipped.is_empty(), "{skipped:?}");
        let got: Vec<(&str, &str)> = entries
            .iter()
            .map(|e| (e.name.as_str(), e.tag.as_str()))
            .collect();
        assert_eq!(
            got,
            [
                ("lecture.pdf", "Linear Algebra/Week 3"),
                ("syllabus.docx", "Linear Algebra")
            ]
        );
        assert_eq!(
            std::fs::read(&entries[0].temp).unwrap(),
            b"%PDF-1.7 week three"
        );
    }

    #[test]
    fn a_path_out_of_the_archive_is_refused() {
        let zip = archive(&[("../../etc/passwd", b"root"), ("ok/notes.txt", b"fine")]);
        let (entries, skipped) = unpack(&zip, &ROOMY, temps()).unwrap();
        assert_eq!(entries.len(), 1, "only ok/notes.txt");
        assert_eq!(entries[0].tag, "ok");
        assert!(
            skipped
                .iter()
                .any(|s| s.name == "../../etc/passwd" && s.code == "unsafe_path"),
            "{skipped:?}"
        );
    }

    #[test]
    fn bombs_big_files_and_too_many_files_are_skipped() {
        let zeros = vec![0u8; 4 << 20];
        let zip = archive(&[
            ("bomb.txt", &zeros),
            ("a.txt", b"one"),
            ("b.txt", b"two"),
            ("inner.zip", b"PK"),
        ]);
        let limits = Limits {
            files: 1,
            entry: 8 << 20,
            total: 1 << 30,
        };
        let (entries, skipped) = unpack(&zip, &limits, temps()).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].name, "a.txt");
        let codes: Vec<(&str, &str)> = skipped.iter().map(|s| (s.name.as_str(), s.code)).collect();
        assert_eq!(
            codes,
            [
                ("bomb.txt", "zip_bomb"),
                ("b.txt", "too_many"),
                ("inner.zip", "not_supported")
            ]
        );

        let small = Limits {
            files: 10,
            entry: 2,
            total: 1 << 30,
        };
        let zip = archive(&[("a.txt", b"one")]);
        let (entries, skipped) = unpack(&zip, &small, temps()).unwrap();
        assert!(entries.is_empty());
        assert_eq!(skipped[0].code, "too_large");
    }

    #[test]
    fn the_total_is_counted_from_what_comes_out() {
        let zip = archive(&[("a.txt", b"12345"), ("b.txt", b"67890")]);
        let limits = Limits {
            files: 10,
            entry: 100,
            total: 7,
        };
        let (entries, skipped) = unpack(&zip, &limits, temps()).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(
            skipped,
            [Skipped {
                name: "b.txt".into(),
                code: "quota"
            }]
        );
    }
}
