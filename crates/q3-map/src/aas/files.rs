//! The Quake 3 loose and PK3 inputs of bspc's l_utils.c.
use crate::{Error, Result};
use q3_common::fs::pk3::ZipArchive;
use std::path::{Path, PathBuf};
use std::sync::Arc;
pub(super) struct Source {
    pub output: PathBuf,
    pub archive: Option<(Arc<ZipArchive>, String)>,
    pub path: PathBuf,
}
impl Source {
    /// Includes `LoadQuakeFile`, `ReadQuakeFile`.
    pub fn bytes(&self) -> Result<Vec<u8>> {
        let r = if let Some((zip, name)) = &self.archive {
            zip.read(
                zip.find(name)
                    .ok_or_else(|| Error(format!("missing {name}")))?,
            )
        } else {
            std::fs::read(&self.path)
        };
        r.map_err(|e| Error(format!("{}: {e}", self.path.display())))
    }
}
/// Includes `FileFilter`.
fn matches(pattern: &str, name: &str) -> bool {
    // Com_Filter accepts a prefix. Terminate both with a literal to require
    // the entire filename as FindQuakeFiles does.
    q3_shared::strings::filter(&format!("{pattern}\u{1}"), &format!("{name}\u{1}"), false)
}
fn paths(pattern: &Path) -> Result<Vec<PathBuf>> {
    if !pattern.to_string_lossy().contains(['*', '?', '[']) {
        return Ok(vec![pattern.to_path_buf()]);
    }
    let file = pattern
        .file_name()
        .ok_or_else(|| Error("empty filename".into()))?
        .to_string_lossy();
    let dir = pattern
        .parent()
        .filter(|v| !v.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut out = vec![];
    for dir in paths(dir)? {
        for f in std::fs::read_dir(dir).map_err(|e| Error(e.to_string()))? {
            let f = f.map_err(|e| Error(e.to_string()))?;
            if matches(&file, &f.file_name().to_string_lossy()) {
                out.push(f.path())
            }
        }
    }
    out.sort();
    Ok(out)
}
/// `FindQuakeFiles`. PK3 entry paths are used only for reads. The output
/// basename follows `AASOuputFile`.
/// Includes `GetArgumentFiles`, `FindQuakeFilesInZip`, `FindQuakeFilesWithPakFilter`, `AppendPathSeperator`.
pub(super) fn sources(pattern: &Path) -> Result<Vec<Source>> {
    let mut out = vec![];
    if let Some(pak) = pattern
        .ancestors()
        .skip(1)
        .find(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("pk3")))
    {
        let filter = pattern.strip_prefix(pak).unwrap().to_string_lossy();
        for path in paths(pak)? {
            let zip = Arc::new(
                ZipArchive::open(&path).map_err(|e| Error(format!("{}: {e}", path.display())))?,
            );
            for e in zip.entries() {
                if matches(&filter, &e.name) {
                    let base = Path::new(&e.name)
                        .file_name()
                        .ok_or_else(|| Error("missing PK3 basename".into()))?;
                    let output = path.with_file_name("maps").join(base).with_extension("aas");
                    out.push(Source {
                        path: path.join(&e.name),
                        output,
                        archive: Some((zip.clone(), e.name.clone())),
                    })
                }
            }
        }
    } else {
        for path in paths(pattern)? {
            out.push(Source {
                output: path.with_extension("aas"),
                path,
                archive: None,
            })
        }
    }
    Ok(out)
}
